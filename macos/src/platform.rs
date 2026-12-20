use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

static BIND_IF_INDEX: AtomicU32 = AtomicU32::new(0);

pub fn set_bind_interface(index: u32) {
    BIND_IF_INDEX.store(index, Ordering::Release);
}

/// Сокет, созданный движком, должен уходить в физический интерфейс, а не
/// обратно в TUN. На Windows это IP_UNICAST_IF, на macOS — IP_BOUND_IF.
/// В режиме обычного SOCKS5-прокси индекс равен 0, и вызов ничего не делает.
pub extern "C" fn protect_socket_callback(raw: usize) -> bool {
    let interface = BIND_IF_INDEX.load(Ordering::Acquire);
    if interface == 0 {
        return true;
    }
    #[cfg(windows)]
    {
        return win_bind_socket(raw, interface);
    }
    #[cfg(target_os = "macos")]
    {
        return mac_bind_socket(raw, interface);
    }
    #[allow(unreachable_code)]
    {
        let _ = (raw, interface);
        true
    }
}

#[cfg(windows)]
fn win_bind_socket(raw: usize, interface: u32) -> bool {
    #[link(name = "ws2_32")]
    extern "system" {
        fn setsockopt(
            s: usize,
            level: i32,
            optname: i32,
            optval: *const u8,
            optlen: i32,
        ) -> i32;
    }
    const IPPROTO_IP: i32 = 0;
    const IPPROTO_IPV6: i32 = 41;
    const IP_UNICAST_IF: i32 = 31;
    const IPV6_UNICAST_IF: i32 = 31;
    // Winsock ждёт номер интерфейса в сетевом порядке байт.
    let value = interface.to_be();
    let rc = unsafe {
        setsockopt(
            raw,
            IPPROTO_IP,
            IP_UNICAST_IF,
            &value as *const u32 as *const u8,
            4,
        )
    };
    if rc == 0 {
        return true;
    }
    let rc6 = unsafe {
        setsockopt(
            raw,
            IPPROTO_IPV6,
            IPV6_UNICAST_IF,
            &value as *const u32 as *const u8,
            4,
        )
    };
    rc6 == 0
}

#[cfg(target_os = "macos")]
fn mac_bind_socket(raw: usize, interface: u32) -> bool {
    const IP_BOUND_IF: libc::c_int = 25;
    const IPV6_BOUND_IF: libc::c_int = 125;
    let fd = raw as libc::c_int;
    let value = interface as libc::c_int;
    let rc4 = unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_IP,
            IP_BOUND_IF,
            &value as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    if rc4 == 0 {
        return true;
    }
    let rc6 = unsafe {
        libc::setsockopt(
            fd,
            libc::IPPROTO_IPV6,
            IPV6_BOUND_IF,
            &value as *const libc::c_int as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        )
    };
    rc6 == 0
}

/// Скрытый запуск консольных утилит на Windows (без мелькающего окна).
pub fn hidden_command(program: &str) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn command_output(program: &str, args: &[&str]) -> Result<String, String> {
    let output = hidden_command(program)
        .args(args)
        .output()
        .map_err(|e| format!("не удалось запустить {program}: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).replace('\r', "");
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr).replace('\r', "");
        return Err(format!(
            "{program} завершился с ошибкой: {} {}",
            stdout.trim(),
            stderr.trim()
        ));
    }
    Ok(stdout)
}

