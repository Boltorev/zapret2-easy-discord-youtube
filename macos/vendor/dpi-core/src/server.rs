//! Minimal Tokio SOCKS5 server: handshake, target connect, reply, relay.
//!
//! Strategy primitives are exposed by `primitives::plan`; wiring them into the
//! first client flight is Stage 2 work because it needs the Android protect()
//! path and the real write backend.

use crate::hotswap::HotSwapRouter;
use crate::pipeline::plan_first_flight;
use crate::relay;
use crate::socks5::{accept_handshake, send_reply, Target};
use crate::strategy::Strategy;
use crate::writer::{write_raw_segments, RawTransport};
use std::io;
use std::sync::atomic::{AtomicU16, AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

static LAST_FIRST_FLIGHT_SEGMENTS: AtomicUsize = AtomicUsize::new(usize::MAX);
static SEND_TRACE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static RULE_TRACE: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
static CONNECTION_TRACE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static HEDGE_STATS: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static UDP_ASSOCIATIONS: AtomicUsize = AtomicUsize::new(0);
const MAX_UDP_ASSOCIATIONS: usize = 1024;
/// hev-socks5-tunnel uses one SOCKS5 UDP association per local UDP flow
/// (and Wintun MTU is 1280), so 16 KiB buffers are plenty and keep the
/// per-association footprint small at desktop session counts.
const UDP_BUFFER_SIZE: usize = 16 * 1024;
const UDP_IDLE_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(60);
const QUIC_FAKE_COUNT: usize = 11;
static UDP_PROTECT_TRACE: std::sync::Mutex<String> = std::sync::Mutex::new(String::new());
static MSS_CLAMP: AtomicU16 = AtomicU16::new(0);
static BLOCK_DOT: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Internal DNS address advertised by the VPN when the Supercell-only DNS
/// path is enabled. Plain DNS queries to this address are answered/forwarded
/// by the native UDP relay; DoT (853) to it is refused so Android's
/// opportunistic Private DNS falls back to plain DNS on port 53.
pub const INTERNAL_DNS_HOST: &str = "10.10.10.1";
const INTERNAL_DNS_PORT: u16 = 53;
const UPSTREAM_DNS: [std::net::Ipv4Addr; 4] = [
    std::net::Ipv4Addr::new(1, 1, 1, 1),
    std::net::Ipv4Addr::new(8, 8, 8, 8),
    std::net::Ipv4Addr::new(9, 9, 9, 9),
    std::net::Ipv4Addr::new(77, 88, 8, 8),
];
static DNS_ROUND_ROBIN: AtomicUsize = AtomicUsize::new(0);

pub fn set_block_dot(enabled: bool) {
    BLOCK_DOT.store(enabled, Ordering::Release);
}

fn block_dot() -> bool {
    BLOCK_DOT.load(Ordering::Acquire)
}

type SupercellDnsMap = std::collections::HashMap<String, Vec<std::net::Ipv4Addr>>;

/// Static A-records for the Supercell game hosts. These are the only names
/// answered by the special Null's Proxy DNS path; all other DNS queries are
/// forwarded to the regular resolver unchanged.
static SUPERCELL_DNS: std::sync::OnceLock<std::sync::RwLock<SupercellDnsMap>> =
    std::sync::OnceLock::new();

fn supercell_dns_map() -> &'static std::sync::RwLock<SupercellDnsMap> {
    SUPERCELL_DNS.get_or_init(|| std::sync::RwLock::new(SupercellDnsMap::new()))
}

pub fn set_supercell_dns(records: Vec<(String, Vec<std::net::Ipv4Addr>)>) {
    let mut map = SupercellDnsMap::new();
    for (host, ips) in records {
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if host.is_empty() || ips.is_empty() {
            continue;
        }
        let entry = map.entry(host).or_default();
        for ip in ips {
            if !entry.contains(&ip) {
                entry.push(ip);
            }
        }
    }
    if let Ok(mut guard) = supercell_dns_map().write() {
        *guard = map;
    }
}

fn parse_dns_qname(buf: &[u8], mut pos: usize) -> Option<(String, usize)> {
    if pos >= buf.len() {
        return None;
    }
    let mut name = String::new();
    loop {
        let len = *buf.get(pos)? as usize;
        pos += 1;
        if len == 0 {
            break;
        }
        if len > 63 || pos + len > buf.len() {
            return None;
        }
        if !name.is_empty() {
            name.push('.');
        }
        for &b in &buf[pos..pos + len] {
            let c = b.to_ascii_lowercase();
            if !(c.is_ascii_alphanumeric() || c == b'-' || c == b'_') {
                return None;
            }
            name.push(c as char);
        }
        pos += len;
        if name.len() > 253 {
            return None;
        }
    }
    Some((name, pos))
}

/// Build a static DNS reply for a configured host record. Returns `None` when
/// the query is not for one of the configured hosts, in which case it must be
/// forwarded to the real DNS server.
fn build_supercell_dns_reply_with(records: &SupercellDnsMap, query: &[u8]) -> Option<Vec<u8>> {
    if query.len() < 12 {
        return None;
    }
    let flags = u16::from_be_bytes([query[2], query[3]]);
    // Only standard queries; ignore responses and non-zero opcodes.
    if flags & 0x8000 != 0 || flags & 0x7800 != 0 {
        return None;
    }
    let qdcount = u16::from_be_bytes([query[4], query[5]]);
    if qdcount != 1 {
        return None;
    }
    let (name, off) = parse_dns_qname(query, 12)?;
    let ips = records.get(&name)?;
    if off + 4 > query.len() {
        return None;
    }
    let qtype = u16::from_be_bytes([query[off], query[off + 1]]);
    let qclass = u16::from_be_bytes([query[off + 2], query[off + 3]]);
    if qclass != 1 {
        return None;
    }
    let question_end = off + 4;
    // A -> static proxy IPs; any other type (AAAA, HTTPS, ...) -> NODATA so
    // the client cannot bypass the mapping through another record type.
    let answers: &[std::net::Ipv4Addr] = if qtype == 1 { ips } else { &[] };
    let mut out = Vec::with_capacity(question_end + answers.len() * 16);
    out.extend_from_slice(&query[..2]);
    let reply_flags = 0x8000u16 | (flags & 0x0100) | 0x0080 | 0x0400;
    out.extend_from_slice(&reply_flags.to_be_bytes());
    out.extend_from_slice(&1u16.to_be_bytes());
    out.extend_from_slice(&(answers.len() as u16).to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&0u16.to_be_bytes());
    out.extend_from_slice(&query[12..question_end]);
    for ip in answers {
        out.extend_from_slice(&[0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 60, 0, 4]);
        out.extend_from_slice(&ip.octets());
    }
    Some(out)
}

