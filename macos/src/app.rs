use crate::config::{self, Settings};
use crate::engine::{self, EngineHandle};
use crate::platform;
use crate::supercell;
use crate::theme;
use crate::tgws;
use crate::tunnel::{self, TunnelHandle};
use crate::widgets;
use chrono::Local;
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

pub const APP_VERSION: &str = "1.6.0";

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum LogLevel {
    Debug,
    Info,
    Warn,
    Error,
}

impl LogLevel {
    pub fn short(self) -> &'static str {
        match self {
            LogLevel::Debug => "DBG",
            LogLevel::Info => "INF",
            LogLevel::Warn => "WRN",
            LogLevel::Error => "ERR",
        }
    }

    pub fn filter_label(self) -> &'static str {
        match self {
            LogLevel::Debug => "DEBUG",
            LogLevel::Info => "INFO",
            LogLevel::Warn => "WARN",
            LogLevel::Error => "ERROR",
        }
    }
}

#[derive(Clone, Debug)]
pub struct LogEntry {
    pub time: String,
    pub level: LogLevel,
    pub tag: String,
    pub message: String,
}

impl LogEntry {
    pub fn new(level: LogLevel, tag: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            time: Local::now().format("%H:%M:%S").to_string(),
            level,
            tag: tag.into(),
            message: message.into(),
        }
    }

    pub fn to_display_line(&self) -> String {
        format!(
            "{} {} {}: {}",
            self.time,
            self.level.short(),
            self.tag,
            self.message
        )
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Stopped,
    Starting,
    Running,
    Stopping,
    Error,
}

#[derive(Clone, Debug)]
pub struct Status {
    pub phase: Phase,
    pub message: String,
    pub preset: String,
    pub port: u16,
    pub mode_tun: bool,
    pub tun_name: String,
    pub engine_label: String,
    pub started_at: Option<Instant>,
    pub logs: Vec<LogEntry>,
    pub log_serial: u64,
}

impl Status {
    fn new() -> Self {
        Self {
            phase: Phase::Stopped,
            message: String::new(),
            preset: config::DEFAULT_PRESET.to_string(),
            port: 1080,
            mode_tun: true,
            tun_name: String::new(),
            engine_label: String::new(),
            started_at: None,
            logs: Vec::new(),
            log_serial: 0,
        }
    }
}

pub fn push_log(
    status: &Arc<Mutex<Status>>,
    level: LogLevel,
    tag: impl Into<String>,
    message: impl Into<String>,
) {
    if let Ok(mut st) = status.lock() {
        st.logs
            .push(LogEntry::new(level, tag, message));
        if st.logs.len() > 500 {
            let drop = st.logs.len() - 500;
            st.logs.drain(0..drop);
        }
        st.log_serial = st.log_serial.wrapping_add(1);
    }
}

enum Cmd {
    Start {
        settings: Settings,
        config_toml: String,
    },
    Stop,
    Log {
        level: LogLevel,
        tag: String,
        message: String,
    },
    Shutdown,
}

pub struct Worker {
    tx: Sender<Cmd>,
    pub status: Arc<Mutex<Status>>,
    join: Option<JoinHandle<()>>,
    data_dir: PathBuf,
}

impl Worker {
    fn new(data_dir: PathBuf) -> Self {
        let status = Arc::new(Mutex::new(Status::new()));
        let (tx, rx) = mpsc::channel::<Cmd>();
        let worker_status = status.clone();
        let worker_dir = data_dir.clone();
        let join = std::thread::Builder::new()
            .name("dpi-worker".to_string())
            .spawn(move || worker_loop(rx, worker_status, worker_dir))
            .ok();
        Self {
            tx,
            status,
            join,
            data_dir,
        }
    }

    pub fn status(&self) -> Status {
        self.status
            .lock()
            .map(|st| st.clone())
            .unwrap_or_else(|e| e.into_inner().clone())
    }

    fn start(&self, settings: Settings, config_toml: String) {
        let _ = self.data_dir;
        let _ = self.tx.send(Cmd::Start {
            settings,
            config_toml,
        });
    }

    fn stop(&self) {
        let _ = self.tx.send(Cmd::Stop);
    }

    fn log(&self, level: LogLevel, tag: impl Into<String>, message: impl Into<String>) {
        let _ = self.tx.send(Cmd::Log {
            level,
            tag: tag.into(),
            message: message.into(),
        });
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Shutdown);
        if let Some(join) = self.join.take() {
            let _ = join.join();
        }
    }
}

