use crate::config::Settings;
use native_tls::TlsConnector;
use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicU16, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// Игровые домены Supercell, для которых Null's Proxy DNS возвращает адреса
/// прокси-серверов. Остальные запросы DNS идут через обычные резолверы.
pub const HOSTS: [&str; 5] = [
    "game.clashofclans.com",
    "gamea.clashofclans.com",
    "game.clashroyaleapp.com",
    "gamea.clashroyaleapp.com",
    "game.brawlstarsgame.com",
];

const SERVER: &str = "dns.nullsproxy.com";
const SERVER_PORT: u16 = 853;
const CACHE_TTL_SECS: u64 = 12 * 60 * 60;
const REFRESH_BUDGET: Duration = Duration::from_secs(8);
const QUERY_TIMEOUT: Duration = Duration::from_secs(3);

static QUERY_ID: AtomicU16 = AtomicU16::new(0x1234);

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn next_query_id() -> u16 {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u16)
        .unwrap_or(0);
    QUERY_ID.fetch_add(1, Ordering::Relaxed) ^ nanos
}

fn build_query(id: u16, host: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(32 + host.len());
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00]); // RD
    out.extend_from_slice(&[0x00, 0x01]); // QDCOUNT
    out.extend_from_slice(&[0x00, 0x00]); // ANCOUNT
    out.extend_from_slice(&[0x00, 0x00]); // NSCOUNT
    out.extend_from_slice(&[0x00, 0x00]); // ARCOUNT
    for label in host.split('.').filter(|part| !part.is_empty()) {
        let bytes = label.as_bytes();
        let len = bytes.len().min(63);
        out.push(len as u8);
        out.extend_from_slice(&bytes[..len]);
    }
    out.push(0);
    out.extend_from_slice(&[0x00, 0x01]); // A
    out.extend_from_slice(&[0x00, 0x01]); // IN
    out
}

fn skip_name(data: &[u8], start: usize) -> Option<usize> {
    let mut offset = start;
    loop {
        let len = *data.get(offset)? as usize;
        if len == 0 {
            return Some(offset + 1);
        }
        if len & 0xc0 == 0xc0 {
            return Some(offset + 2);
        }
        offset = offset.checked_add(1 + len)?;
        if offset > data.len() {
            return None;
        }
    }
}

fn parse_a(data: &[u8], expected_id: u16) -> Vec<String> {
    if data.len() < 12 {
        return Vec::new();
    }
    let id = u16::from_be_bytes([data[0], data[1]]);
    if id != expected_id {
        return Vec::new();
    }
    let flags = u16::from_be_bytes([data[2], data[3]]);
    if flags & 0x8000 == 0 {
        return Vec::new();
    }
    let qd = u16::from_be_bytes([data[4], data[5]]) as usize;
    let an = u16::from_be_bytes([data[6], data[7]]) as usize;
    let mut offset = 12usize;
    for _ in 0..qd {
        offset = match skip_name(data, offset) {
            Some(value) => value,
            None => return Vec::new(),
        };
        if offset + 4 > data.len() {
            return Vec::new();
        }
        offset += 4;
    }
    let mut result = Vec::new();
    for _ in 0..an {
        offset = match skip_name(data, offset) {
            Some(value) => value,
            None => return Vec::new(),
        };
        if offset + 10 > data.len() {
            return Vec::new();
        }
        let rtype = u16::from_be_bytes([data[offset], data[offset + 1]]);
        let klass = u16::from_be_bytes([data[offset + 2], data[offset + 3]]);
        let rd_length = u16::from_be_bytes([data[offset + 8], data[offset + 9]]) as usize;
        offset += 10;
        if offset + rd_length > data.len() {
            return Vec::new();
        }
        if rtype == 1 && klass == 1 && rd_length == 4 {
            let ip = format!(
                "{}.{}.{}.{}",
                data[offset],
                data[offset + 1],
                data[offset + 2],
                data[offset + 3]
            );
            if !result.contains(&ip) {
                result.push(ip);
            }
        }
        offset += rd_length;
    }
    result
}

/// Один запрос A-записи по DNS-over-TLS (TLS 1.2/1.3, порт 853, RFC 7858).
fn query_tls(server: Ipv4Addr, query: &[u8], id: u16, timeout: Duration) -> Option<Vec<String>> {
    let addr = SocketAddr::from((server, SERVER_PORT));
    let stream = TcpStream::connect_timeout(&addr, timeout).ok()?;
    let _ = stream.set_read_timeout(Some(timeout));
    let _ = stream.set_write_timeout(Some(timeout));
    let connector = TlsConnector::builder().build().ok()?;
    let mut tls = connector.connect(SERVER, stream).ok()?;
    let length = (query.len() as u16).to_be_bytes();
    tls.write_all(&length).ok()?;
    tls.write_all(query).ok()?;
    tls.flush().ok()?;
    let mut len_buf = [0u8; 2];
    tls.read_exact(&mut len_buf).ok()?;
    let size = u16::from_be_bytes(len_buf) as usize;
    if size == 0 || size > 4096 {
        return None;
    }
    let mut response = vec![0u8; size];
    tls.read_exact(&mut response).ok()?;
    let ips = parse_a(&response, id);
    if ips.is_empty() {
        None
    } else {
        Some(ips)
    }
}

