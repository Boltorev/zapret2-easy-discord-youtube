use crate::platform;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
#[cfg(target_os = "macos")]
use std::process::Command;
use std::time::{Duration, Instant};

#[cfg_attr(not(windows), allow(dead_code))]
const HEV_WINDOWS_DIR: &str = "windows-x64";
#[cfg(target_os = "macos")]
const HEV_MACOS_DIR: &str = if cfg!(target_arch = "aarch64") {
    "macos-arm64"
} else {
    "macos-x64"
};

pub struct TunnelHandle {
    child: Child,
    pub note: Option<String>,
    #[cfg(windows)]
    tun_if_index: Option<u32>,
    #[cfg(windows)]
    pub tun_name: String,
    #[cfg(target_os = "macos")]
    pub tun_name: String,
    #[cfg(target_os = "macos")]
    state_file: PathBuf,
    #[cfg(target_os = "macos")]
    routes_changed: bool,
    #[cfg(target_os = "macos")]
    dns_service: Option<String>,
    #[cfg(target_os = "macos")]
    dns_old: Vec<String>,
    #[cfg(target_os = "macos")]
    dns_changed: bool,
}

impl TunnelHandle {
    pub fn is_alive(&mut self) -> bool {
        match self.child.try_wait() {
            Ok(None) => true,
            _ => false,
        }
    }