fn build_supercell_dns_reply(query: &[u8]) -> Option<Vec<u8>> {
    let map = supercell_dns_map().read().ok()?;
    if map.is_empty() {
        return None;
    }
    build_supercell_dns_reply_with(&map, query)
}

/// Cloudflare anycast VIP used for the X app API hosts. On LTE the carrier
/// path to the raw DNS answer (162.159.140.229 / 172.66.0.227) stalls after a
/// few post-handshake writes when the ClientHello was sent with OOB desync;
/// this shared Cloudflare VIP accepts the same SNI/Host and keeps the HTTP/2
/// connection alive on both LTE and Wi-Fi.
const X_CLOUDFLARE_EDGE_IP: std::net::Ipv4Addr = std::net::Ipv4Addr::new(104, 16, 133, 229);

/// Steer the X app's Cloudflare-hosted API hostnames to a stable edge VIP.
/// Only A queries are answered with the override; other record types get
/// NODATA so the resolver cannot bypass the mapping through AAAA/HTTPS hints.
fn build_x_dns_reply(query: &[u8]) -> Option<Vec<u8>> {
    if query.len() < 12 {
        return None;
    }
    let flags = u16::from_be_bytes([query[2], query[3]]);
    if flags & 0x8000 != 0 || flags & 0x7800 != 0 {
        return None;
    }
    if u16::from_be_bytes([query[4], query[5]]) != 1 {
        return None;
    }
    let (name, _) = parse_dns_qname(query, 12)?;
    if name != "api.x.com" && name != "chat-ws.x.com" {
        return None;
    }
    let mut map = SupercellDnsMap::new();
    map.insert(name, vec![X_CLOUDFLARE_EDGE_IP]);
    build_supercell_dns_reply_with(&map, query)
}

fn encode_udp_reply(source: std::net::SocketAddr, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(22 + payload.len());
    out.extend_from_slice(&[0, 0, 0]);
    match source.ip() {
        std::net::IpAddr::V4(ip) => {
            out.push(1);
            out.extend_from_slice(&ip.octets());
        }
        std::net::IpAddr::V6(ip) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
    }
    out.extend_from_slice(&source.port().to_be_bytes());
    out.extend_from_slice(payload);
    out
}

pub fn set_mss_clamp(mss: u16) {
    MSS_CLAMP.store(mss, Ordering::Release);
}

pub fn mss_clamp() -> u16 {
    MSS_CLAMP.load(Ordering::Acquire)
}

pub fn protect_raw_fd(fd: i32) -> bool {
    #[cfg(unix)]
    {
        protect_fd(fd as usize)
    }
    #[cfg(not(unix))]
    {
        let _ = fd;
        false
    }
}

/// Minimal protected UDP probe outside the relay: bind, protect, DNS query.
#[cfg(unix)]
pub fn protected_udp_probe() -> String {
    use std::net::UdpSocket;
    let socket = match UdpSocket::bind(("0.0.0.0", 0)) {
        Ok(s) => s,
        Err(e) => return format!("bind_failed={e}"),
    };
    let fd = {
        use std::os::fd::AsRawFd;
        socket.as_raw_fd()
    };
    let protected = protect_raw_fd(fd);
    let query: [u8; 29] = [
        0x12, 0x34, 0x01, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x07, b'e', b'x',
        b'a', b'm', b'p', b'l', b'e', 0x03, b'c', b'o', b'm', 0x00, 0x00, 0x01, 0x00, 0x01,
    ];
    if let Err(e) = socket.send_to(&query, ("8.8.8.8", 53)) {
        return format!("fd={fd} protected={protected} send_failed={e}");
    }
    let _ = socket.set_read_timeout(Some(std::time::Duration::from_secs(2)));
    let mut buf = [0u8; 512];
    match socket.recv_from(&mut buf) {
        Ok((n, src)) => format!("fd={fd} protected={protected} response={n} from={src}"),
        Err(e) => format!("fd={fd} protected={protected} recv_failed={e}"),
    }
}

#[cfg(not(unix))]
pub fn protected_udp_probe() -> String {
    "unsupported".into()
}

pub fn udp_protect_trace() -> String {
    UDP_PROTECT_TRACE
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

pub fn hedge_stats() -> String {
    HEDGE_STATS.lock().map(|s| s.clone()).unwrap_or_default()
}

pub fn last_connection_trace() -> String {
    CONNECTION_TRACE
        .lock()
        .map(|s| s.clone())
        .unwrap_or_default()
}

pub fn last_rule() -> String {
    RULE_TRACE.lock().map(|v| v.join(" | ")).unwrap_or_default()
}

pub fn clear_send_trace() {
    if let Ok(mut t) = SEND_TRACE.lock() {
        t.clear();
    }
}

pub fn send_trace() -> Vec<String> {
    SEND_TRACE.lock().map(|t| t.clone()).unwrap_or_default()
}

fn trace_send(len: usize, oob: bool) {
    if let Ok(mut t) = SEND_TRACE.lock() {
        t.push(format!("send(len={len},oob={oob})"));
    }
}
static PROTECT_FD: AtomicUsize = AtomicUsize::new(0);

pub fn set_protect_fd_callback(callback: Option<extern "C" fn(usize) -> bool>) {
    PROTECT_FD.store(callback.map(|f| f as usize).unwrap_or(0), Ordering::Release);
}

fn protect_fd(fd: usize) -> bool {
    let ptr = PROTECT_FD.load(Ordering::Acquire);
    if ptr == 0 {
        return false;
    }
    let cb: extern "C" fn(usize) -> bool = unsafe { std::mem::transmute(ptr) };
    cb(fd)
}

struct LiveTransport<'a> {
    stream: &'a mut TcpStream,
}

#[cfg(windows)]
mod winsock {
    #[link(name = "ws2_32")]
    extern "system" {
        pub fn send(s: usize, buf: *const u8, len: i32, flags: i32) -> i32;
        pub fn setsockopt(
            s: usize,
            level: i32,
            optname: i32,
            optval: *const u8,
            optlen: i32,
        ) -> i32;
        pub fn WSAGetLastError() -> i32;
    }

    pub const MSG_OOB: i32 = 0x1;
    pub const IPPROTO_IP: i32 = 0;
    pub const IP_TTL: i32 = 4;

    pub fn last_error() -> std::io::Error {
        std::io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
    }
}