/// Разрешает dns.nullsproxy.com, опрашивает IPv4-адреса параллельно и
/// возвращает первый успешный ответ DoT. Параллельный опрос не даёт одному
/// недоступному IP задержать запуск VPN на несколько секунд.
fn query_dot(host: &str, timeout: Duration) -> Option<Vec<String>> {
    let mut servers: Vec<Ipv4Addr> = (SERVER, SERVER_PORT)
        .to_socket_addrs()
        .ok()?
        .filter_map(|addr| match addr.ip() {
            std::net::IpAddr::V4(ip) => Some(ip),
            std::net::IpAddr::V6(_) => None,
        })
        .collect();
    servers.sort();
    servers.dedup();
    if servers.is_empty() || timeout < Duration::from_millis(300) {
        return None;
    }

    let id = next_query_id();
    let query = build_query(id, host);
    let (tx, rx) = mpsc::channel::<Vec<String>>();
    for server in servers {
        let tx = tx.clone();
        let query = query.clone();
        std::thread::spawn(move || {
            if let Some(ips) = query_tls(server, &query, id, timeout.min(QUERY_TIMEOUT)) {
                let _ = tx.send(ips);
            }
        });
    }
    drop(tx);

    let deadline = Instant::now() + timeout.min(QUERY_TIMEOUT);
    while let Some(remaining) = deadline.checked_duration_since(Instant::now()) {
        match rx.recv_timeout(remaining) {
            Ok(ips) if !ips.is_empty() => return Some(ips),
            Ok(_) => continue,
            Err(_) => break,
        }
    }
    None
}

/// Обновляет кэш записей Supercell, если он пуст или устарел. При ошибке
/// сохраняет прежние записи, чтобы запуск VPN не зависел от сети.
pub fn refresh_if_needed(settings: &mut Settings, logs: &mut Vec<String>) {
    if !settings.supercell_dns {
        return;
    }
    let now = now_secs();
    let fresh = !settings.supercell_cache.is_empty()
        && now.saturating_sub(settings.supercell_cache_at) < CACHE_TTL_SECS;
    if fresh {
        return;
    }

    let refresh_started = Instant::now();
    let mut result: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut misses = 0u8;
    for host in HOSTS {
        let Some(remaining) = REFRESH_BUDGET.checked_sub(refresh_started.elapsed()) else {
            break;
        };
        if remaining < Duration::from_millis(300) {
            break;
        }
        if let Some(ips) = query_dot(host, remaining.min(QUERY_TIMEOUT)) {
            logs.push(format!("Supercell DNS: {host} -> {}", ips.join(", ")));
            result.insert(host.to_string(), ips);
            misses = 0;
        } else {
            misses += 1;
            if let Some(old) = settings.supercell_cache.get(host) {
                result.insert(host.to_string(), old.clone());
                logs.push(format!(
                    "Supercell DNS: {host} — используется прежний кэш"
                ));
            } else {
                logs.push(format!("Supercell DNS: {host} — не удалось получить адрес"));
            }
            // Если два хоста подряд не ответили, не ждём оставшиеся:
            // скорее всего DoT-порт 853 закрыт.
            if misses >= 2 {
                break;
            }
        }
    }
    if !result.is_empty() {
        settings.supercell_cache = result;
        settings.supercell_cache_at = now;
    }
}

/// Текущие записи для секции `[supercell_dns]`.
pub fn records(settings: &Settings) -> BTreeMap<String, Vec<String>> {
    if !settings.supercell_dns {
        return BTreeMap::new();
    }
    settings
        .supercell_cache
        .iter()
        .filter(|(host, _)| HOSTS.contains(&host.as_str()))
        .map(|(host, ips)| (host.clone(), ips.clone()))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_a_answers_and_rejects_wrong_id() {
        let query = build_query(0x4242, "game.clashofclans.com");
        assert_eq!(&query[..2], &[0x42, 0x42]);
        assert_eq!(query.last().copied(), Some(1));
        let response = [
            0x42, 0x42, 0x81, 0x80, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x04, b'g', b'a', b'm', b'e',
            0x00, 0x00, 0x01, 0x00, 0x01, 0xc0, 0x0c, 0x00, 0x01, 0x00, 0x01, 0x00, 0x00, 0x00, 0x10, 0x00, 0x04,
            81, 17, 20, 86,
        ];
        assert_eq!(parse_a(&response, 0x4242), vec!["81.17.20.86".to_string()]);
        assert!(parse_a(&response, 0x1111).is_empty());
    }
}