    pub fn stop(&mut self) {
        #[cfg(windows)]
        {
            if let Some(if_index) = self.tun_if_index.take() {
                let script = format!(
                    r#"
$ErrorActionPreference = 'SilentlyContinue'
Set-DnsClientServerAddress -InterfaceIndex {if_index} -ResetServerAddresses | Out-Null
Remove-NetRoute -DestinationPrefix '0.0.0.0/1' -InterfaceIndex {if_index} -PolicyStore ActiveStore -Confirm:$false | Out-Null
Remove-NetRoute -DestinationPrefix '128.0.0.0/1' -InterfaceIndex {if_index} -PolicyStore ActiveStore -Confirm:$false | Out-Null
"#
                );
                let _ = platform::run_powershell(&script);
            }
        }
        #[cfg(target_os = "macos")]
        {
            if self.dns_changed {
                if let Some(service) = &self.dns_service {
                    if self.dns_old.is_empty() {
                        let _ = platform::command_output(
                            "/usr/sbin/networksetup",
                            &["-setdnsservers", service, "Empty"],
                        );
                    } else {
                        let mut args = vec!["-setdnsservers", service.as_str()];
                        for server in &self.dns_old {
                            args.push(server.as_str());
                        }
                        let _ = platform::command_output("/usr/sbin/networksetup", &args);
                    }
                }
                self.dns_changed = false;
            }
            if self.routes_changed {
                for route in ["0.0.0.0/1", "128.0.0.0/1"] {
                    let _ = platform::command_output(
                        "/sbin/route",
                        &["-n", "delete", "-inet", route],
                    );
                }
                self.routes_changed = false;
            }
            let _ = fs::remove_file(&self.state_file);
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn find_hev() -> Option<PathBuf> {
    let bin = if cfg!(windows) {
        "hev-socks5-tunnel.exe"
    } else {
        "hev-socks5-tunnel"
    };
    #[cfg(windows)]
    let runtime_subdir = HEV_WINDOWS_DIR;
    #[cfg(target_os = "macos")]
    let runtime_subdir = HEV_MACOS_DIR;
    #[cfg(not(any(windows, target_os = "macos")))]
    let runtime_subdir = "";

    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join(bin));
            candidates.push(dir.join("runtime").join(runtime_subdir).join(bin));
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    candidates.push(manifest.join("runtime").join(runtime_subdir).join(bin));
    if let Ok(cwd) = std::env::current_dir() {
        candidates.push(cwd.join("runtime").join(runtime_subdir).join(bin));
        candidates.push(cwd.join("desktop").join("runtime").join(runtime_subdir).join(bin));
    }
    candidates.into_iter().find(|path| path.is_file())
}

fn write_hev_config(
    data_dir: &Path,
    port: u16,
    mtu: u16,
    post_up_script: Option<&Path>,
) -> Result<PathBuf, String> {
    fs::create_dir_all(data_dir)
        .map_err(|e| format!("не удалось создать каталог {}: {e}", data_dir.display()))?;
    let path = data_dir.join("hev-config.yaml");
    let mut cfg = String::new();
    cfg.push_str("tunnel:\n");
    #[cfg(windows)]
    {
        cfg.push_str("  name: ZapretDPI\n");
        cfg.push_str("  guid: 7a1d3f5e-2c4b-4a6d-9e8f-0b1c2d3e4f50\n");
    }
    #[cfg(target_os = "macos")]
    {
        cfg.push_str("  name: utun\n");
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        cfg.push_str("  name: tun0\n");
    }
    cfg.push_str(&format!("  mtu: {mtu}\n"));
    cfg.push_str("  ipv4: 198.18.0.1\n");
    if let Some(script) = post_up_script {
        let escaped = script.display().to_string().replace('\'', "''");
        cfg.push_str(&format!("  post-up-script: '{}'\n", escaped));
    }
    cfg.push_str("socks5:\n");
    cfg.push_str("  address: 127.0.0.1\n");
    cfg.push_str(&format!("  port: {port}\n"));
    cfg.push_str("  udp: udp\n");
    cfg.push_str("misc:\n");
    cfg.push_str("  task-stack-size: 81920\n");
    cfg.push_str("  connect-timeout: 8000\n");
    cfg.push_str("  tcp-read-write-timeout: 90000\n");
    cfg.push_str("  udp-read-write-timeout: 30000\n");
    cfg.push_str("  max-session-count: 512\n");
    cfg.push_str("  wintun-ring-capacity: 524288\n");
    cfg.push_str("  log-file: hev.log\n");
    cfg.push_str("  log-level: info\n");
    fs::write(&path, cfg)
        .map_err(|e| format!("не удалось записать {}: {e}", path.display()))?;
    Ok(path)
}

fn log_tail(data_dir: &Path) -> String {
    fs::read_to_string(data_dir.join("hev.log"))
        .ok()
        .map(|text| {
            let lines: Vec<&str> = text.lines().collect();
            lines[lines.len().saturating_sub(6)..].join(" | ")
        })
        .unwrap_or_default()
}

pub fn start_tun(data_dir: &Path, port: u16, mtu: u16) -> Result<TunnelHandle, String> {
    #[cfg(windows)]
    {
        if !platform::is_elevated() {
            return Err(
                "Для VPN-режима (TUN) на Windows запустите приложение от имени администратора. \
                 Без прав администратора доступен режим «Только SOCKS5-прокси»."
                    .to_string(),
            );
        }
        let hev = find_hev().ok_or_else(|| {
            "Не найден hev-socks5-tunnel.exe. Запустите desktop/scripts/fetch-runtime.ps1 \
             или положите hev-socks5-tunnel.exe и wintun.dll рядом с приложением."
                .to_string()
        })?;
        let runtime_dir = hev
            .parent()
            .ok_or_else(|| "Некорректный путь к hev-socks5-tunnel.exe".to_string())?
            .to_path_buf();
        if !runtime_dir.join("wintun.dll").is_file() {
            return Err(format!(
                "Рядом с hev-socks5-tunnel.exe нет wintun.dll ({})",
                runtime_dir.display()
            ));
        }
        let _ = fs::remove_file(data_dir.join("hev.log"));
        write_hev_config(data_dir, port, mtu, None)?;
        let child = platform::hidden_command(hev.to_string_lossy().as_ref())
            .arg("hev-config.yaml")
            .current_dir(data_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("не удалось запустить hev-socks5-tunnel: {e}"))?;
        let mut handle = TunnelHandle {
            child,
            note: None,
            tun_if_index: None,
            tun_name: "ZapretDPI".to_string(),
        };
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut if_index = None;
        while Instant::now() < deadline {
            if !handle.is_alive() {
                return Err(format!(
                    "hev-socks5-tunnel завершился при запуске: {}",
                    log_tail(data_dir)
                ));
            }
            let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$n = Get-NetAdapter | Where-Object { $_.Name -eq 'ZapretDPI' -or $_.InterfaceDescription -eq 'Socks5' } | Select-Object -First 1
if ($n) {
  $ip = Get-NetIPAddress -InterfaceIndex $n.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1
  if ($ip) { Write-Output $n.ifIndex }
}
"#;
            if let Ok(out) = platform::run_powershell(script) {
                if let Some(value) = out.lines().find_map(|line| line.trim().parse::<u32>().ok()) {
                    if_index = Some(value);
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(300));
        }
        let Some(if_index) = if_index else {
            handle.stop();
            return Err("TUN-адаптер ZapretDPI не появился за 12 секунд".to_string());
        };
        handle.tun_if_index = Some(if_index);
        let script = format!(
            r#"
$ErrorActionPreference = 'Stop'
Set-NetIPInterface -InterfaceIndex {if_index} -InterfaceMetric 1 -AddressFamily IPv4 -ErrorAction SilentlyContinue | Out-Null
New-NetRoute -DestinationPrefix '0.0.0.0/1' -InterfaceIndex {if_index} -NextHop '0.0.0.0' -RouteMetric 1 -PolicyStore ActiveStore -ErrorAction Stop | Out-Null
New-NetRoute -DestinationPrefix '128.0.0.0/1' -InterfaceIndex {if_index} -NextHop '0.0.0.0' -RouteMetric 1 -PolicyStore ActiveStore -ErrorAction Stop | Out-Null
Set-DnsClientServerAddress -InterfaceIndex {if_index} -ServerAddresses '10.10.10.1' -ErrorAction Stop | Out-Null
"#
        );
        if let Err(e) = platform::run_powershell(&script) {
            handle.stop();
            return Err(format!("не удалось настроить маршрут/DNS TUN: {e}"));
        }
        return Ok(handle);
    }
    #[cfg(target_os = "macos")]
    {
        if !platform::is_elevated() {
            return Err(
                "Для VPN-режима (TUN) на macOS нужны права root: запустите приложение через sudo."
                    .to_string(),
            );
        }
        let hev = find_hev().ok_or_else(|| {
            "Не найден hev-socks5-tunnel. Запустите desktop/scripts/fetch-runtime.sh \
             или положите hev-socks5-tunnel рядом с приложением."
                .to_string()
        })?;
        let data_dir = data_dir.to_path_buf();
        fs::create_dir_all(&data_dir)
            .map_err(|e| format!("не удалось создать каталог {}: {e}", data_dir.display()))?;
        let _ = fs::remove_file(data_dir.join("hev.log"));
        let state_file = data_dir.join("hev-tun.state");
        let _ = fs::remove_file(&state_file);
        let script_path = data_dir.join("hev-post-up.sh");
        let state_quoted = sh_quote(&state_file.to_string_lossy());
        let script = format!(
            "#!/bin/sh\nprintf '%s %s\\n' \"$1\" \"$2\" > {state_quoted}\n"
        );
        fs::write(&script_path, script)
            .map_err(|e| format!("не удалось записать post-up script: {e}"))?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755));
            let _ = fs::set_permissions(&hev, fs::Permissions::from_mode(0o755));
        }
        let old = platform::default_interface();
        let _ = write_hev_config(&data_dir, port, mtu, Some(&script_path))?;
        let child = Command::new(&hev)
            .arg("hev-config.yaml")
            .current_dir(&data_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("не удалось запустить hev-socks5-tunnel: {e}"))?;
        let mut handle = TunnelHandle {
            child,
            note: None,
            tun_name: String::new(),
            state_file: state_file.clone(),
            routes_changed: false,
            dns_service: None,
            dns_old: Vec::new(),
            dns_changed: false,
        };
        let deadline = Instant::now() + Duration::from_secs(12);
        let mut tun_name = None;
        while Instant::now() < deadline {
            if !handle.is_alive() {
                return Err(format!(
                    "hev-socks5-tunnel завершился при запуске: {}",
                    log_tail(&data_dir)
                ));
            }
            if let Ok(text) = fs::read_to_string(&state_file) {
                if let Some(first) = text.split_whitespace().next() {
                    tun_name = Some(first.to_string());
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
        let Some(tun_name) = tun_name else {
            handle.stop();
            return Err("TUN-интерфейс utun не появился за 12 секунд".to_string());
        };
        handle.tun_name = tun_name.clone();
        // Два маршрута /1 перекрывают default только для обычных сокетов;
        // исходный default через физический интерфейс остаётся в таблице,
        // поэтому сокеты движка, привязанные к нему (IP_BOUND_IF), не петляют.
        if let Err(e) = platform::command_output(
            "/sbin/route",
            &["-n", "add", "-inet", "0.0.0.0/1", "-interface", &tun_name],
        ) {
            handle.stop();
            return Err(format!("не удалось добавить маршрут 0.0.0.0/1 через {tun_name}: {e}"));
        }
        handle.routes_changed = true;
        if let Err(e) = platform::command_output(
            "/sbin/route",
            &["-n", "add", "-inet", "128.0.0.0/1", "-interface", &tun_name],
        ) {
            handle.stop();
            return Err(format!("не удалось добавить маршрут 128.0.0.0/1 через {tun_name}: {e}"));
        }
        // Настраиваем DNS активного сетевого сервиса на внутренний DNS
        // движка, чтобы работали записи Supercell; при ошибке обычный DNS
        // продолжит работать через тот же туннель.
        if let Some(iface) = old.as_ref().map(|i| i.name.as_str()) {
            if let Some(service) = find_network_service(iface) {
                if let Ok(current) = platform::command_output(
                    "/usr/sbin/networksetup",
                    &["-getdnsservers", &service],
                ) {
                    let servers: Vec<String> = current
                        .lines()
                        .map(str::trim)
                        .filter(|line| {
                            !line.is_empty()
                                && !line.to_lowercase().contains("there aren't any dns servers")
                        })
                        .map(str::to_string)
                        .collect();
                    if platform::command_output(
                        "/usr/sbin/networksetup",
                        &["-setdnsservers", &service, "10.10.10.1"],
                    )
                    .is_ok()
                    {
                        handle.dns_old = servers;
                        handle.dns_service = Some(service);
                        handle.dns_changed = true;
                    } else {
                        handle.note = Some("Не удалось сменить DNS сетевого сервиса".into());
                    }
                }
            }
        }
        Ok(handle)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (data_dir, port, mtu);
        Err("VPN-режим поддерживается только на Windows и macOS".to_string())
    }
}

#[cfg(target_os = "macos")]
fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

#[cfg(target_os = "macos")]
fn find_network_service(iface: &str) -> Option<String> {
    let out = platform::command_output(
        "/usr/sbin/networksetup",
        &["-listnetworkserviceorder"],
    )
    .ok()?;
    let needle = format!("Device: {iface})");
    let lines: Vec<&str> = out.lines().collect();
    for (idx, line) in lines.iter().enumerate() {
        if line.contains(&needle) && idx > 0 {
            let header = lines[idx - 1].trim();
            let service = header
                .split_once(") ")
                .map(|(_, name)| name)
                .unwrap_or(header)
                .trim();
            if !service.is_empty() {
                return Some(service.to_string());
            }
        }
    }
    None
}