impl RawTransport for LiveTransport<'_> {
    fn send(&mut self, data: &[u8], oob: bool) -> io::Result<()> {
        trace_send(data.len(), oob);
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let fd = self.stream.as_raw_fd();
            // ciadpi -o P sends the byte at the split position as the TCP
            // urgent byte; the suffix remains normal stream data. Sending the
            // last byte of the whole suffix is a different primitive.
            let mut sent = 0usize;
            if oob && !data.is_empty() {
                // ciadpi send_oob() replaces the split byte with the OOB
                // character (default 'a') before sending it urgent.
                let urgent = [b'a'];
                let n = unsafe {
                    libc::send(fd, urgent.as_ptr() as *const libc::c_void, 1, libc::MSG_OOB)
                };
                if n < 0 {
                    return Err(io::Error::last_os_error());
                }
                sent = 1;
            }
            while sent < data.len() {
                let n = unsafe {
                    libc::send(
                        fd,
                        data[sent..].as_ptr() as *const libc::c_void,
                        data.len() - sent,
                        0,
                    )
                };
                if n < 0 {
                    return Err(io::Error::last_os_error());
                }
                sent += n as usize;
            }
            return Ok(());
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            let mut sent = 0usize;
            if oob && !data.is_empty() {
                let sock = self.stream.as_raw_socket() as usize;
                let urgent = [b'a'];
                let n = unsafe {
                    winsock::send(
                        sock,
                        urgent.as_ptr(),
                        urgent.len() as i32,
                        winsock::MSG_OOB,
                    )
                };
                if n < 0 {
                    return Err(winsock::last_error());
                }
                sent = 1;
            }
            while sent < data.len() {
                match self.stream.try_write(&data[sent..]) {
                    Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero")),
                    Ok(n) => sent += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::yield_now(),
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = oob;
            let mut sent = 0usize;
            while sent < data.len() {
                match self.stream.try_write(&data[sent..]) {
                    Ok(0) => return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero")),
                    Ok(n) => sent += n,
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::yield_now(),
                    Err(e) => return Err(e),
                }
            }
            Ok(())
        }
    }

    fn send_oob_urgent(&mut self, prefix: &[u8]) -> io::Result<()> {
        trace_send(prefix.len() + 1, true);
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let fd = self.stream.as_raw_fd();
            // Exactly ciadpi send_oob(): prefix + 'a' in one MSG_OOB call.
            let mut combined = prefix.to_vec();
            combined.push(b'a');
            let n = unsafe {
                libc::send(
                    fd,
                    combined.as_ptr() as *const libc::c_void,
                    combined.len(),
                    libc::MSG_OOB,
                )
            };
            if n < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            let sock = self.stream.as_raw_socket() as usize;
            let mut combined = prefix.to_vec();
            combined.push(b'a');
            let mut sent = 0usize;
            while sent < combined.len() {
                let n = unsafe {
                    winsock::send(
                        sock,
                        combined[sent..].as_ptr(),
                        (combined.len() - sent) as i32,
                        winsock::MSG_OOB,
                    )
                };
                if n < 0 {
                    return Err(winsock::last_error());
                }
                if n == 0 {
                    return Err(io::Error::new(io::ErrorKind::WriteZero, "oob write zero"));
                }
                sent += n as usize;
            }
            Ok(())
        }
        #[cfg(not(any(unix, windows)))]
        {
            if !prefix.is_empty() {
                let mut sent = 0usize;
                while sent < prefix.len() {
                    match self.stream.try_write(&prefix[sent..]) {
                        Ok(0) => {
                            return Err(io::Error::new(io::ErrorKind::WriteZero, "write zero"))
                        }
                        Ok(n) => sent += n,
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => std::thread::yield_now(),
                        Err(e) => return Err(e),
                    }
                }
            }
            let _ = self.send(b"a", true);
            Ok(())
        }
    }

    fn set_ttl(&mut self, ttl: u8) -> io::Result<()> {
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            let fd = self.stream.as_raw_fd();
            let value = ttl as libc::c_int;
            let rc = unsafe {
                libc::setsockopt(
                    fd,
                    libc::IPPROTO_IP,
                    libc::IP_TTL,
                    &value as *const _ as *const libc::c_void,
                    std::mem::size_of_val(&value) as libc::socklen_t,
                )
            };
            if rc != 0 {
                return Err(io::Error::last_os_error());
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            let sock = self.stream.as_raw_socket() as usize;
            let value = ttl as u32;
            let rc = unsafe {
                winsock::setsockopt(
                    sock,
                    winsock::IPPROTO_IP,
                    winsock::IP_TTL,
                    &value as *const u32 as *const u8,
                    std::mem::size_of_val(&value) as i32,
                )
            };
            if rc != 0 {
                return Err(winsock::last_error());
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = ttl;
        }
        Ok(())
    }

    fn delay(&mut self, millis: u64) {
        if millis > 0 {
            std::thread::sleep(std::time::Duration::from_millis(millis));
        }
    }
}

/// Runtime flag carried by the native config. Hedging is opt-in.
#[derive(Debug, Clone, Copy)]
pub struct HedgeSettings {
    pub enabled: bool,
    pub max_parallel: usize,
}

impl Default for HedgeSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            max_parallel: 3,
        }
    }
}

fn alt_strategy() -> Strategy {
    Strategy {
        schema: 1,
        name: "hedge-split1".into(),
        default: vec![crate::strategy::Primitive::Split { pos: 1 }],
        position_policy: crate::strategy::PositionPolicy::Auto,
        hosts: Default::default(),
    }
}

#[derive(Default)]
struct HostGate {
    success: bool,
    last_failure_ms: Option<u64>,
    last_race_ms: Option<u64>,
}

static HEDGE_GATE: std::sync::Mutex<Option<std::collections::HashMap<String, HostGate>>> =
    std::sync::Mutex::new(None);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn should_hedge_host(host: &str) -> bool {
    let now = now_ms();
    let mut guard = HEDGE_GATE.lock().ok();
    let Some(map) = guard.as_mut() else {
        return false;
    };
    let map = map.get_or_insert_with(Default::default);
    let Some(g) = map.get(host) else {
        return false;
    };
    g.success
        && g.last_failure_ms
            .is_some_and(|t| now.saturating_sub(t) <= 60_000)
        && g.last_race_ms
            .is_none_or(|t| now.saturating_sub(t) >= 60_000)
}

fn mark_hedge_success(host: &str) {
    if let Ok(mut guard) = HEDGE_GATE.lock() {
        guard
            .get_or_insert_with(Default::default)
            .entry(host.to_string())
            .or_default()
            .success = true;
    }
}