pub fn stop_all(engine: &mut Option<EngineHandle>, tun: &mut Option<TunnelHandle>) {
    if let Some(mut handle) = tun.take() {
        handle.stop();
    }
    if let Some(mut handle) = engine.take() {
        handle.stop();
    }
    platform::set_bind_interface(0);
}

fn worker_loop(rx: Receiver<Cmd>, status: Arc<Mutex<Status>>, data_dir: PathBuf) {
    let mut engine: Option<EngineHandle> = None;
    let mut tun: Option<TunnelHandle> = None;
    loop {
        match rx.recv_timeout(Duration::from_millis(400)) {
            Ok(Cmd::Start {
                settings,
                config_toml,
            }) => {
                let preset = config::resolve_preset_name(&settings.preset);
                if let Ok(mut st) = status.lock() {
                    st.phase = Phase::Starting;
                    st.message = "Запуск…".to_string();
                    st.preset = preset.clone();
                    st.port = settings.port;
                    st.mode_tun = settings.tun_enabled;
                    st.tun_name.clear();
                    st.engine_label.clear();
                    st.started_at = None;
                }
                stop_all(&mut engine, &mut tun);

                push_log(
                    &status,
                    LogLevel::Info,
                    "VpnService",
                    format!(
                        "Запуск RustRoute (порт {}, пресет {}, режим {})",
                        settings.port,
                        preset,
                        if settings.tun_enabled {
                            "VPN (TUN)"
                        } else {
                            "SOCKS5-прокси"
                        }
                    ),
                );

                if settings.tun_enabled {
                    match platform::default_interface() {
                        Some(iface) => {
                            platform::set_bind_interface(iface.if_index);
                            push_log(
                                &status,
                                LogLevel::Info,
                                "VpnService",
                                format!(
                                    "Физический интерфейс: {} (ifIndex {})",
                                    iface.name, iface.if_index
                                ),
                            );
                        }
                        None => {
                            let message =
                                "Не найден физический интерфейс по умолчанию".to_string();
                            push_log(&status, LogLevel::Error, "VpnService", &message);
                            if let Ok(mut st) = status.lock() {
                                st.phase = Phase::Error;
                                st.message = message;
                            }
                            continue;
                        }
                    }
                } else {
                    platform::set_bind_interface(0);
                }

                match engine::start(&config_toml, settings.port) {
                    Ok(handle) => {
                        engine = Some(handle);
                        push_log(
                            &status,
                            LogLevel::Info,
                            "RustRoute",
                            format!("SOCKS5 слушает 127.0.0.1:{}", settings.port),
                        );
                    }
                    Err(e) => {
                        platform::set_bind_interface(0);
                        push_log(&status, LogLevel::Error, "RustRoute", &e);
                        if let Ok(mut st) = status.lock() {
                            st.phase = Phase::Error;
                            st.message = e;
                        }
                        continue;
                    }
                }

                if settings.tun_enabled {
                    push_log(&status, LogLevel::Info, "Tun", "Запуск hev-socks5-tunnel…");
                    match tunnel::start_tun(&data_dir, settings.port, settings.mtu) {
                        Ok(handle) => {
                            if let Ok(mut st) = status.lock() {
                                st.tun_name = handle.tun_name.clone();
                            }
                            if let Some(note) = &handle.note {
                                push_log(&status, LogLevel::Warn, "Tun", note);
                            }
                            push_log(
                                &status,
                                LogLevel::Info,
                                "Tun",
                                format!("TUN-интерфейс {} поднят", handle.tun_name),
                            );
                            tun = Some(handle);
                        }
                        Err(e) => {
                            push_log(&status, LogLevel::Error, "Tun", &e);
                            if let Some(mut handle) = engine.take() {
                                handle.stop();
                            }
                            platform::set_bind_interface(0);
                            if let Ok(mut st) = status.lock() {
                                st.phase = Phase::Error;
                                st.message = e;
                            }
                            continue;
                        }
                    }
                }

                push_log(&status, LogLevel::Info, "VpnService", "VPN запущен");
                if let Ok(mut st) = status.lock() {
                    st.phase = Phase::Running;
                    st.message.clear();
                    st.engine_label = "RustRoute".to_string();
                    st.started_at = Some(Instant::now());
                }
            }
            Ok(Cmd::Stop) => {
                if let Ok(mut st) = status.lock() {
                    st.phase = Phase::Stopping;
                    st.message = "Остановка…".to_string();
                }
                stop_all(&mut engine, &mut tun);
                push_log(&status, LogLevel::Info, "VpnService", "VPN остановлен");
                if let Ok(mut st) = status.lock() {
                    st.phase = Phase::Stopped;
                    st.message.clear();
                    st.tun_name.clear();
                    st.engine_label.clear();
                    st.started_at = None;
                }
            }
            Ok(Cmd::Log {
                level,
                tag,
                message,
            }) => push_log(&status, level, tag, message),
            Ok(Cmd::Shutdown) => {
                stop_all(&mut engine, &mut tun);
                break;
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                if let Some(handle) = tun.as_mut() {
                    if !handle.is_alive() {
                        push_log(
                            &status,
                            LogLevel::Error,
                            "Tun",
                            "hev-socks5-tunnel неожиданно завершился",
                        );
                        stop_all(&mut engine, &mut tun);
                        if let Ok(mut st) = status.lock() {
                            st.phase = Phase::Error;
                            st.message = "TUN-процесс hev завершился".to_string();
                            st.tun_name.clear();
                            st.engine_label.clear();
                            st.started_at = None;
                        }
                    }
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                stop_all(&mut engine, &mut tun);
                break;
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Screen {
    Home,
    Telegram,
    Settings,
    Logs,
    Domains,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TelegramPhase {
    Stopped,
    Starting,
    Running,
    Error,
}

#[derive(Clone, Debug)]
pub struct TelegramUiState {
    pub phase: TelegramPhase,
    pub port: u16,
    pub secret: String,
    pub error: Option<String>,
    pub last_event: Option<String>,
    pub channel: Option<String>,
    pub secure: Option<bool>,
    pub probing: bool,
}

impl TelegramUiState {
    fn new(secret: String, port: u16) -> Self {
        Self {
            phase: TelegramPhase::Stopped,
            port,
            secret,
            error: None,
            last_event: None,
            channel: None,
            secure: None,
            probing: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Modal {
    None,
    PresetPicker,
    Faq,
    ClearLogConfirm,
    AdminNeeded,
    BackupImportConfirm(PathBuf),
}

pub struct Notice {
    pub text: String,
    pub until: Instant,
}

pub struct App {
    pub settings: Settings,
    pub data_dir: PathBuf,
    pub worker: Worker,
    pub screen: Screen,
    pub is_admin: bool,
    pub conflict: Option<String>,
    pub notice: Option<Notice>,
    pub modal: Modal,
    pub log_search: String,
    pub log_filter: Option<LogLevel>,
    pub log_level_menu_open: bool,
    pub lang_draft: String,
    pub domains_whitelist: String,
    pub domains_blacklist: String,
    pub telegram: TelegramUiState,
    pub pending_start: bool,
    pub first_frame: bool,
    pub exit_after_elevate: bool,
    pub positioned: bool,
    pub telegram_child: Option<std::process::Child>,
    pub telegram_start_rx: Option<Receiver<Result<tgws::StartedTelegram, String>>>,
    pub launch_tg_autostart: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        theme::install(&cc.egui_ctx);
        let args: Vec<String> = std::env::args().skip(1).collect();
        let data_dir = config::data_dir();
        let mut settings = config::load_settings(&data_dir);
        if settings.tg_secret.is_empty() {
            settings.tg_secret = generate_secret();
            let _ = config::save_settings(&data_dir, &settings);
        }
        let worker = Worker::new(data_dir.clone());
        let conflict = platform::detect_conflict();
        let pending_start = args
            .iter()
            .any(|a| a == "--start" || a == "--elevated-start")
            || (args.iter().any(|a| a == "--autostart") && settings.autostart_vpn);
        let app = Self {
            settings: settings.clone(),
            data_dir,
            worker,
            screen: Screen::Home,
            is_admin: platform::is_elevated(),
            conflict,
            notice: None,
            modal: Modal::None,
            log_search: String::new(),
            log_filter: None,
            log_level_menu_open: false,
            lang_draft: settings.language.clone(),
            domains_whitelist: String::new(),
            domains_blacklist: String::new(),
            telegram: TelegramUiState::new(settings.tg_secret.clone(), settings.tg_port),
            pending_start,
            first_frame: true,
            exit_after_elevate: false,
            positioned: false,
            telegram_child: None,
            telegram_start_rx: None,
            launch_tg_autostart: args.iter().any(|a| a == "--autostart") && settings.autostart_proxy,
        };
        app.worker.log(
            LogLevel::Info,
            "MainActivity",
            format!("Запуск приложения v{APP_VERSION} ({})", platform::platform_name()),
        );
        if pending_start {
            app.worker.log(
                LogLevel::Info,
                "MainActivity",
                "Автозапуск: старт обхода",
            );
        }
        app
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.notice = Some(Notice {
            text: text.into(),
            until: Instant::now() + Duration::from_millis(2800),
        });
    }

    pub fn log(&self, level: LogLevel, tag: &str, message: impl Into<String>) {
        self.worker.log(level, tag, message);
    }

    pub fn save_settings_silent(&mut self) -> bool {
        match config::save_settings(&self.data_dir, &self.settings) {
            Ok(()) => true,
            Err(e) => {
                self.toast(e);
                false
            }
        }
    }

    pub fn toggle_power(&mut self) {
        let status = self.worker.status();
        match status.phase {
            Phase::Running | Phase::Starting => {
                self.log(LogLevel::Info, "MainActivity", "Пользователь нажал «Выключить»");
                self.worker.stop();
            }
            Phase::Stopping => {}
            Phase::Stopped | Phase::Error => self.start_flow(),
        }
    }

    pub fn start_flow(&mut self) {
        if self.settings.tun_enabled && !self.is_admin {
            self.modal = Modal::AdminNeeded;
            return;
        }
        self.start_with_current_settings();
    }

    pub fn start_with_current_settings(&mut self) {
        self.log(LogLevel::Info, "MainActivity", "Передаём команду START");
        self.refresh_supercell();
        if self.settings.port < 1024 {
            self.toast("Порт должен быть в диапазоне 1024–65535");
            return;
        }
        if !self.save_settings_silent() {
            return;
        }
        let records = supercell::records(&self.settings);
        let config_toml = config::build_native_config(&self.settings, &records);
        self.worker.start(self.settings.clone(), config_toml);
    }

    pub fn refresh_supercell(&mut self) {
        let mut logs = Vec::new();
        supercell::refresh_if_needed(&mut self.settings, &mut logs);
        for line in logs {
            self.worker.log(LogLevel::Info, "SupercellDNS", line);
        }
    }

    pub fn restart_if_running(&mut self) {
        let status = self.worker.status();
        if matches!(status.phase, Phase::Running | Phase::Starting) {
            self.log(LogLevel::Info, "VpnService", "Перезапуск VPN для применения настроек");
            if self.settings.tun_enabled && !self.is_admin {
                self.modal = Modal::AdminNeeded;
                return;
            }
            self.start_with_current_settings();
        }
    }

    pub fn open_domains(&mut self) {
        self.domains_whitelist = self.settings.whitelist.clone();
        self.domains_blacklist = self.settings.blacklist.clone();
        self.screen = Screen::Domains;
        self.log(LogLevel::Info, "Domains", "Открыт редактор списков доменов");
    }

    pub fn save_domains(&mut self) {
        let white = config::normalize_domains(&self.domains_whitelist);
        let black = config::normalize_domains(&self.domains_blacklist);
        self.settings.whitelist = if white.is_empty() {
            String::new()
        } else {
            white.join("\n") + "\n"
        };
        self.settings.blacklist = if black.is_empty() {
            String::new()
        } else {
            black.join("\n") + "\n"
        };
        self.domains_whitelist = self.settings.whitelist.clone();
        self.domains_blacklist = self.settings.blacklist.clone();
        self.save_settings_silent();
        self.log(
            LogLevel::Info,
            "Domains",
            format!("Сохранены списки: белый={} чёрный={}", white.len(), black.len()),
        );
        self.toast(format!(
            "Сохранено: белый {}, чёрный {}",
            white.len(),
            black.len()
        ));
        let status = self.worker.status();
        let active = matches!(
            status.phase,
            Phase::Running | Phase::Starting | Phase::Stopping
        );
        self.screen = Screen::Settings;
        if active {
            self.toast("Перезапускаем VPN…");
            self.restart_if_running();
        }
    }

    pub fn choose_preset(&mut self, name: &str) {
        if name.is_empty() {
            self.settings.preset = config::DEFAULT_PRESET.to_string();
            self.settings.preset_manual = false;
            self.save_settings_silent();
            self.log(
                LogLevel::Info,
                "Autopilot",
                "Возвращено к автоматике: PER_HOST_YT",
            );
            self.toast("Возвращено к автоматике.");
        } else {
            self.settings.preset = config::resolve_preset_name(name);
            self.settings.preset_manual = true;
            self.save_settings_silent();
            self.log(
                LogLevel::Info,
                "Autopilot",
                format!("Выбран пресет: {}, автоподбор отключён", name),
            );
            self.toast(format!("Пресет: {name}"));
        }
        self.modal = Modal::None;
        self.restart_if_running();
    }

    pub fn reset_preset(&mut self) {
        self.settings.preset = config::DEFAULT_PRESET.to_string();
        self.settings.preset_manual = false;
        self.save_settings_silent();
        self.log(
            LogLevel::Info,
            "Autopilot",
            "Возвращено к автоматике: PER_HOST_YT",
        );
        self.toast("Возвращено к автоматике.");
        self.restart_if_running();
    }

    pub fn preset_display(&self) -> String {
        let base = config::resolve_preset_name(&self.settings.preset);
        if self.settings.preset_manual {
            format!("{base} (ручной)")
        } else {
            base
        }
    }

    pub fn export_logs(&mut self) {
        let entries = self.worker.status().logs;
        let text = entries
            .iter()
            .map(LogEntry::to_display_line)
            .collect::<Vec<_>>()
            .join("\n");
        let default_name = format!(
            "zapret-log-{}-{}.txt",
            APP_VERSION,
            Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("Text", &["txt", "log"])
            .save_file();
        if let Some(path) = path {
            match std::fs::write(&path, text) {
                Ok(()) => {
                    self.log(
                        LogLevel::Info,
                        "LogExporter",
                        format!("Логи сохранены: {}", path.display()),
                    );
                    self.toast("Логи сохранены");
                }
                Err(e) => {
                    self.log(LogLevel::Error, "LogExporter", format!("Ошибка сохранения: {e}"));
                    self.toast("Не удалось сохранить логи");
                }
            }
        }
    }

    pub fn export_backup(&mut self) {
        let default_name = format!(
            "zapret-settings-{}.json",
            Local::now().format("%Y%m%d-%H%M%S")
        );
        let path = rfd::FileDialog::new()
            .set_file_name(default_name)
            .add_filter("JSON", &["json"])
            .save_file();
        if let Some(path) = path {
            match serde_json::to_string_pretty(&self.settings)
                .map_err(|e| e.to_string())
                .and_then(|text| std::fs::write(&path, text).map_err(|e| e.to_string()))
            {
                Ok(()) => {
                    self.log(
                        LogLevel::Info,
                        "Settings",
                        format!("Настройки сохранены: {}", path.display()),
                    );
                    self.toast("Настройки сохранены");
                }
                Err(e) => {
                    self.log(LogLevel::Error, "Settings", format!("Ошибка экспорта: {e}"));
                    self.toast("Не удалось сохранить настройки");
                }
            }
        }
    }

    pub fn pick_backup_import(&mut self) {
        if let Some(path) = rfd::FileDialog::new()
            .add_filter("JSON", &["json", "txt"])
            .pick_file()
        {
            self.modal = Modal::BackupImportConfirm(path);
        }
    }

    pub fn import_backup(&mut self, path: PathBuf) {
        let parsed = std::fs::read_to_string(&path)
            .map_err(|e| e.to_string())
            .and_then(|text| serde_json::from_str::<Settings>(&text).map_err(|e| e.to_string()));
        match parsed {
            Ok(new_settings) => {
                self.settings = new_settings;
                self.settings.preset = config::resolve_preset_name(&self.settings.preset);
                self.lang_draft = self.settings.language.clone();
                self.telegram.port = self.settings.tg_port;
                self.telegram.secret = self.settings.tg_secret.clone();
                self.save_settings_silent();
                self.log(LogLevel::Info, "Settings", "Настройки восстановлены из копии");
                self.toast("Настройки загружены");
                self.modal = Modal::None;
                self.restart_if_running();
            }
            Err(e) => {
                self.log(LogLevel::Error, "Settings", format!("Импорт не удался: {e}"));
                self.toast("Файл не подошёл или повреждён");
                self.modal = Modal::None;
            }
        }
    }

    pub fn apply_admin_choice_proxy(&mut self) {
        self.modal = Modal::None;
        self.settings.tun_enabled = false;
        self.save_settings_silent();
        self.toast("Запуск в режиме SOCKS5-прокси");
        self.start_with_current_settings();
    }

    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn try_relaunch_elevated(&mut self) {
        self.modal = Modal::None;
        match platform::relaunch_elevated(&["--elevated-start"]) {
            Ok(()) => {
                self.exit_after_elevate = true;
            }
            Err(e) => {
                self.log(LogLevel::Error, "VpnService", &e);
                self.toast(e);
            }
        }
    }
}

impl App {
    pub fn clear_logs_immediate(&mut self) {
        if let Ok(mut st) = self.worker.status.lock() {
            st.logs.clear();
        }
        self.worker.log(LogLevel::Info, "LogActivity", "Журнал очищен");
    }

    pub fn apply_autostart_settings(&mut self) {
        self.save_settings_silent();
        let enabled = self.settings.autostart_vpn || self.settings.autostart_proxy;
        if let Err(e) = platform::apply_autostart(enabled) {
            self.log(LogLevel::Warn, "Autostart", format!("Автозапуск: {e}"));
            self.toast(format!("Не удалось настроить автозапуск: {e}"));
        }
    }

    pub fn telegram_channel_label(&self) -> String {
        if !self.settings.tg_cf_enabled {
            "напрямую через WS".to_string()
        } else if self.settings.tg_secure_443 {
            "Cloudflare TLS 443".to_string()
        } else {
            "Cloudflare HTTP 80".to_string()
        }
    }

    pub fn telegram_link(&self) -> Option<String> {
        if self.telegram.phase != TelegramPhase::Running {
            return None;
        }
        Some(format!(
            "tg://proxy?server=127.0.0.1&port={}&secret=dd{}",
            self.telegram.port, self.telegram.secret
        ))
    }

    pub fn telegram_apply_link(&mut self) -> bool {
        let Some(link) = self.telegram_link() else {
            self.toast("Сначала запустите WS-прокси");
            return false;
        };
        match platform::open_url(&link) {
            Ok(()) => {
                self.log(LogLevel::Info, "Telegram", "Ссылка на прокси открыта в Telegram");
                true
            }
            Err(e) => {
                self.log(LogLevel::Warn, "Telegram", format!("Не удалось открыть Telegram: {e}"));
                false
            }
        }
    }

    pub fn telegram_stop_internal(&mut self, log_reason: Option<&str>) {
        if let Some(mut child) = self.telegram_child.take() {
            tgws::kill_process_tree(&mut child);
        }
        self.telegram.phase = TelegramPhase::Stopped;
        self.telegram.error = None;
        self.telegram.probing = false;
        self.telegram.last_event = log_reason.map(str::to_string);
    }

    pub fn telegram_toggle(&mut self) {
        match self.telegram.phase {
            TelegramPhase::Running | TelegramPhase::Starting => {
                if self.telegram.phase == TelegramPhase::Starting {
                    return;
                }
                self.telegram_stop_internal(Some("Прокси остановлен"));
                self.log(LogLevel::Info, "Telegram", "Telegram WS-прокси остановлен");
            }
            TelegramPhase::Stopped | TelegramPhase::Error => {
                self.telegram.phase = TelegramPhase::Starting;
                self.telegram.error = None;
                self.telegram.last_event = None;
                self.telegram.probing = true;
                self.log(
                    LogLevel::Info,
                    "Telegram",
                    format!(
                        "Запуск Telegram WS-прокси (канал: {})",
                        self.telegram_channel_label()
                    ),
                );
                let data_dir = self.data_dir.clone();
                let settings = self.settings.clone();
                let preferred = self.settings.tg_port;
                let (tx, rx) = mpsc::channel();
                self.telegram_start_rx = Some(rx);
                std::thread::spawn(move || {
                    let result = tgws::start_blocking(&data_dir, preferred, &settings);
                    let _ = tx.send(result);
                });
            }
        }
    }

    pub fn telegram_restart_if_running(&mut self) {
        if self.telegram.phase == TelegramPhase::Running {
            self.telegram_stop_internal(None);
            self.telegram_toggle();
        }
    }

    pub fn poll_telegram_start(&mut self) {
        let mut outcome: Option<Result<tgws::StartedTelegram, String>> = None;
        let mut clear = false;
        if let Some(rx) = &self.telegram_start_rx {
            match rx.try_recv() {
                Ok(result) => {
                    outcome = Some(result);
                    clear = true;
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    outcome = Some(Err("Поток запуска Telegram WS-прокси завершился".to_string()));
                    clear = true;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        if clear {
            self.telegram_start_rx = None;
        }
        if let Some(result) = outcome {
            match result {
                Ok(started) => {
                    if self.settings.tg_secret != started.secret {
                        self.settings.tg_secret = started.secret.clone();
                        let _ = config::save_settings(&self.data_dir, &self.settings);
                    }
                    self.telegram.phase = TelegramPhase::Running;
                    self.telegram.port = started.port;
                    self.telegram.secret = started.secret;
                    self.telegram.error = None;
                    self.telegram.probing = false;
                    self.telegram.secure = Some(self.settings.tg_secure_443);
                    self.telegram.channel = Some(self.telegram_channel_label());
                    self.telegram.last_event = None;
                    self.telegram_child = Some(started.child);
                    self.log(
                        LogLevel::Info,
                        "Telegram",
                        format!(
                            "Telegram WS-прокси работает: 127.0.0.1:{}, канал: {}",
                            self.telegram.port,
                            self.telegram_channel_label()
                        ),
                    );
                }
                Err(e) => {
                    self.telegram.phase = TelegramPhase::Error;
                    self.telegram.error = Some(e.clone());
                    self.telegram.probing = false;
                    self.log(LogLevel::Error, "Telegram", e);
                }
            }
        }
    }

    pub fn poll_telegram_process(&mut self) {
        let exited = match self.telegram_child.as_mut() {
            Some(child) => match child.try_wait() {
                Ok(Some(status)) => Some(status),
                _ => None,
            },
            None => None,
        };
        if let Some(status) = exited {
            self.telegram_child = None;
            if matches!(self.telegram.phase, TelegramPhase::Running | TelegramPhase::Starting) {
                self.telegram.phase = TelegramPhase::Error;
                let msg = format!(
                    "Процесс ZapretTgWsProxy завершился (код {})",
                    status.code().unwrap_or(-1)
                );
                self.telegram.error = Some(msg.clone());
                self.telegram.probing = false;
                self.log(LogLevel::Error, "Telegram", msg);
            }
        }
    }
}

impl Drop for App {
    fn drop(&mut self) {
        if let Some(mut child) = self.telegram_child.take() {
            tgws::kill_process_tree(&mut child);
        }
        if let Some(rx) = self.telegram_start_rx.take() {
            drop(rx);
        }
    }
}

pub fn generate_secret() -> String {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let mut state = nanos ^ (pid << 64) ^ 0x9e3779b97f4a7c15_u128;
    let mut out = String::with_capacity(32);
    for _ in 0..16 {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        let byte = (state & 0xff) as u8;
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.positioned {
            if let Some(mon) = ctx.input(|i| i.viewport().monitor_size) {
                let inner_h = (mon.y - 96.0).clamp(640.0, 915.0);
                if (inner_h - 915.0).abs() > 1.0 {
                    ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(egui::vec2(412.0, inner_h)));
                }
                let outer_w = 428.0_f32.min(mon.x);
                let outer_h = inner_h + 39.0;
                let x = ((mon.x - outer_w) * 0.5).max(0.0);
                let y = ((mon.y - outer_h) * 0.5).max(0.0);
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(x, y)));
                self.positioned = true;
            }
        }
        if self.first_frame {
            self.first_frame = false;
            if self.pending_start {
                self.start_flow();
            }
            if self.launch_tg_autostart {
                self.telegram_toggle();
            }
        }
        self.poll_telegram_start();
        self.poll_telegram_process();
        if self.exit_after_elevate {
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            return;
        }
        if let Some(notice) = &self.notice {
            if Instant::now() >= notice.until {
                self.notice = None;
            }
        }
        ctx.request_repaint_after(Duration::from_millis(250));
        let status = self.worker.status();

        // Нижняя навигация, как в BottomNavigationView на телефоне.
        if self.screen != Screen::Domains {
            egui::TopBottomPanel::bottom("phone_bottom_nav")
                .exact_height(80.0)
                .show_separator_line(false)
                .frame(
                    egui::Frame::new()
                        .fill(theme::CARD)
                        .inner_margin(egui::Margin::same(0)),
                )
                .show(ctx, |ui| {
                    self.render_bottom_nav(ui);
                });
        }

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(theme::SURFACE)
                    .inner_margin(egui::Margin::same(0)),
            )
            .show(ctx, |ui| match self.screen {
                Screen::Home => self.render_home(ui, &status),
                Screen::Telegram => self.render_telegram(ui),
                Screen::Settings => self.render_settings(ui),
                Screen::Logs => self.render_logs(ui, &status),
                Screen::Domains => self.render_domains(ui),
            });

        self.render_modals(ctx);

        if let Some(notice) = &self.notice {
            widgets::toast_area(ctx, &notice.text);
        }
    }
}

pub fn run_gui() -> eframe::Result<()> {
    let icon = egui::IconData {
        rgba: include_bytes!("../assets/icon.rgba").to_vec(),
        width: 128,
        height: 128,
    };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Zapret2 Easy")
            .with_icon(icon)
            .with_inner_size([412.002, 915.0])
            .with_min_inner_size([360.0, 640.0])
            .with_resizable(false),
        ..Default::default()
    };
    eframe::run_native(
        "Zapret2 Easy",
        options,
        Box::new(|cc| Ok(Box::new(App::new(cc)))),
    )
}

/// Минимальный headless-режим для диагностики и автотестов:
/// `ZapretDesyncDPI --headless [--tun] [--port 1080] [--duration 30] [--preset NAME] [--config-file PATH]`.
pub fn run_headless(args: &[String]) -> Result<(), String> {
    let data_dir = config::data_dir();
    let mut settings = config::load_settings(&data_dir);
    let tun_enabled = args.iter().any(|a| a == "--tun");
    settings.tun_enabled = tun_enabled;
    if let Some(pos) = args.iter().position(|a| a == "--port") {
        settings.port = args
            .get(pos + 1)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| "некорректный --port".to_string())?;
    }
    if let Some(pos) = args.iter().position(|a| a == "--preset") {
        settings.preset = args
            .get(pos + 1)
            .cloned()
            .ok_or_else(|| "некорректный --preset".to_string())?;
    }
    let duration = if let Some(pos) = args.iter().position(|a| a == "--duration") {
        Some(
            args.get(pos + 1)
                .and_then(|v| v.parse::<u64>().ok())
                .ok_or_else(|| "некорректный --duration".to_string())?,
        )
    } else {
        None
    };

    let mut logs = Vec::new();
    supercell::refresh_if_needed(&mut settings, &mut logs);
    for line in &logs {
        println!("{line}");
    }
    let records = supercell::records(&settings);
    let mut config_toml = config::build_native_config(&settings, &records);
    if let Some(pos) = args.iter().position(|a| a == "--config-file") {
        let path = args
            .get(pos + 1)
            .ok_or_else(|| "некорректный --config-file".to_string())?;
        config_toml = std::fs::read_to_string(path)
            .map_err(|e| format!("не удалось прочитать {path}: {e}"))?;
    }
    let mut tun = None;
    if tun_enabled {
        let iface = platform::default_interface()
            .ok_or_else(|| "не найден физический интерфейс по умолчанию".to_string())?;
        platform::set_bind_interface(iface.if_index);
        println!("physical interface {} (ifIndex {})", iface.name, iface.if_index);
    } else {
        platform::set_bind_interface(0);
    }
    let mut engine = match engine::start(&config_toml, settings.port) {
        Ok(handle) => {
            println!("RustRoute SOCKS5 listening on 127.0.0.1:{}", settings.port);
            Some(handle)
        }
        Err(e) => return Err(e),
    };
    if tun_enabled {
        match tunnel::start_tun(&data_dir, settings.port, settings.mtu) {
            Ok(handle) => {
                println!("TUN ready: {}", handle.tun_name);
                tun = Some(handle);
            }
            Err(e) => {
                stop_all(&mut engine, &mut tun);
                return Err(e);
            }
        }
    }
    if let Some(secs) = duration {
        let deadline = Instant::now() + Duration::from_secs(secs);
        while Instant::now() < deadline {
            if let Some(handle) = tun.as_mut() {
                if !handle.is_alive() {
                    println!("TUN process exited");
                    break;
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    } else {
        println!("Нажмите Enter для остановки...");
        let mut line = String::new();
        let _ = std::io::stdin().read_line(&mut line);
    }
    stop_all(&mut engine, &mut tun);
    println!("stopped");
    Ok(())
}
