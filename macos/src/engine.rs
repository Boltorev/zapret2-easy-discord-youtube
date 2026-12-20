use dpi_core::hotswap::HotSwapRouter;
use dpi_core::server::{self, HedgeSettings};
use dpi_core::strategy::Strategy;
use std::net::Ipv4Addr;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::Duration;
use tokio::net::TcpListener;

pub struct EngineHandle {
    shutdown: Option<tokio::sync::oneshot::Sender<()>>,
    join: Option<JoinHandle<()>>,
}

impl EngineHandle {
    pub fn stop(&mut self) {
        if let Some(tx) = self.shutdown.take() {
            let _ = tx.send(());
        }
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

impl Drop for EngineHandle {
    fn drop(&mut self) {
        self.stop();
    }
}

fn supercell_dns_records(cfg: &str) -> Vec<(String, Vec<Ipv4Addr>)> {
    let Ok(value) = toml::from_str::<toml::Value>(cfg) else {
        return Vec::new();
    };
    let Some(table) = value.get("supercell_dns").and_then(|v| v.as_table()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (host, entry) in table {
        let mut ips = Vec::new();
        match entry {
            toml::Value::String(text) => {
                for part in text.split(',') {
                    if let Ok(ip) = part.trim().parse::<Ipv4Addr>() {
                        ips.push(ip);
                    }
                }
            }
            toml::Value::Array(items) => {
                for item in items {
                    if let Some(text) = item.as_str() {
                        if let Ok(ip) = text.trim().parse::<Ipv4Addr>() {
                            ips.push(ip);
                        }
                    }
                }
            }
            _ => {}
        }
        let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
        if !host.is_empty() && !ips.is_empty() {
            out.push((host, ips));
        }
    }
    out
}

fn hedge_settings(cfg: &str) -> HedgeSettings {
    let Ok(value) = toml::from_str::<toml::Value>(cfg) else {
        return HedgeSettings::default();
    };
    let Some(hedge) = value.get("hedging") else {
        return HedgeSettings::default();
    };
    HedgeSettings {
        enabled: hedge
            .get("enabled")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
        max_parallel: hedge
            .get("max_parallel")
            .and_then(|v| v.as_integer())
            .unwrap_or(2)
            .clamp(2, 3) as usize,
    }
}

fn block_dot(cfg: &str) -> bool {
    toml::from_str::<toml::Value>(cfg)
        .ok()
        .and_then(|v| v.get("dns_block_dot").and_then(|x| x.as_bool()))
        .unwrap_or(false)
}

/// Запускает локальный SOCKS5-сервер RustRoute с указанной TOML-стратегией.
/// Поток движка использует tokio и блокируется до команды остановки.
pub fn start(config_toml: &str, port: u16) -> Result<EngineHandle, String> {
    let strategy: Strategy = toml::from_str(config_toml)
        .map_err(|e| format!("ошибка разбора конфигурации движка: {e}"))?;
    let supercell = supercell_dns_records(config_toml);
    let hedge = hedge_settings(config_toml);
    let block_dot = block_dot(config_toml);

    server::set_supercell_dns(supercell);
    server::set_block_dot(block_dot);
    server::set_mss_clamp(0);
    server::set_protect_fd_callback(Some(crate::platform::protect_socket_callback));

    let (ready_tx, ready_rx) = mpsc::channel::<Result<(), String>>();
    let (shutdown_tx, shutdown_rx) = tokio::sync::oneshot::channel::<()>();

    let join = std::thread::Builder::new()
        .name("dpi-engine".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .worker_threads(2)
                .enable_all()
                .build()
            {
                Ok(rt) => rt,
                Err(e) => {
                    let _ = ready_tx.send(Err(format!("не удалось создать runtime движка: {e}")));
                    return;
                }
            };
            runtime.block_on(async move {
                let listener = match TcpListener::bind(("127.0.0.1", port)).await {
                    Ok(listener) => listener,
                    Err(e) => {
                        let _ = ready_tx.send(Err(format!(
                            "не удалось занять локальный порт {port}: {e}"
                        )));
                        return;
                    }
                };
                let router = Arc::new(HotSwapRouter::new(strategy));
                let _ = ready_tx.send(Ok(()));
                tokio::select! {
                    _ = server::serve_with_router_hedged(listener, router, hedge) => {},
                    _ = shutdown_rx => {},
                }
            });
        })
        .map_err(|e| format!("не удалось запустить поток движка: {e}"))?;

    match ready_rx.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(EngineHandle {
            shutdown: Some(shutdown_tx),
            join: Some(join),
        }),
        Ok(Err(e)) => {
            let _ = join.join();
            Err(e)
        }
        Err(_) => Err("движок не ответил при запуске".to_string()),
    }
}