fn mark_hedge_failure(host: &str) {
    if let Ok(mut guard) = HEDGE_GATE.lock() {
        let g = guard
            .get_or_insert_with(Default::default)
            .entry(host.to_string())
            .or_default();
        g.last_failure_ms = Some(now_ms());
    }
}

fn mark_hedge_race(host: &str) {
    if let Ok(mut guard) = HEDGE_GATE.lock() {
        guard
            .get_or_insert_with(Default::default)
            .entry(host.to_string())
            .or_default()
            .last_race_ms = Some(now_ms());
    }
}

/// Listener path with optional production hedging. When enabled, one client
/// connection races the active strategy against OOB3.
pub async fn serve_with_router_hedged(
    listener: TcpListener,
    router: Arc<HotSwapRouter>,
    settings: HedgeSettings,
) -> io::Result<()> {
    loop {
        let (client, _) = listener.accept().await?;
        let snap = router.snapshot_arc();
        if settings.enabled {
            let mut strategies = vec![(*snap.strategy).clone(), alt_strategy()];
            strategies.truncate(settings.max_parallel.clamp(2, 3));
            tokio::spawn(async move {
                if let Err(e) = serve_connection_hedged(client, strategies).await {
                    tracing::warn!(error = %e, "hedged SOCKS5 connection failed");
                }
            });
        } else {
            tokio::spawn(async move {
                if let Err(e) =
                    serve_connection_with_strategy(client, Some((*snap.strategy).clone())).await
                {
                    tracing::warn!(error = %e, "router SOCKS5 connection failed");
                }
            });
        }
    }
}

/// Hedged first-flight path: one incoming connection races 2..3 strategies.
/// The first target that acknowledges the first flight wins; the other target
/// futures are aborted immediately. This is the production-shape integration
/// point for `hedging::HedgingRouter`.
pub async fn serve_connection_hedged(
    client: TcpStream,
    strategies: Vec<Strategy>,
) -> io::Result<()> {
    if strategies.len() < 2 {
        return serve_connection_with_strategy_count(client, strategies.into_iter().next())
            .await
            .map(|_| ());
    }
    let (mut reader, mut writer) = client.into_split();
    let request = accept_handshake(&mut reader, &mut writer)
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let (host, port) = match &request.target {
        Target::Domain(host, port) => (host.clone(), *port),
        Target::Ipv4(ip, port) => (ip.to_string(), *port),
        Target::Ipv6(ip, port) => (ip.to_string(), *port),
    };
    send_reply(&mut writer, 0, None)
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut client = reader
        .reunite(writer)
        .map_err(|_| io::Error::other("reunite failed"))?;

    let mut first = Vec::with_capacity(8192);
    let mut buf = [0u8; 4096];
    loop {
        let n = tokio::time::timeout(std::time::Duration::from_secs(3), client.read(&mut buf))
            .await
            .map_err(|_| {
                io::Error::new(io::ErrorKind::TimedOut, "hedged first flight timeout")
            })??;
        if n == 0 {
            return Ok(());
        }
        first.extend_from_slice(&buf[..n]);
        let parsed = strategies
            .iter()
            .all(|s| plan_first_flight(&first, s, &host).is_ok());
        if parsed {
            break;
        }
        if first.len() > 16_384 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "first flight too large",
            ));
        }
    }

    let route_host = crate::tls::parse_client_hello(&first)
        .ok()
        .and_then(|h| h.sni)
        .unwrap_or_else(|| host.clone());
    let mut strategies = strategies;
    let gated = strategies.len() > 1 && should_hedge_host(&route_host);
    if gated {
        mark_hedge_race(&route_host);
    } else {
        strategies.truncate(1);
    }
    let sent_log = Arc::new(std::sync::Mutex::new(Vec::<(usize, usize)>::new()));
    let mut set = tokio::task::JoinSet::new();
    for (index, strategy) in strategies.into_iter().take(3).enumerate() {
        let first = first.clone();
        let host = host.clone();
        let route_host = route_host.clone();
        let sent_log = sent_log.clone();
        set.spawn(async move {
            let mut target = connect_protected(&host, port).await?;
            target.set_nodelay(true)?;
            let plan = plan_first_flight(&first, &strategy, &route_host)
                .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
            let sent = plan.iter().map(|s| s.data.len()).sum::<usize>();
            if let Ok(mut log) = sent_log.lock() {
                log.push((index, sent));
            }
            {
                let mut transport = LiveTransport {
                    stream: &mut target,
                };
                write_raw_segments(&mut transport, &plan)?;
            }
            target.flush().await?;
            let mut response = [0u8; 4096];
            let n = tokio::time::timeout(
                std::time::Duration::from_millis(2_000),
                target.read(&mut response),
            )
            .await
            .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "hedged target timeout"))??;
            if n == 0 {
                return Err(io::Error::new(
                    io::ErrorKind::UnexpectedEof,
                    "hedged target eof",
                ));
            }
            Ok::<_, io::Error>((target, response[..n].to_vec(), sent, index))
        });
    }
    while let Some(joined) = set.join_next().await {
        match joined {
            Ok(Ok((target, response, sent, winner))) => {
                set.abort_all();
                let entries = sent_log.lock().map(|v| v.clone()).unwrap_or_default();
                let losers: usize = entries
                    .iter()
                    .filter(|(i, _)| *i != winner)
                    .map(|(_, b)| *b)
                    .sum();
                if let Ok(mut slot) = HEDGE_STATS.lock() {
                    *slot = format!(
                        "winner={winner} sent_winner={sent} sent_loser_bytes={losers} attempts={} gated={gated}",
                        entries.len()
                    );
                }
                mark_hedge_success(&host);
                client.write_all(&response).await?;
                let stats = relay::relay(client, target).await?;
                tracing::debug!(?stats, sent, "hedged winner relay done");
                return Ok(());
            }
            _ => continue,
        }
    }
    if gated {
        mark_hedge_failure(&host);
    }
    Err(io::Error::new(
        io::ErrorKind::ConnectionAborted,
        "all hedge attempts failed",
    ))
}