#[cfg(windows)]
fn base64_encode(data: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((data.len() + 2) / 3 * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

#[cfg(windows)]
pub fn run_powershell(script: &str) -> Result<String, String> {
    let prefixed = format!("[Console]::OutputEncoding = [System.Text.Encoding]::UTF8\n{script}");
    let utf16: Vec<u8> = prefixed
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = base64_encode(&utf16);
    command_output(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ],
    )
}

#[derive(Clone, Debug)]
pub struct DefaultInterface {
    pub if_index: u32,
    pub name: String,
    #[allow(dead_code)]
    pub gateway: String,
    #[allow(dead_code)]
    pub ip: Option<String>,
}

#[cfg(windows)]
pub fn is_elevated() -> bool {
    let script = "([Security.Principal.WindowsPrincipal][Security.Principal.WindowsIdentity]::GetCurrent()).IsInRole([Security.Principal.WindowsBuiltInRole]::Administrator)";
    let utf16: Vec<u8> = script
        .encode_utf16()
        .flat_map(|unit| unit.to_le_bytes())
        .collect();
    let encoded = base64_encode(&utf16);
    let out = command_output(
        "powershell.exe",
        &[
            "-NoProfile",
            "-NonInteractive",
            "-ExecutionPolicy",
            "Bypass",
            "-EncodedCommand",
            &encoded,
        ],
    );
    out.map(|s| s.trim().eq_ignore_ascii_case("true"))
        .unwrap_or(false)
}

#[cfg(not(windows))]
pub fn is_elevated() -> bool {
    #[cfg(unix)]
    {
        unsafe { libc::geteuid() == 0 }
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[cfg(windows)]
pub fn default_interface() -> Option<DefaultInterface> {
    let script = r#"
$ErrorActionPreference = 'SilentlyContinue'
$routes = Get-NetRoute -AddressFamily IPv4 -DestinationPrefix '0.0.0.0/0' | Where-Object { $_.InterfaceAlias -notlike '*ZapretDPI*' }
$best = $routes | Sort-Object {
  $iface = Get-NetIPInterface -InterfaceIndex $_.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue
  [int]$_.RouteMetric + [int]$iface.InterfaceMetric
} | Select-Object -First 1
if (-not $best) { exit 0 }
$addr = Get-NetIPAddress -InterfaceIndex $best.ifIndex -AddressFamily IPv4 -ErrorAction SilentlyContinue | Select-Object -First 1
Write-Output ("{0}|{1}|{2}|{3}" -f $best.ifIndex, $best.InterfaceAlias, $best.NextHop, $addr.IPAddress)
"#;
    let out = run_powershell(script).ok()?;
    let line = out.lines().map(str::trim).find(|l| !l.is_empty())?;
    let mut parts = line.split('|');
    let if_index = parts.next()?.trim().parse::<u32>().ok()?;
    let name = parts.next()?.trim().to_string();
    let gateway = parts.next()?.trim().to_string();
    let ip = parts
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    Some(DefaultInterface { if_index, name, gateway, ip })
}

#[cfg(target_os = "macos")]
pub fn default_interface() -> Option<DefaultInterface> {
    let out = command_output("/sbin/route", &["-n", "get", "default"]).ok()?;
    let mut gateway = String::new();
    let mut name = String::new();
    for line in out.lines() {
        let line = line.trim();
        if let Some(value) = line.strip_prefix("gateway:") {
            gateway = value.trim().to_string();
        } else if let Some(value) = line.strip_prefix("interface:") {
            name = value.trim().to_string();
        }
    }
    if name.is_empty() {
        return None;
    }
    let c_name = std::ffi::CString::new(name.clone()).ok()?;
    let if_index = unsafe { libc::if_nametoindex(c_name.as_ptr()) };
    if if_index == 0 {
        return None;
    }
    Some(DefaultInterface { if_index, name, gateway, ip: None })
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn default_interface() -> Option<DefaultInterface> {
    None
}

pub fn detect_conflict() -> Option<String> {
    #[cfg(windows)]
    {
        if let Ok(out) = command_output("sc.exe", &["query", "zapret2easy"]) {
            if out.to_lowercase().contains("running") {
                return Some("zapret2easy".to_string());
            }
        }
        if let Ok(out) = command_output("tasklist.exe", &["/FI", "IMAGENAME eq winws2.exe", "/NH"]) {
            if out.to_lowercase().contains("winws2.exe") {
                return Some("winws2 (zapret2easy)".to_string());
            }
        }
    }
    None
}

#[cfg_attr(not(windows), allow(dead_code))]
pub fn relaunch_elevated(args: &[&str]) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> *mut c_void;
        }
        fn wide(value: &std::ffi::OsStr) -> Vec<u16> {
            value.encode_wide().chain(std::iter::once(0)).collect()
        }
        let exe = std::env::current_exe().map_err(|e| format!("не удалось найти exe: {e}"))?;
        let params = args
            .iter()
            .map(|a| {
                if a.contains(' ') {
                    format!("\"{a}\"")
                } else {
                    (*a).to_string()
                }
            })
            .collect::<Vec<_>>()
            .join(" ");
        let verb = wide(std::ffi::OsStr::new("runas"));
        let file = wide(exe.as_os_str());
        let params_w = wide(std::ffi::OsStr::new(&params));
        let dir = exe
            .parent()
            .map(|p| wide(p.as_os_str()))
            .unwrap_or_else(|| wide(std::ffi::OsStr::new("")));
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                params_w.as_ptr(),
                dir.as_ptr(),
                1,
            )
        };
        let code = result as isize;
        if code > 32 {
            Ok(())
        } else {
            Err(format!(
                "запуск от администратора отменён или не удался (код {code})"
            ))
        }
    }
    #[cfg(target_os = "macos")]
    {
        let _ = args;
        Err("На macOS запустите приложение через sudo, чтобы включить TUN-режим".to_string())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = args;
        Err("Повышение прав не поддерживается на этой платформе".to_string())
    }
}