fn parse_udp_datagram(packet: &[u8]) -> Option<(Target, Vec<u8>)> {
    if packet.len() < 4 || packet[0] != 0 || packet[1] != 0 || packet[2] != 0 {
        return None;
    }
    let atyp = packet[3];
    let (target, used) = match atyp {
        1 => {
            if packet.len() < 10 {
                return None;
            }
            let ip = std::net::Ipv4Addr::new(packet[4], packet[5], packet[6], packet[7]);
            (
                Target::Ipv4(ip, u16::from_be_bytes([packet[8], packet[9]])),
                10,
            )
        }
        3 => {
            let len = *packet.get(4)? as usize;
            if packet.len() < 5 + len + 2 {
                return None;
            }
            let host = String::from_utf8(packet[5..5 + len].to_vec()).ok()?;
            let port = u16::from_be_bytes([packet[5 + len], packet[6 + len]]);
            (Target::Domain(host, port), 7 + len)
        }
        4 => {
            if packet.len() < 22 {
                return None;
            }
            let mut octets = [0u8; 16];
            octets.copy_from_slice(&packet[4..20]);
            (
                Target::Ipv6(
                    std::net::Ipv6Addr::from(octets),
                    u16::from_be_bytes([packet[20], packet[21]]),
                ),
                22,
            )
        }
        _ => return None,
    };
    Some((target, packet[used..].to_vec()))
}

async fn serve_udp_associate(
    mut reader: tokio::net::tcp::OwnedReadHalf,
    mut writer: tokio::net::tcp::OwnedWriteHalf,
    _request: crate::socks5::Request,
) -> io::Result<()> {
    if UDP_ASSOCIATIONS.fetch_add(1, Ordering::AcqRel) >= MAX_UDP_ASSOCIATIONS {
        UDP_ASSOCIATIONS.fetch_sub(1, Ordering::AcqRel);
        let _ = send_reply(&mut writer, 5, None).await;
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "too many UDP associations",
        ));
    }
    // Three sockets: client-facing relay, target-facing egress, and upstream
    // DNS socket for internal-DNS forwarding. All must be protected.
    let client_relay = tokio::net::UdpSocket::bind(("0.0.0.0", 0)).await?;
    let target_socket = tokio::net::UdpSocket::bind(("0.0.0.0", 0)).await?;
    let dns_socket = tokio::net::UdpSocket::bind(("0.0.0.0", 0)).await?;
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // client_relay talks to the local SOCKS5 client (hev-socks5-tunnel
        // on 127.0.0.1). Binding it to the physical interface would break
        // loopback delivery on desktop, so only external sockets are bound.
        let target_fd = target_socket.as_raw_fd();
        let dns_fd = dns_socket.as_raw_fd();
        let target_ok = protect_fd(target_fd as usize);
        let dns_ok = protect_fd(dns_fd as usize);
        if let Ok(mut slot) = UDP_PROTECT_TRACE.lock() {
            *slot = format!(
                "client_ok=true target_ok={target_ok} dns_ok={dns_ok} target_fd={target_fd}"
            );
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawSocket;
        let target_socket_raw = target_socket.as_raw_socket();
        let dns_socket_raw = dns_socket.as_raw_socket();
        let target_ok = protect_fd(target_socket_raw as usize);
        let dns_ok = protect_fd(dns_socket_raw as usize);
        if let Ok(mut slot) = UDP_PROTECT_TRACE.lock() {
            *slot = format!(
                "client_ok=true target_ok={target_ok} dns_ok={dns_ok} target_fd={target_socket_raw}"
            );
        }
    }
    let relay_port = client_relay.local_addr()?.port();
    let relay_addr: std::net::SocketAddr = (std::net::Ipv4Addr::LOCALHOST, relay_port).into();
    send_reply(&mut writer, 0, Some(relay_addr))
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut client_addr: Option<std::net::SocketAddr> = None;
    // Discord voice/RTC uses a strict UDP DPI rule. Among the first packets
    // of every new Discord voice target (plus every STUN / IP-discovery
    // probe) replay a captured active-media blob like zapret's UDP "fake"
    // desync so the DPI classifies the flow as established media.
    let mut discord_fake_target: Option<std::net::SocketAddr> = None;
    let mut discord_fake_left: u8 = 3;
    let mut client_buf = vec![0u8; UDP_BUFFER_SIZE];
    let mut target_buf = vec![0u8; UDP_BUFFER_SIZE];
    let mut dns_buf = vec![0u8; UDP_BUFFER_SIZE];
    let mut control = [0u8; 1];
    let internal_dns_addr = std::net::SocketAddr::new(
        std::net::IpAddr::V4(std::net::Ipv4Addr::new(10, 10, 10, 1)),
        INTERNAL_DNS_PORT,
    );
    let result = loop {
        tokio::select! {
            _ = tokio::time::sleep(UDP_IDLE_TIMEOUT) => break Ok(()),
            closed = reader.read(&mut control) => {
                if let Err(e) = closed { break Err(e); }
                break Ok(());
            }
            received = client_relay.recv_from(&mut client_buf) => {
                let (n, src) = match received { Ok(v) => v, Err(_) => continue };
                client_addr = Some(src);
                let Some((target, payload)) = parse_udp_datagram(&client_buf[..n]) else { continue; };
                let host = target.host();
                let port = target.port();
                let internal_dns = port == INTERNAL_DNS_PORT && host == INTERNAL_DNS_HOST;
                if port == 853 && block_dot() && host == INTERNAL_DNS_HOST {
                    continue;
                }
                // hev-socks5-tunnel sends raw IPv4 targets. Avoid spawning a
                // blocking getaddrinfo lookup for every UDP datagram (voice,
                // QUIC and DNS would otherwise pay a resolver round-trip per
                // packet). Resolve only genuine domain targets.
                let resolved: Option<std::net::SocketAddr> = match &target {
                    Target::Ipv4(ip, p) => Some(std::net::SocketAddr::new(
                        std::net::IpAddr::V4(*ip),
                        *p,
                    )),
                    Target::Ipv6(_, _) => None,
                    Target::Domain(domain, p) => tokio::net::lookup_host((domain.as_str(), *p))
                        .await
                        .ok()
                        .and_then(|mut it| it.find(|a| !a.is_ipv6())),
                };
                if port == INTERNAL_DNS_PORT {
                    if let Some(reply) = build_supercell_dns_reply(&payload)
                        .or_else(|| build_x_dns_reply(&payload))
                    {
                        let source = if internal_dns {
                            Some(internal_dns_addr)
                        } else {
                            match &target {
                                Target::Ipv4(ip, p) => {
                                    Some(std::net::SocketAddr::new(std::net::IpAddr::V4(*ip), *p))
                                }
                                Target::Ipv6(ip, p) => {
                                    Some(std::net::SocketAddr::new(std::net::IpAddr::V6(*ip), *p))
                                }
                                Target::Domain(_, _) => resolved,
                            }
                        };
                        if let Some(source) = source {
                            let out = encode_udp_reply(source, &reply);
                            let _ = client_relay.send_to(&out, src).await;
                            continue;
                        }
                    }
                    if internal_dns {
                        // Not a Supercell game name: forward to a regular
                        // upstream resolver; the reply is re-branded below as
                        // coming from 10.10.10.1:53.
                        let idx = DNS_ROUND_ROBIN.fetch_add(1, Ordering::Relaxed) % UPSTREAM_DNS.len();
                        let upstream = std::net::SocketAddr::new(
                            std::net::IpAddr::V4(UPSTREAM_DNS[idx]),
                            INTERNAL_DNS_PORT,
                        );
                        let _ = dns_socket.send_to(&payload, upstream).await;
                        continue;
                    }
                }
                if let Some(addr) = resolved {
                    if port == 443 && payload.first().is_some_and(|b| b & 0xc0 == 0xc0) {
                        for _ in 0..QUIC_FAKE_COUNT {
                            let _ = target_socket
                                .send_to(include_bytes!("../assets/quic_initial.bin"), addr)
                                .await;
                        }
                    }
                    if is_discord_voice_port(port) {
                        if discord_fake_target != Some(addr) {
                            discord_fake_target = Some(addr);
                            discord_fake_left = 3;
                        }
                        let explicit_probe = is_discord_voice_probe(&payload);
                        if explicit_probe || discord_fake_left > 0 {
                            for _ in 0..DISCORD_VOICE_FAKE_REPEATS {
                                let _ = target_socket.send_to(DISCORD_VOICE_FAKE, addr).await;
                            }
                            if !explicit_probe {
                                discord_fake_left = discord_fake_left.saturating_sub(1);
                            }
                        }
                    }
                    let _ = target_socket.send_to(&payload, addr).await;
                }
            }
            received = dns_socket.recv_from(&mut dns_buf) => {
                let (n, _src) = match received { Ok(v) => v, Err(_) => continue };
                let Some(client) = client_addr else { continue; };
                let out = encode_udp_reply(internal_dns_addr, &dns_buf[..n]);
                let _ = client_relay.send_to(&out, client).await;
            }
            received = target_socket.recv_from(&mut target_buf) => {
                // On Windows an ICMP port-unreachable from an earlier UDP
                // send can surface as WSAECONNRESET here; keep the association.
                let (n, src) = match received { Ok(v) => v, Err(_) => continue };
                let Some(client) = client_addr else { continue; };
                let out = encode_udp_reply(src, &target_buf[..n]);
                let _ = client_relay.send_to(&out, client).await;
            }
        }
    };
    UDP_ASSOCIATIONS.fetch_sub(1, Ordering::AcqRel);
    result
}

async fn connect_protected(host: &str, port: u16) -> io::Result<TcpStream> {
    if port == 853 && block_dot() && host == INTERNAL_DNS_HOST {
        return Err(io::Error::new(
            io::ErrorKind::ConnectionRefused,
            "DNS-over-TLS to internal DNS blocked to fall back to plain DNS",
        ));
    }
    let mut last = None;
    for addr in tokio::net::lookup_host((host, port)).await? {
        // Android tunnel is IPv4-only; an IPv6 socket can connect but its
        // response path is not protected by the legacy VPN route.
        if addr.is_ipv6() {
            continue;
        }
        let socket = tokio::net::TcpSocket::new_v4()?;
        #[cfg(unix)]
        {
            use std::os::fd::AsRawFd;
            if !addr.ip().is_loopback() {
                let _ = protect_fd(socket.as_raw_fd() as usize);
            }
            let mss = MSS_CLAMP.load(Ordering::Acquire);
            if mss > 0 {
                let value: libc::c_int = mss as libc::c_int;
                unsafe {
                    let _ = libc::setsockopt(
                        socket.as_raw_fd(),
                        libc::IPPROTO_TCP,
                        libc::TCP_MAXSEG,
                        &value as *const _ as *const libc::c_void,
                        std::mem::size_of::<libc::c_int>() as libc::socklen_t,
                    );
                }
            }
        }
        #[cfg(windows)]
        {
            use std::os::windows::io::AsRawSocket;
            if !addr.ip().is_loopback() {
                let _ = protect_fd(socket.as_raw_socket() as usize);
            }
        }
        match socket.connect(addr).await {
            Ok(stream) => return Ok(stream),
            Err(e) => last = Some(e),
        }
    }
    Err(last.unwrap_or_else(|| io::Error::new(io::ErrorKind::AddrNotAvailable, "no address")))
}

pub fn last_first_flight_segments() -> usize {
    LAST_FIRST_FLIGHT_SEGMENTS.load(Ordering::Acquire)
}

pub async fn serve(listener: TcpListener) -> io::Result<()> {
    loop {
        let (client, peer) = listener.accept().await?;
        tracing::debug!(?peer, "accepted SOCKS5 client");
        tokio::spawn(async move {
            if let Err(e) = serve_connection(client).await {
                tracing::warn!(error = %e, "SOCKS5 connection failed");
            }
        });
    }
}

pub async fn serve_with_router(
    listener: TcpListener,
    router: Arc<HotSwapRouter>,
) -> io::Result<()> {
    loop {
        let (client, _) = listener.accept().await?;
        let snap = router.snapshot_arc();
        tokio::spawn(async move {
            if let Err(e) =
                serve_connection_with_strategy(client, Some((*snap.strategy).clone())).await
            {
                tracing::warn!(error = %e, "router SOCKS5 connection failed");
            }
        });
    }
}

pub async fn serve_connection(client: TcpStream) -> io::Result<()> {
    serve_connection_with_strategy(client, None).await
}

const DISCORD_VOICE_FAKE: &[u8] = include_bytes!("../assets/discord_voice.bin");
const DISCORD_VOICE_FAKE_REPEATS: usize = 6;

fn is_discord_voice_port(port: u16) -> bool {
    (19294..=19344).contains(&port) || (50000..=50100).contains(&port)
}

fn is_stun_packet(payload: &[u8]) -> bool {
    payload.len() >= 20
        && payload[0] & 0xc0 == 0
        && payload[4..8] == [0x21, 0x12, 0xa4, 0x42]
}

fn is_discord_ip_discovery(payload: &[u8]) -> bool {
    payload.len() >= 74
        && payload[0] == 0x00
        && (payload[1] == 0x01 || payload[1] == 0x02)
        && payload[2] == 0x00
        && payload[3] == 0x46
}

fn is_discord_voice_probe(payload: &[u8]) -> bool {
    is_stun_packet(payload) || is_discord_ip_discovery(payload)
}