pub fn apply_autostart(enabled: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        if !enabled {
            let _ = command_output(
                "reg.exe",
                &[
                    "delete",
                    "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                    "/v",
                    "ZapretDesyncDPI",
                    "/f",
                ],
            );
            return Ok(());
        }
        let exe = std::env::current_exe().map_err(|e| format!("не удалось найти exe: {e}"))?;
        let value = format!("\"{}\" --autostart", exe.display());
        command_output(
            "reg.exe",
            &[
                "add",
                "HKCU\\Software\\Microsoft\\Windows\\CurrentVersion\\Run",
                "/v",
                "ZapretDesyncDPI",
                "/t",
                "REG_SZ",
                "/d",
                &value,
                "/f",
            ],
        )
        .map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        use std::fs;
        let home = std::env::var_os("HOME")
            .map(std::path::PathBuf::from)
            .ok_or_else(|| "не найден HOME".to_string())?;
        let agents = home.join("Library").join("LaunchAgents");
        let plist = agents.join("com.zapretdesync.desktop.plist");
        if !enabled {
            let _ = command_output("launchctl", &["unload", "-w", &plist.to_string_lossy()]);
            let _ = fs::remove_file(&plist);
            return Ok(());
        }
        fs::create_dir_all(&agents)
            .map_err(|e| format!("не удалось создать {}: {e}", agents.display()))?;
        let exe = std::env::current_exe().map_err(|e| format!("не удалось найти exe: {e}"))?;
        let content = format!(
            "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n<plist version=\"1.0\"><dict><key>Label</key><string>com.zapretdesync.desktop</string><key>ProgramArguments</key><array><string>{}</string><string>--autostart</string></array><key>RunAtLoad</key><true/></dict></plist>\n",
            exe.display()
        );
        fs::write(&plist, content)
            .map_err(|e| format!("не удалось записать LaunchAgent: {e}"))?;
        let _ = command_output("launchctl", &["load", "-w", &plist.to_string_lossy()]);
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = enabled;
        Ok(())
    }
}

pub fn open_url(url: &str) -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::ffi::c_void;
        use std::os::windows::ffi::OsStrExt;
        #[link(name = "shell32")]
        extern "system" {
            fn ShellExecuteW(
                hwnd: *mut c_void,
                lp_operation: *const u16,
                lp_file: *const u16,
                lp_parameters: *const u16,
                lp_directory: *const u16,
                n_show_cmd: i32,
            ) -> *mut c_void;
        }
        let wide = |s: &str| -> Vec<u16> {
            std::ffi::OsStr::new(s)
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        };
        let op = wide("open");
        let file = wide(url);
        let result = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        if (result as isize) > 32 {
            Ok(())
        } else {
            Err("не удалось открыть ссылку".to_string())
        }
    }
    #[cfg(target_os = "macos")]
    {
        command_output("/usr/bin/open", &[url]).map(|_| ())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = url;
        Err("открытие ссылок не поддерживается".to_string())
    }
}

pub fn platform_name() -> &'static str {
    #[cfg(target_os = "windows")]
    {
        "Windows"
    }
    #[cfg(target_os = "macos")]
    {
        "macOS"
    }
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    {
        "Desktop"
    }
}