/// Production/Tokio path with an optional strategy. The first client flight
/// is read, planned and written to the target before the normal relay starts.
pub async fn serve_connection_with_strategy(
    client: TcpStream,
    strategy: Option<Strategy>,
) -> io::Result<()> {
    serve_connection_with_strategy_count(client, strategy)
        .await
        .map(|_| ())
}

/// Same path, returning the number of first-flight segments actually written.
pub async fn serve_connection_with_strategy_count(
    client: TcpStream,
    strategy: Option<Strategy>,
) -> io::Result<usize> {
    let (mut reader, mut writer) = client.into_split();
    let request = accept_handshake(&mut reader, &mut writer)
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    if request.command == 3 {
        return serve_udp_associate(reader, writer, request)
            .await
            .map(|_| 0);
    }
    let (host, port) = match &request.target {
        Target::Domain(host, port) => (host.clone(), *port),
        Target::Ipv4(ip, port) => (ip.to_string(), *port),
        Target::Ipv6(ip, port) => (ip.to_string(), *port),
    };
    if let Some(strategy) = &strategy {
        let pattern = strategy.matched_pattern(&host).unwrap_or("<default>");
        if pattern != "<default>" {
            let primitives = strategy
                .for_host(&host)
                .iter()
                .map(|p| p.label())
                .collect::<Vec<_>>()
                .join("+");
            if let Ok(mut trace) = RULE_TRACE.lock() {
                trace.push(format!("target {host} -> {pattern} [{primitives}]"));
                if trace.len() > 20 {
                    trace.remove(0);
                }
            }
        }
    }
    let mut target = match connect_protected(&host, port).await {
        Ok(stream) => stream,
        Err(e) => {
            if let Some(strategy) = &strategy {
                let rule = strategy.matched_pattern(&host).unwrap_or("<default>");
                let primitives = strategy
                    .for_host(&host)
                    .iter()
                    .map(|p| p.label())
                    .collect::<Vec<_>>()
                    .join("+");
                if let Ok(mut slot) = CONNECTION_TRACE.lock() {
                    *slot = format!(
                        "host={host} sni=? rule={rule} primitives=[{primitives}] sends=[] failure_phase=connect error={e}"
                    );
                }
            }
            let _ = send_reply(&mut writer, 5, None).await;
            return Err(e);
        }
    };
    send_reply(&mut writer, 0, target.peer_addr().ok())
        .await
        .map_err(|e| io::Error::new(io::ErrorKind::InvalidData, e))?;
    let mut client = reader
        .reunite(writer)
        .map_err(|_| io::Error::other("reunite failed"))?;

    let mut segments_written = 0usize;
    if let Some(strategy) = strategy {
        clear_send_trace();
        // A desync split must reach the target as separate TCP segments.
        // Without TCP_NODELAY the kernel can coalesce the two writes.
        target.set_nodelay(true)?;
        let mut first = Vec::with_capacity(8192);
        let mut buf = [0u8; 4096];
        loop {
            let n = tokio::time::timeout(std::time::Duration::from_secs(3), client.read(&mut buf))
                .await
                .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "first flight timeout"))??;
            if n == 0 {
                return Ok(0);
            }
            first.extend_from_slice(&buf[..n]);
            let route_host = crate::tls::parse_client_hello(&first)
                .ok()
                .and_then(|h| h.sni)
                .unwrap_or_else(|| host.clone());
            match plan_first_flight(&first, &strategy, &route_host) {
                Ok(plan) => {
                    if let Ok(h) = crate::tls::parse_client_hello(&first) {
                        if let Some(sni) = h.sni.as_deref() {
                            let pattern = strategy.matched_pattern(sni).unwrap_or("<default>");
                            if pattern != "<default>" {
                                if let Ok(mut trace) = RULE_TRACE.lock() {
                                    trace.push(format!("{sni} -> {pattern}"));
                                    if trace.len() > 20 {
                                        trace.remove(0);
                                    }
                                }
                            }
                        }
                    }
                    LAST_FIRST_FLIGHT_SEGMENTS.store(plan.len(), Ordering::Release);
                    {
                        let mut transport = LiveTransport {
                            stream: &mut target,
                        };
                        write_raw_segments(&mut transport, &plan)?;
                    }
                    target.flush().await?;
                    let rule = strategy.matched_pattern(&route_host).unwrap_or("<default>");
                    let primitives = strategy
                        .for_host(&host)
                        .iter()
                        .map(|p| p.label())
                        .collect::<Vec<_>>()
                        .join("+");
                    let sends = send_trace().join("|");
                    let sni = crate::tls::parse_client_hello(&first)
                        .ok()
                        .and_then(|h| h.sni)
                        .unwrap_or_else(|| "?".into());
                    let target_ip = target
                        .peer_addr()
                        .map(|a| a.ip().to_string())
                        .unwrap_or_else(|_| "?".into());
                    if let Ok(mut slot) = CONNECTION_TRACE.lock() {
                        *slot = format!(
                            "host={host} sni={sni} target_ip={target_ip} rule={rule} primitives=[{primitives}] sends=[{sends}] failure_phase=ok"
                        );
                    }
                    segments_written += plan.len();
                    tracing::debug!("first flight written through strategy");
                    break;
                }
                // Incomplete TLS: wait for the next TCP segment (not an error).
                Err(crate::pipeline::PipelineError::Tls(crate::tls::ParseError::Truncated {
                    ..
                })) => continue,
                Err(e) => {
                    let rule = strategy.matched_pattern(&route_host).unwrap_or("<default>");
                    let primitives = strategy
                        .for_host(&host)
                        .iter()
                        .map(|p| p.label())
                        .collect::<Vec<_>>()
                        .join("+");
                    let sni = crate::tls::parse_client_hello(&first)
                        .ok()
                        .and_then(|h| h.sni)
                        .unwrap_or_else(|| "?".into());
                    let target_ip = target
                        .peer_addr()
                        .map(|a| a.ip().to_string())
                        .unwrap_or_else(|_| "?".into());
                    if let Ok(mut slot) = CONNECTION_TRACE.lock() {
                        *slot = format!(
                            "host={host} sni={sni} target_ip={target_ip} rule={rule} primitives=[{primitives}] sends=[] failure_phase=first-flight error={e}"
                        );
                    }
                    return Err(io::Error::new(io::ErrorKind::InvalidData, e));
                }
            }
        }
    }
    let stats = relay::relay(client, target).await?;
    tracing::debug!(?stats, "SOCKS5 relay done");
    Ok(segments_written)
}

#[cfg(test)]
mod hedge_gate_tests {
    use super::*;

    #[test]
    fn hedge_gate_requires_success_recent_failure_and_cooldown() {
        let host = "gate-test.invalid";
        assert!(
            !should_hedge_host(host),
            "healthy/no history must not hedge"
        );
        mark_hedge_success(host);
        assert!(
            !should_hedge_host(host),
            "success without failure must not hedge"
        );
        mark_hedge_failure(host);
        assert!(
            should_hedge_host(host),
            "success + recent failure must open gate"
        );
        mark_hedge_race(host);
        assert!(!should_hedge_host(host), "cooldown must close gate");
    }
}
#[cfg(test)]
mod hedge_default_tests {
    use super::*;
    #[test]
    fn hedge_settings_default_off() {
        assert!(!HedgeSettings::default().enabled);
        assert_eq!(HedgeSettings::default().max_parallel, 3);
    }
}

#[cfg(test)]
mod udp_tests {
    use super::*;

    #[test]
    fn udp_demux_parses_domain_and_preserves_payload() {
        let host = b"example.com";
        let mut packet = vec![0, 0, 0, 3, host.len() as u8];
        packet.extend_from_slice(host);
        packet.extend_from_slice(&443u16.to_be_bytes());
        packet.extend_from_slice(b"payload");
        let (target, payload) = parse_udp_datagram(&packet).unwrap();
        assert_eq!(target.host(), "example.com");
        assert_eq!(target.port(), 443);
        assert_eq!(payload, b"payload");
    }

    #[test]
    fn fake_initial_count_matches_ciadpi() {
        assert_eq!(QUIC_FAKE_COUNT, 11, "ciadpi -a 11");
    }

    #[test]
    fn udp_limits_are_bounded() {
        assert!(MAX_UDP_ASSOCIATIONS >= 512);
        assert_eq!(UDP_IDLE_TIMEOUT, std::time::Duration::from_secs(60));
    }

    #[test]
    fn udp_demux_parses_ipv4_and_rejects_fragments() {
        let mut packet = vec![0, 0, 0, 1, 1, 2, 3, 4];
        packet.extend_from_slice(&53u16.to_be_bytes());
        packet.extend_from_slice(b"dns");
        assert_eq!(parse_udp_datagram(&packet).unwrap().1, b"dns");
        packet[2] = 1; // FRAG != 0
        assert!(parse_udp_datagram(&packet).is_none());
    }

    fn dns_query(id: u16, name: &str, qtype: u16) -> Vec<u8> {
        let mut q = Vec::new();
        q.extend_from_slice(&id.to_be_bytes());
        q.extend_from_slice(&0x0100u16.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q.extend_from_slice(&[0, 0, 0, 0, 0, 0]);
        for label in name.split('.') {
            q.push(label.len() as u8);
            q.extend_from_slice(label.as_bytes());
        }
        q.push(0);
        q.extend_from_slice(&qtype.to_be_bytes());
        q.extend_from_slice(&1u16.to_be_bytes());
        q
    }

    #[test]
    fn supercell_dns_answers_only_configured_hosts() {
        let mut map = SupercellDnsMap::new();
        map.insert(
            "game.clashofclans.com".into(),
            vec![
                std::net::Ipv4Addr::new(81, 17, 20, 86),
                std::net::Ipv4Addr::new(81, 17, 20, 87),
            ],
        );
        map.insert(
            "game.brawlstarsgame.com".into(),
            vec![std::net::Ipv4Addr::new(62, 233, 36, 83)],
        );
        let query = dns_query(0x1234, "Game.ClashOfClans.com", 1);
        let reply = build_supercell_dns_reply_with(&map, &query).expect("intercepted");
        assert_eq!(&reply[..2], &[0x12, 0x34]);
        assert_eq!(reply[2] & 0x80, 0x80, "QR set");
        assert_eq!(u16::from_be_bytes([reply[6], reply[7]]), 2, "ANCOUNT");
        let question_end = query.len();
        assert_eq!(&reply[12..question_end], &query[12..]);
        assert_eq!(
            &reply[question_end + 12..question_end + 16],
            &[81, 17, 20, 86]
        );
        assert_eq!(
            &reply[question_end + 28..question_end + 32],
            &[81, 17, 20, 87]
        );

        // AAAA -> NODATA (still intercepted, no AAAA leak).
        let aaaa = dns_query(0x2222, "game.clashofclans.com", 28);
        let nodata = build_supercell_dns_reply_with(&map, &aaaa).expect("intercepted");
        assert_eq!(u16::from_be_bytes([nodata[6], nodata[7]]), 0);

        // Any other domain is not intercepted and must be forwarded normally.
        let other = dns_query(0x3333, "example.com", 1);
        assert!(build_supercell_dns_reply_with(&map, &other).is_none());
        let sub = dns_query(0x4444, "play.game.clashofclans.com", 1);
        assert!(build_supercell_dns_reply_with(&map, &sub).is_none());
    }

    #[test]
    fn supercell_dns_rejects_malformed_and_compressed_queries() {
        let mut map = SupercellDnsMap::new();
        map.insert(
            "game.clashofclans.com".into(),
            vec![std::net::Ipv4Addr::new(81, 17, 20, 86)],
        );
        assert!(build_supercell_dns_reply_with(&map, &[0u8; 5]).is_none());
        let mut compressed = dns_query(1, "game.clashofclans.com", 1);
        compressed[12] = 0xc0;
        assert!(build_supercell_dns_reply_with(&map, &compressed).is_none());
        let mut response = dns_query(1, "game.clashofclans.com", 1);
        response[2] |= 0x80;
        assert!(build_supercell_dns_reply_with(&map, &response).is_none());
    }

    #[test]
    fn x_api_dns_override_maps_only_api_hosts() {
        for host in ["api.x.com", "chat-ws.x.com", "Chat-WS.X.COM"] {
            let query = dns_query(0x5555, host, 1);
            let reply = build_x_dns_reply(&query).expect("x api host intercepted");
            assert_eq!(u16::from_be_bytes([reply[6], reply[7]]), 1, "ANCOUNT");
            let question_end = query.len();
            assert_eq!(
                &reply[question_end + 12..question_end + 16],
                &X_CLOUDFLARE_EDGE_IP.octets()
            );
        }
        let https = dns_query(0x6666, "api.x.com", 65);
        let nodata = build_x_dns_reply(&https).expect("x api type intercepted");
        assert_eq!(u16::from_be_bytes([nodata[6], nodata[7]]), 0);
        for host in ["x.com", "twimg.com", "example.com", "chat-ws.x.com.evil.test"] {
            let query = dns_query(0x7777, host, 1);
            assert!(build_x_dns_reply(&query).is_none(), "{host} must pass through");
        }
    }
}
