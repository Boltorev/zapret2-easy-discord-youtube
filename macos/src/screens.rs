use crate::app::{
    App, LogEntry, LogLevel, Modal, Phase, Screen, Status, TelegramPhase, APP_VERSION,
};
use crate::config;
use crate::platform;
use crate::theme;
use crate::widgets::{self as w, ButtonKind, HAlign, NavIcon};
use std::time::Instant;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, Margin, Pos2, Rect, ScrollArea, Sense, Stroke,
    TextEdit, Ui, Vec2,
};

const PAD_SIDE: i8 = 20;

fn phase_color(phase: Phase) -> Color32 {
    match phase {
        Phase::Running => theme::STATE_ON,
        Phase::Starting | Phase::Stopping => theme::STATE_BUSY,
        Phase::Stopped | Phase::Error => theme::STATE_OFF,
    }
}

fn phase_label(phase: Phase) -> &'static str {
    match phase {
        Phase::Stopped => "ВЫКЛЮЧЕНО",
        Phase::Starting => "ЗАПУСК…",
        Phase::Running => "РАБОТАЕТ",
        Phase::Stopping => "ОСТАНОВКА…",
        Phase::Error => "ОШИБКА",
    }
}

fn phase_vpn_value(phase: Phase) -> &'static str {
    match phase {
        Phase::Stopped => "Остановлен",
        Phase::Starting => "Запуск…",
        Phase::Running => "Работает",
        Phase::Stopping => "Остановка…",
        Phase::Error => "Ошибка",
    }
}

fn phase_hint(phase: Phase, status: &Status) -> String {
    if phase == Phase::Error && !status.message.is_empty() {
        return status.message.clone();
    }
    match phase {
        Phase::Stopped => "Нажмите, чтобы включить VPN".to_string(),
        Phase::Starting => "Проверяем стратегии и создаём туннель…".to_string(),
        Phase::Running => {
            if status.mode_tun {
                "VPN активен · трафик идёт через RustRoute".to_string()
            } else {
                "SOCKS5-прокси активен · трафик идёт через RustRoute".to_string()
            }
        }
        Phase::Stopping => "Закрываем туннель…".to_string(),
        Phase::Error => "Не удалось запустить VPN. Подробности в журнале.".to_string(),
    }
}

fn format_uptime(started: Option<Instant>) -> String {
    let Some(started) = started else {
        return "—".to_string();
    };
    let total = started.elapsed().as_secs();
    let hours = total / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

fn kv_row(ui: &mut Ui, left: &str, right: &str, pad_v: f32) {
    let font = theme::regular(14.0);
    let h = w::line_height(&font) + pad_v * 2.0;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, h), Sense::hover());
    w::text_in(ui, rect, left, font, theme::TEXT_SECONDARY, HAlign::Left);
    w::text_in_clipped(
        ui,
        rect,
        right,
        theme::bold(14.0),
        theme::TEXT_PRIMARY,
        HAlign::Right,
    );
}

fn screen_title(ui: &mut Ui, title: &str, subtitle: Option<&str>, subtitle_size: f32, gap: f32) {
    let width = ui.available_width();
    let title_font = theme::bold(30.0);
    let title_h = w::line_height(&title_font);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, title_h), Sense::hover());
    w::text_in(ui, rect, title, title_font, theme::TEXT_PRIMARY, HAlign::Left);
    if let Some(sub) = subtitle {
        ui.add_space(gap);
        w::paragraph(
            ui,
            sub,
            theme::regular(subtitle_size),
            theme::TEXT_SECONDARY,
        );
    }
}

fn footer(ui: &mut Ui) {
    ui.add_space(20.0);
    let h = w::line_height(&theme::regular(11.0));
    let (rect, _) = ui.allocate_exact_size(Vec2::new(ui.available_width(), h), Sense::hover());
    w::text_in(
        ui,
        rect,
        "RustRoute · hev 2.20.0 · TG WS Proxy",
        theme::regular(11.0),
        theme::TEXT_SECONDARY,
        HAlign::Center,
    );
}

fn small_text_button(
    ui: &mut Ui,
    rect: Rect,
    id_source: &str,
    text: &str,
    font_size: f32,
    enabled: bool,
) -> bool {
    w::button_in_rect(
        ui,
        rect,
        id_source,
        text,
        ButtonKind::Text,
        font_size,
        16,
        enabled,
        false,
    )
    .clicked()
}

fn inline_text_button_width(ui: &Ui, text: &str, font_size: f32) -> f32 {
    w::text_width(ui, text, theme::medium(font_size)) + 18.0
}

fn wrap_content_button(
    ui: &mut Ui,
    id_source: &str,
    text: &str,
    kind: ButtonKind,
    height: f32,
    radius: u8,
    enabled: bool,
) -> egui::Response {
    let width = w::wrap_button_width(ui, text, 13.0).max(72.0);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    w::button_in_rect(ui, rect, id_source, text, kind, 13.0, radius, enabled, false)
}


impl App {
    pub(crate) fn render_bottom_nav(&mut self, ui: &mut Ui) {
        let rect = ui.max_rect();
        // Мягкая тень над нижней панелью.
        for i in 0..4 {
            let alpha = 12 - i * 3;
            ui.painter().rect_filled(
                Rect::from_min_size(
                    Pos2::new(rect.left(), rect.top() + i as f32),
                    Vec2::new(rect.width(), 1.0),
                ),
                CornerRadius::ZERO,
                Color32::from_black_alpha(alpha as u8),
            );
        }
        let items = [
            (Screen::Home, "Главная", NavIcon::Home),
            (Screen::Telegram, "Telegram", NavIcon::Telegram),
            (Screen::Settings, "Настройки", NavIcon::Settings),
            (Screen::Logs, "Логи", NavIcon::Logs),
        ];
        let cell_w = rect.width() / items.len() as f32;
        let painter = ui.painter().clone();
        for (index, (screen, label, icon)) in items.iter().enumerate() {
            let item_rect = Rect::from_min_size(
                Pos2::new(rect.left() + index as f32 * cell_w, rect.top()),
                Vec2::new(cell_w, rect.height()),
            );
            let id = ui.make_persistent_id(("nav_item", index));
            let response = ui.interact(item_rect, id, Sense::click());
            if response.hovered() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
            if response.clicked() {
                self.screen = *screen;
                self.log_level_menu_open = false;
            }
            let active = self.screen == *screen;
            let color = if active {
                theme::BRAND_GREEN
            } else {
                theme::TEXT_SECONDARY
            };
            let icon_center = Pos2::new(item_rect.center().x, item_rect.top() + 27.0);
            if active {
                painter.rect_filled(
                    Rect::from_center_size(icon_center, Vec2::new(64.0, 32.0)),
                    CornerRadius::same(16),
                    theme::BRAND_GREEN_CONTAINER,
                );
            }
            w::draw_nav_icon(&painter, *icon, icon_center, color, theme::CARD);
            let label_rect = Rect::from_min_size(
                Pos2::new(item_rect.left(), item_rect.top() + 48.0),
                Vec2::new(cell_w, 24.0),
            );
            w::text_in(
                ui,
                label_rect,
                label,
                theme::medium(12.0),
                color,
                HAlign::Center,
            );
        }
    }

    pub(crate) fn render_home(&mut self, ui: &mut Ui, status: &Status) {
        ScrollArea::vertical()
            .id_salt("home_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        left: PAD_SIDE,
                        right: PAD_SIDE,
                        top: 20,
                        bottom: 28,
                    })
                    .show(ui, |ui| {
                        let width = ui.available_width();

                        // Заголовок и FAQ
                        let h1 = w::line_height(&theme::bold(30.0));
                        let h2 = w::line_height(&theme::regular(14.0));
                        let h3 = w::line_height(&theme::regular(13.0));
                        let header_h = h1 + 2.0 + h2 + 6.0 + h3;
                        let (header_rect, _) = ui.allocate_exact_size(
                            Vec2::new(width, header_h.max(40.0)),
                            Sense::hover(),
                        );
                        let title_rect =
                            Rect::from_min_size(header_rect.min, Vec2::new(width, h1));
                        w::text_in(
                            ui,
                            title_rect,
                            "Zapret2 Easy",
                            theme::bold(30.0),
                            theme::TEXT_PRIMARY,
                            HAlign::Left,
                        );
                        let subtitle_rect = Rect::from_min_size(
                            Pos2::new(header_rect.left(), title_rect.bottom() + 2.0),
                            Vec2::new(width, h2),
                        );
                        w::text_in(
                            ui,
                            subtitle_rect,
                            &format!(
                                "Обход DPI на {} · движок RustRoute",
                                platform::platform_name()
                            ),
                            theme::regular(14.0),
                            theme::TEXT_SECONDARY,
                            HAlign::Left,
                        );
                        let version_rect = Rect::from_min_size(
                            Pos2::new(header_rect.left(), subtitle_rect.bottom() + 6.0),
                            Vec2::new(width, h3),
                        );
                        w::text_in(
                            ui,
                            version_rect,
                            &format!("Версия {APP_VERSION}"),
                            theme::regular(13.0),
                            theme::TEXT_SECONDARY,
                            HAlign::Left,
                        );
                        let faq_w = inline_text_button_width(ui, "FAQ", 14.0);
                        let faq_rect = Rect::from_min_size(
                            Pos2::new(header_rect.right() - faq_w, header_rect.top() + 2.0),
                            Vec2::new(faq_w, 36.0),
                        );
                        if small_text_button(ui, faq_rect, "btn_faq", "FAQ", 14.0, true) {
                            self.modal = Modal::Faq;
                        }

                        // Баннер конфликта с другим обходом/VPNirth
                        if let Some(conflict) = self.conflict.clone() {
                            ui.add_space(10.0);
                            w::card_bordered(20, 16, theme::STATE_BUSY).show(ui, |ui| {
                                w::section_label(ui, "СТОРОННИЙ VPN");
                                ui.add_space(6.0);
                                w::paragraph(
                                    ui,
                                    &format!(
                                        "Обнаружен другой обход DPI: {conflict}. Пока он работает, обход и Telegram-прокси могут не работать. Отключите его и попробуйте снова."
                                    ),
                                    theme::regular(13.0),
                                    theme::TEXT_SECONDARY,
                                );
                                ui.add_space(10.0);
                                if wrap_content_button(
                                    ui,
                                    "btn_conflict_refresh",
                                    "Проверить снова",
                                    ButtonKind::Tonal,
                                    36.0,
                                    18,
                                    true,
                                )
                                .clicked()
                                {
                                    self.conflict = platform::detect_conflict();
                                    self.log(
                                        LogLevel::Info,
                                        "MainActivity",
                                        "Проверка конфликтов окружения обновлена",
                                    );
                                }
                            });
                        }

                        // Большая круглая кнопка питания.
                        ui.add_space(26.0);
                        let (power_area, _) = ui.allocate_exact_size(
                            Vec2::new(width, 208.0),
                            Sense::hover(),
                        );
                        let center = power_area.center();
                        let circle_rect =
                            Rect::from_center_size(center, Vec2::new(208.0, 208.0));
                        let power_id = ui.make_persistent_id("power_button");
                        let power_response =
                            ui.interact(circle_rect, power_id, Sense::click());
                        if power_response.hovered() {
                            ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                        }
                        if power_response.clicked() {
                            self.toggle_power();
                        }
                        let color = phase_color(status.phase);
                        for i in 0..5 {
                            let r = 104.0 + i as f32 * 1.5;
                            ui.painter().circle_filled(
                                center + Vec2::new(0.0, 4.0 + i as f32),
                                r,
                                Color32::from_black_alpha(6),
                            );
                        }
                        ui.painter().circle_filled(center, 104.0, color);
                        w::draw_power_icon(ui.painter(), center, 84.0, theme::WHITE);

                        ui.add_space(18.0);
                        let label_font = theme::bold(20.0);
                        let (label_rect, _) = ui.allocate_exact_size(
                            Vec2::new(width, w::line_height(&label_font)),
                            Sense::hover(),
                        );
                        w::text_in(
                            ui,
                            label_rect,
                            phase_label(status.phase),
                            label_font,
                            color,
                            HAlign::Center,
                        );
                        ui.add_space(4.0);
                        w::paragraph_centered(
                            ui,
                            &phase_hint(status.phase, status),
                            theme::regular(13.0),
                            theme::TEXT_SECONDARY,
                        );

                        // Карточка «Состояние».
                        ui.add_space(26.0);
                        w::card_frame(20, 18).show(ui, |ui| {
                            w::section_label(ui, "СОСТОЯНИЕ");
                            kv_row(ui, "VPN", phase_vpn_value(status.phase), 11.0);
                            let tun_value = if status.tun_name.is_empty() {
                                "—"
                            } else {
                                status.tun_name.as_str()
                            };
                            kv_row(ui, "TUN-интерфейс", tun_value, 6.0);
                            let engine_value = if status.engine_label.is_empty() {
                                "—"
                            } else {
                                status.engine_label.as_str()
                            };
                            kv_row(ui, "Движок", engine_value, 6.0);
                            let socks_value = if status.phase == Phase::Running {
                                format!("127.0.0.1:{}", status.port)
                            } else {
                                "—".to_string()
                            };
                            kv_row(ui, "SOCKS5", &socks_value, 6.0);
                            kv_row(ui, "Пресет", &self.preset_display(), 6.0);

                            // Кнопки «Изменить» / «Сбросить» справа.
                            let btn_h = 36.0;
                            let (btn_row, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), btn_h),
                                Sense::hover(),
                            );
                            let reset_text = "Сбросить";
                            let change_text = "Изменить";
                            let reset_w = inline_text_button_width(ui, reset_text, 14.0);
                            let change_w = inline_text_button_width(ui, change_text, 14.0);
                            let reset_rect = Rect::from_min_size(
                                Pos2::new(btn_row.right() - reset_w, btn_row.top()),
                                Vec2::new(reset_w, btn_h),
                            );
                            let change_rect = Rect::from_min_size(
                                Pos2::new(reset_rect.left() - change_w, btn_row.top()),
                                Vec2::new(change_w, btn_h),
                            );
                            if small_text_button(
                                ui,
                                change_rect,
                                "btn_preset_change",
                                change_text,
                                14.0,
                                true,
                            ) {
                                self.modal = Modal::PresetPicker;
                            }
                            if small_text_button(
                                ui,
                                reset_rect,
                                "btn_preset_reset",
                                reset_text,
                                14.0,
                                self.settings.preset_manual,
                            ) {
                                self.reset_preset();
                            }

                            kv_row(ui, "Ротаций", "0", 6.0);
                            kv_row(ui, "В работе", &format_uptime(status.started_at), 6.0);
                            kv_row(ui, "Трафик", "—", 6.0);
                        });

                        // Карточка журнала (превью 6 строк).
                        ui.add_space(14.0);
                        w::card_frame(20, 16).show(ui, |ui| {
                            let head_h = 32.0;
                            let (head_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), head_h),
                                Sense::hover(),
                            );
                            let label_w = 120.0;
                            let label_rect = Rect::from_min_size(
                                head_rect.min,
                                Vec2::new(label_w, head_h),
                            );
                            w::text_in(
                                ui,
                                label_rect,
                                "ЖУРНАЛ",
                                theme::medium(11.0),
                                theme::TEXT_SECONDARY,
                                HAlign::Left,
                            );
                            let clear_w = inline_text_button_width(ui, "Очистить", 12.0);
                            let export_w = inline_text_button_width(ui, "Скачать", 12.0);
                            let clear_rect = Rect::from_min_size(
                                Pos2::new(head_rect.right() - clear_w, head_rect.top()),
                                Vec2::new(clear_w, head_h),
                            );
                            let export_rect = Rect::from_min_size(
                                Pos2::new(clear_rect.left() - export_w, head_rect.top()),
                                Vec2::new(export_w, head_h),
                            );
                            if small_text_button(
                                ui,
                                export_rect,
                                "btn_home_export_log",
                                "Скачать",
                                12.0,
                                true,
                            ) {
                                self.export_logs();
                            }
                            if small_text_button(
                                ui,
                                clear_rect,
                                "btn_home_clear_log",
                                "Очистить",
                                12.0,
                                true,
                            ) {
                                self.clear_logs_immediate();
                            }
                            ui.add_space(4.0);
                            let inner_width = (ui.available_width() - 20.0).max(40.0);
                            let visible: Vec<String> = status
                                .logs
                                .iter()
                                .rev()
                                .take(6)
                                .collect::<Vec<_>>()
                                .into_iter()
                                .rev()
                                .map(LogEntry::to_display_line)
                                .collect();
                            let text = if visible.is_empty() {
                                "Пока нет событий".to_string()
                            } else {
                                visible.join("\n")
                            };
                            let mut job = egui::text::LayoutJob::simple(
                                text,
                                theme::mono(11.0),
                                theme::LOG_TEXT,
                                inner_width,
                            );
                            job.wrap.max_rows = 6;
                            job.wrap.overflow_character = Some('…');
                            let galley = ui.fonts(|f| f.layout_job(job));
                            let panel_h = galley.size().y + 20.0;
                            let (panel_rect, _) = ui.allocate_exact_size(
                                Vec2::new(ui.available_width(), panel_h),
                                Sense::hover(),
                            );
                            ui.painter().rect_filled(
                                panel_rect,
                                CornerRadius::same(12),
                                theme::LOG_BG,
                            );
                            let inner = panel_rect.shrink(10.0);
                            ui.painter().galley(
                                inner.min,
                                galley,
                                theme::LOG_TEXT,
                            );
                        });

                        footer(ui);
                    });
            });
    }

    pub(crate) fn render_settings(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("settings_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        left: PAD_SIDE,
                        right: PAD_SIDE,
                        top: 20,
                        bottom: 24,
                    })
                    .show(ui, |ui| {
                        screen_title(ui, "Настройки", Some("Приложения и домены"), 13.0, 0.0);

                        // Приложения и домены
                        ui.add_space(16.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "НАСТРОЙКИ");
                            if w::text_row_button(ui, "btn_apps", "Приложения", 44.0, true).clicked() {
                                self.toast("Фильтрация по приложениям доступна в Android-версии");
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    "Открыт раздел «Приложения» (на десктопе не поддерживается)",
                                );
                            }
                            if w::text_row_button(ui, "btn_domains", "Домены", 44.0, true).clicked() {
                                self.open_domains();
                            }
                        });

                        // Язык
                        ui.add_space(14.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "ЯЗЫК");
                            ui.add_space(6.0);
                            w::paragraph(
                                ui,
                                "По умолчанию — язык системы. Можно выбрать принудительно.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );
                            ui.add_space(8.0);
                            let mut selected = Some(self.lang_draft.clone());
                            let choices = [
                                ("system", "Как в системе"),
                                ("ru", "Русский"),
                                ("en", "English"),
                                ("zh", "中文"),
                            ];
                            for (key, label) in choices {
                                w::radio_row(ui, ("lang", key), label, &mut selected, key);
                            }
                            self.lang_draft = selected.unwrap_or_else(|| "system".to_string());
                            ui.add_space(10.0);
                            if wrap_content_button(
                                ui,
                                "btn_lang_save",
                                "Сохранить язык",
                                ButtonKind::Tonal,
                                36.0,
                                18,
                                true,
                            )
                            .clicked()
                            {
                                self.settings.language = self.lang_draft.clone();
                                self.save_settings_silent();
                                self.log(LogLevel::Info, "Settings", "Язык сохранён");
                                self.toast("Язык сохранён");
                            }
                        });

                        // Сеть и DNS
                        ui.add_space(14.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "СЕТЬ И DNS");
                            ui.add_space(12.0);
                            let mut supercell = self.settings.supercell_dns;
                            if w::switch_row(
                                ui,
                                "sw_supercell_dns",
                                "DNS для игр Supercell",
                                &mut supercell,
                            ) {
                                self.settings.supercell_dns = supercell;
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    format!(
                                        "DNS для игр Supercell: {}",
                                        if supercell { "включён" } else { "выключен" }
                                    ),
                                );
                                self.toast("DNS для Supercell обновлён. Перезапустите обход, чтобы применить.");
                                self.restart_if_running();
                            }
                            ui.add_space(4.0);
                            w::paragraph(
                                ui,
                                "Clash of Clans, Clash Royale и Brawl Stars получают адреса через dns.nullsproxy.com только для своих игровых доменов — остальные приложения и сайты используют обычный DNS. Игры должны оставаться внутри VPN. Если включён «Персональный DNS», выключите его.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );

                            ui.add_space(14.0);
                            let mut bypass = self.settings.proxy_bypass;
                            if w::switch_row(
                                ui,
                                "sw_proxy_bypass",
                                "Telegram-прокси через обход DPI",
                                &mut bypass,
                            ) {
                                self.settings.proxy_bypass = bypass;
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    format!(
                                        "Прокси через обход: {}",
                                        if bypass { "включён" } else { "выключен" }
                                    ),
                                );
                                self.toast("Режим прокси сохранён. Перезапустите обход и прокси.");
                                self.restart_if_running();
                            }
                            ui.add_space(4.0);
                            w::paragraph(
                                ui,
                                "Маршрут прокси через туннель. На части сетей Cloudflare через обход не открывается — если при включённом VPN прокси перестал работать, выключите эту настройку.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );

                            ui.add_space(14.0);
                            let mut tun = self.settings.tun_enabled;
                            if w::switch_row(
                                ui,
                                "sw_tun_mode",
                                "VPN-режим (TUN через hev-socks5-tunnel)",
                                &mut tun,
                            ) {
                                self.settings.tun_enabled = tun;
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    format!(
                                        "VPN-режим (TUN): {}",
                                        if tun { "включён" } else { "выключен" }
                                    ),
                                );
                                self.toast(if tun {
                                    "VPN-режим включён. Для TUN нужны права администратора."
                                } else {
                                    "VPN-режим выключен: доступен SOCKS5-прокси 127.0.0.1:1080"
                                });
                            }
                            ui.add_space(4.0);
                            w::paragraph(
                                ui,
                                "Весь трафик системы через hev-socks5-tunnel. На Windows требуются права администратора, на macOS — запуск через sudo. Если выключено — поднимается только локальный SOCKS5-прокси на 127.0.0.1.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );
                        });

                        // Автозапуск
                        ui.add_space(14.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "АВТОЗАПУСК");
                            ui.add_space(6.0);
                            w::paragraph(
                                ui,
                                "Что включать при входе в систему. По умолчанию ничего — включите только то, что нужно вам.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );
                            ui.add_space(12.0);
                            let mut vpn = self.settings.autostart_vpn;
                            if w::switch_row(
                                ui,
                                "sw_autostart_vpn",
                                "Обход (VPN) при загрузке",
                                &mut vpn,
                            ) {
                                self.settings.autostart_vpn = vpn;
                                self.apply_autostart_settings();
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    format!(
                                        "Автозапуск VPN: {}",
                                        if vpn { "включён" } else { "выключен" }
                                    ),
                                );
                            }
                            ui.add_space(6.0);
                            let mut proxy = self.settings.autostart_proxy;
                            if w::switch_row(
                                ui,
                                "sw_autostart_proxy",
                                "Telegram-прокси при загрузке",
                                &mut proxy,
                            ) {
                                self.settings.autostart_proxy = proxy;
                                self.apply_autostart_settings();
                                self.log(
                                    LogLevel::Info,
                                    "Settings",
                                    format!(
                                        "Автозапуск прокси: {}",
                                        if proxy { "включён" } else { "выключен" }
                                    ),
                                );
                            }
                        });

                        // Резервная копия
                        ui.add_space(14.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "РЕЗЕРВНАЯ КОПИЯ");
                            ui.add_space(6.0);
                            w::paragraph(
                                ui,
                                "Пресет, правила приложений, свои домены и настройки Telegram — в один файл. Пригодится при переходе на другое устройство.",
                                theme::regular(13.0),
                                theme::TEXT_SECONDARY,
                            );
                            ui.add_space(10.0);
                            let row_w = ui.available_width();
                            let (row_rect, _) = ui.allocate_exact_size(
                                Vec2::new(row_w, 40.0),
                                Sense::hover(),
                            );
                            let gap = 8.0;
                            let half = (row_w - gap) * 0.5;
                            let left_rect = Rect::from_min_size(
                                row_rect.min,
                                Vec2::new(half, row_rect.height()),
                            );
                            let right_rect = Rect::from_min_size(
                                Pos2::new(left_rect.right() + gap, row_rect.top()),
                                Vec2::new(half, row_rect.height()),
                            );
                            if w::button_in_rect(
                                ui,
                                left_rect,
                                "btn_backup_export",
                                "Сохранить в файл",
                                ButtonKind::Tonal,
                                13.0,
                                20,
                                true,
                                false,
                            )
                            .clicked()
                            {
                                self.export_backup();
                            }
                            if w::button_in_rect(
                                ui,
                                right_rect,
                                "btn_backup_import",
                                "Загрузить из файла",
                                ButtonKind::Outlined,
                                13.0,
                                20,
                                true,
                                false,
                            )
                            .clicked()
                            {
                                self.pick_backup_import();
                            }
                        });

                        footer(ui);
                    });
            });
    }

    pub(crate) fn render_telegram(&mut self, ui: &mut Ui) {
        ScrollArea::vertical()
            .id_salt("telegram_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                egui::Frame::new()
                    .inner_margin(Margin {
                        left: PAD_SIDE,
                        right: PAD_SIDE,
                        top: 20,
                        bottom: 24,
                    })
                    .show(ui, |ui| {
                        screen_title(
                            ui,
                            "Telegram WS-прокси",
                            Some("Локальный MTProto → WebSocket. Применяется к Telegram на этом устройстве."),
                            13.0,
                            2.0,
                        );

                        // Состояние прокси
                        ui.add_space(16.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "СОСТОЯНИЕ");
                            ui.add_space(6.0);
                            let (status_text, status_color) = match self.telegram.phase {
                                TelegramPhase::Stopped => {
                                    ("Остановлен".to_string(), theme::TEXT_SECONDARY)
                                }
                                TelegramPhase::Starting => {
                                    ("Запускается…".to_string(), theme::STATE_BUSY)
                                }
                                TelegramPhase::Running => (
                                    format!("Работает на 127.0.0.1:{}", self.telegram.port),
                                    theme::STATE_ON,
                                ),
                                TelegramPhase::Error => (
                                    format!(
                                        "Ошибка: {}",
                                        self.telegram.error.as_deref().unwrap_or("unknown")
                                    ),
                                    theme::STATE_OFF,
                                ),
                            };
                            w::paragraph(
                                ui,
                                &status_text,
                                theme::bold(14.0),
                                status_color,
                            );
                            if matches!(
                                self.telegram.phase,
                                TelegramPhase::Running | TelegramPhase::Starting
                            ) && !self.telegram.secret.is_empty()
                            {
                                ui.add_space(4.0);
                                w::paragraph(
                                    ui,
                                    &format!("Секрет: {}", self.telegram.secret),
                                    theme::mono(11.0),
                                    theme::TEXT_SECONDARY,
                                );
                            }
                            if let Some(event) = &self.telegram.last_event {
                                ui.add_space(4.0);
                                w::paragraph(
                                    ui,
                                    event,
                                    theme::regular(12.0),
                                    theme::TEXT_SECONDARY,
                                );
                            }
                            ui.add_space(8.0);
                            let mut cf = self.settings.tg_cf_enabled;
                            if w::switch_row(
                                ui,
                                "sw_tg_cf",
                                "Cloudflare fallback",
                                &mut cf,
                            ) {
                                self.settings.tg_cf_enabled = cf;
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Telegram",
                                    format!(
                                        "Cloudflare fallback: {}",
                                        if cf { "включён" } else { "выключен" }
                                    ),
                                );
                                self.toast("Перезапустите прокси, чтобы применить");
                            }
                            ui.add_space(4.0);
                            w::paragraph(
                                ui,
                                "Если пинг высокий, выключите fallback и перезапустите прокси. Если Telegram перестанет подключаться — включите обратно.",
                                theme::regular(11.0),
                                theme::TEXT_SECONDARY,
                            );
                            ui.add_space(12.0);
                            let active = matches!(
                                self.telegram.phase,
                                TelegramPhase::Running | TelegramPhase::Starting
                            );
                            let btn_text = if active { "Остановить" } else { "Запустить" };
                            if w::filled_button(
                                ui,
                                "btn_tg_start_stop",
                                btn_text,
                                40.0,
                                14,
                                true,
                            )
                            .clicked()
                            {
                                self.telegram_toggle();
                            }
                            let ready = self.telegram.phase == TelegramPhase::Running;
                            let row_w = ui.available_width();
                            let (row_rect, _) = ui.allocate_exact_size(
                                Vec2::new(row_w, 40.0),
                                Sense::hover(),
                            );
                            let half = row_w * 0.5;
                            let left_rect = Rect::from_min_size(
                                row_rect.min,
                                Vec2::new(half, row_rect.height()),
                            );
                            let right_rect = Rect::from_min_size(
                                Pos2::new(row_rect.left() + half, row_rect.top()),
                                Vec2::new(half, row_rect.height()),
                            );
                            if w::button_in_rect(
                                ui,
                                left_rect,
                                "btn_tg_apply",
                                "Применить в Telegram",
                                ButtonKind::Text,
                                12.0,
                                18,
                                ready,
                                false,
                            )
                            .clicked()
                            {
                                if !self.telegram_apply_link() {
                                    if let Some(link) = self.telegram_link() {
                                        ui.ctx().copy_text(link);
                                        self.toast("Ссылка скопирована");
                                    }
                                }
                            }
                            if w::button_in_rect(
                                ui,
                                right_rect,
                                "btn_tg_copy",
                                "Копировать ссылку",
                                ButtonKind::Text,
                                12.0,
                                18,
                                ready,
                                false,
                            )
                            .clicked()
                            {
                                if let Some(link) = self.telegram_link() {
                                    ui.ctx().copy_text(link);
                                    self.toast("Ссылка скопирована");
                                    self.log(
                                        LogLevel::Info,
                                        "Telegram",
                                        "Ссылка на прокси скопирована",
                                    );
                                } else {
                                    self.toast("Сначала запустите WS-прокси");
                                }
                            }
                            ui.add_space(8.0);
                            w::paragraph(
                                ui,
                                "Нажмите «Применить в Telegram» и подтвердите прокси. Если Telegram не открылся — скопируйте ссылку и добавьте вручную: Настройки → Данные и память → Прокси.",
                                theme::regular(12.0),
                                theme::TEXT_SECONDARY,
                            );
                        });

                        // Канал
                        ui.add_space(12.0);
                        w::card_frame(18, 16).show(ui, |ui| {
                            w::section_label(ui, "КАНАЛ");
                            ui.add_space(6.0);
                            let channel_text = match &self.telegram.channel {
                                None => "Сейчас: канал не выбран".to_string(),
                                Some(ch) if self.telegram.probing => {
                                    format!("Сейчас: {ch} · подбираю канал…")
                                }
                                Some(ch) => format!("Сейчас: {ch}"),
                            };
                            w::paragraph(
                                ui,
                                &channel_text,
                                theme::bold(14.0),
                                theme::TEXT_PRIMARY,
                            );
                            ui.add_space(10.0);
                            let row_w = ui.available_width();
                            let (row_rect, _) = ui.allocate_exact_size(
                                Vec2::new(row_w, 40.0),
                                Sense::hover(),
                            );
                            let gap = 2.0;
                            let half = (row_w - gap) * 0.5;
                            let left_rect = Rect::from_min_size(
                                row_rect.min,
                                Vec2::new(half, row_rect.height()),
                            );
                            let right_rect = Rect::from_min_size(
                                Pos2::new(left_rect.right() + gap, row_rect.top()),
                                Vec2::new(half, row_rect.height()),
                            );
                            let current_secure = self
                                .telegram
                                .secure
                                .unwrap_or(self.settings.tg_secure_443);
                            if w::button_in_rect(
                                ui,
                                left_rect,
                                "btn_tg_tls",
                                "TLS 443",
                                if current_secure {
                                    ButtonKind::Tonal
                                } else {
                                    ButtonKind::Outlined
                                },
                                12.0,
                                20,
                                true,
                                false,
                            )
                            .clicked()
                            {
                                self.settings.tg_secure_443 = true;
                                self.telegram.secure = Some(true);
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Telegram",
                                    "Выбран канал TLS 443",
                                );
                                self.toast("Канал выбран для этой сети");
                                self.telegram_restart_if_running();
                            }
                            if w::button_in_rect(
                                ui,
                                right_rect,
                                "btn_tg_http",
                                "HTTP 80",
                                if !current_secure {
                                    ButtonKind::Tonal
                                } else {
                                    ButtonKind::Outlined
                                },
                                12.0,
                                20,
                                true,
                                false,
                            )
                            .clicked()
                            {
                                self.settings.tg_secure_443 = false;
                                self.telegram.secure = Some(false);
                                self.save_settings_silent();
                                self.log(
                                    LogLevel::Info,
                                    "Telegram",
                                    "Выбран канал HTTP 80",
                                );
                                self.toast("Канал выбран для этой сети");
                                self.telegram_restart_if_running();
                            }
                            ui.add_space(8.0);
                            w::paragraph(
                                ui,
                                "Канал подбирается автоматически под вашу сеть: на мобильном интернете обычно проходит TLS 443, на домашнем Wi-Fi — HTTP 80. Если канал перестал отдавать данные, приложение само переключится на второй. Ручной выбор запоминается для этой сети.",
                                theme::regular(11.0),
                                theme::TEXT_SECONDARY,
                            );
                        });

                        footer(ui);
                    });
            });
    }

    pub(crate) fn render_logs(&mut self, ui: &mut Ui, status: &Status) {
        egui::Frame::new()
            .inner_margin(Margin {
                left: 14,
                right: 14,
                top: 12,
                bottom: 12,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let full_w = ui.available_width();
                let query = self.log_search.trim().to_lowercase();
                let filtered: Vec<&LogEntry> = status
                    .logs
                    .iter()
                    .filter(|entry| {
                        self.log_filter.is_none_or(|level| entry.level == level)
                            && (query.is_empty()
                                || entry.tag.to_lowercase().contains(&query)
                                || entry.message.to_lowercase().contains(&query))
                    })
                    .collect();
                let count_text =
                    format!("Записей: {} из {}", filtered.len(), status.logs.len());

                // Заголовок с кнопкой «Назад».
                let header_h = 48.0;
                let (header_rect, _) = ui.allocate_exact_size(
                    Vec2::new(full_w, header_h),
                    Sense::hover(),
                );
                let back_rect = Rect::from_min_size(
                    header_rect.min,
                    Vec2::new(44.0, header_rect.height()),
                );
                let back_resp = ui.interact(
                    back_rect,
                    ui.make_persistent_id("logs_back"),
                    Sense::click(),
                );
                if back_resp.hovered() {
                    ui.painter().rect_filled(
                        back_rect.shrink2(Vec2::new(2.0, 4.0)),
                        CornerRadius::same(18),
                        Color32::from_rgba_unmultiplied(30, 142, 90, 18),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if back_resp.clicked() {
                    self.screen = Screen::Home;
                }
                w::draw_back_icon(
                    ui.painter(),
                    back_rect.center(),
                    theme::BRAND_GREEN,
                );
                let count_w = w::text_width(ui, &count_text, theme::regular(12.0)) + 4.0;
                let count_rect = Rect::from_min_size(
                    Pos2::new(header_rect.right() - count_w, header_rect.top()),
                    Vec2::new(count_w, header_h),
                );
                w::text_in(
                    ui,
                    count_rect,
                    &count_text,
                    theme::regular(12.0),
                    theme::TEXT_SECONDARY,
                    HAlign::Right,
                );
                let title_rect = Rect::from_min_size(
                    Pos2::new(back_rect.right(), header_rect.top()),
                    Vec2::new((count_rect.left() - back_rect.right()).max(0.0), header_h),
                );
                w::text_in(
                    ui,
                    title_rect,
                    "Журнал",
                    theme::bold(22.0),
                    theme::TEXT_PRIMARY,
                    HAlign::Left,
                );

                // Поиск и выбор уровня.
                let search_h = 44.0;
                let spinner_w = 112.0;
                let gap = 8.0;
                let search_w = (full_w - spinner_w - gap).max(80.0);
                let (search_rect, _) = ui.allocate_exact_size(
                    Vec2::new(full_w, search_h),
                    Sense::hover(),
                );
                let search_field_rect = Rect::from_min_size(
                    search_rect.min,
                    Vec2::new(search_w, search_h),
                );
                let spinner_rect = Rect::from_min_size(
                    Pos2::new(search_rect.right() - spinner_w, search_rect.top()),
                    Vec2::new(spinner_w, search_h),
                );
                ui.painter().rect_filled(
                    search_field_rect,
                    CornerRadius::same(4),
                    theme::CARD,
                );
                ui.put(
                    search_field_rect.shrink2(Vec2::new(0.0, 2.0)),
                    TextEdit::singleline(&mut self.log_search)
                        .frame(false)
                        .hint_text("Поиск по журналу…")
                        .font(theme::regular(13.0))
                        .text_color(theme::TEXT_PRIMARY)
                        .hint_text_font(theme::regular(13.0))
                        .margin(Margin::symmetric(8, 8))
                        .desired_width(search_w),
                );
                ui.painter().rect_filled(
                    spinner_rect,
                    CornerRadius::same(4),
                    theme::CARD,
                );
                let level_label = match self.log_filter {
                    None => "Все уровни",
                    Some(level) => level.filter_label(),
                };
                let spinner_resp = ui.interact(
                    spinner_rect,
                    ui.make_persistent_id("log_level_spinner"),
                    Sense::click(),
                );
                if spinner_resp.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if spinner_resp.clicked() {
                    self.log_level_menu_open = !self.log_level_menu_open;
                }
                let spinner_text_rect = spinner_rect.shrink2(Vec2::new(8.0, 0.0));
                w::text_in(
                    ui,
                    spinner_text_rect,
                    level_label,
                    theme::regular(13.0),
                    theme::TEXT_PRIMARY,
                    HAlign::Left,
                );
                let arrow_center = Pos2::new(
                    spinner_rect.right() - 16.0,
                    spinner_rect.center().y + 0.5,
                );
                ui.painter().add(egui::Shape::convex_polygon(
                    vec![
                        Pos2::new(arrow_center.x - 4.5, arrow_center.y - 2.5),
                        Pos2::new(arrow_center.x + 4.5, arrow_center.y - 2.5),
                        Pos2::new(arrow_center.x, arrow_center.y + 2.8),
                    ],
                    theme::TEXT_SECONDARY,
                    Stroke::NONE,
                ));
                if self.log_level_menu_open {
                    let ctx = ui.ctx().clone();
                    let popup_pos = Pos2::new(spinner_rect.left(), spinner_rect.bottom() + 2.0);
                    egui::Area::new(Id::new("log_level_popup"))
                        .order(egui::Order::Foreground)
                        .fixed_pos(popup_pos)
                        .show(&ctx, |ui| {
                            egui::Frame::new()
                                .fill(theme::CARD)
                                .corner_radius(CornerRadius::same(6))
                                .stroke(Stroke::new(1.0_f32, theme::OUTLINE))
                                .inner_margin(Margin::same(4))
                                .show(ui, |ui| {
                                    ui.set_width(spinner_w - 8.0);
                                    let options: [(&str, Option<LogLevel>); 5] = [
                                        ("Все уровни", None),
                                        ("DEBUG", Some(LogLevel::Debug)),
                                        ("INFO", Some(LogLevel::Info)),
                                        ("WARN", Some(LogLevel::Warn)),
                                        ("ERROR", Some(LogLevel::Error)),
                                    ];
                                    for (label, value) in options {
                                        let (rect, resp) = ui.allocate_exact_size(
                                            Vec2::new(spinner_w - 8.0, 32.0),
                                            Sense::click(),
                                        );
                                        if resp.hovered() {
                                            ui.painter().rect_filled(
                                                rect,
                                                CornerRadius::same(4),
                                                Color32::from_rgba_unmultiplied(30, 142, 90, 18),
                                            );
                                            ui.ctx()
                                                .set_cursor_icon(egui::CursorIcon::PointingHand);
                                        }
                                        let selected = self.log_filter == value;
                                        w::text_in(
                                            ui,
                                            rect.shrink2(Vec2::new(8.0, 0.0)),
                                            label,
                                            if selected {
                                                theme::medium(13.0)
                                            } else {
                                                theme::regular(13.0)
                                            },
                                            if selected {
                                                theme::BRAND_GREEN
                                            } else {
                                                theme::TEXT_PRIMARY
                                            },
                                            HAlign::Left,
                                        );
                                        if resp.clicked() {
                                            self.log_filter = value;
                                            self.log_level_menu_open = false;
                                        }
                                    }
                                });
                        });
                }

                ui.add_space(8.0);
                let list_h = (ui.available_height() - 46.0).max(120.0);
                let (outer_rect, _) = ui.allocate_exact_size(
                    Vec2::new(full_w, list_h),
                    Sense::hover(),
                );
                ui.painter().rect_filled(
                    outer_rect,
                    CornerRadius::same(0),
                    theme::LOG_BG,
                );
                let inner_rect = outer_rect.shrink(8.0);
                ui.scope_builder(
                    egui::UiBuilder::new().max_rect(inner_rect),
                    |ui| {
                        ScrollArea::vertical()
                            .id_salt("logs_full_scroll")
                            .auto_shrink([false, false])
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.set_width(inner_rect.width());
                                if filtered.is_empty() {
                                    ui.add_space(4.0);
                                    ui.label(
                                        egui::RichText::new("Нет записей по фильтру")
                                            .font(theme::regular(12.0))
                                            .color(theme::TEXT_SECONDARY),
                                    );
                                }
                                for entry in &filtered {
                                    ui.add_space(2.0);
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(entry.to_display_line())
                                                .font(theme::mono(11.0))
                                                .color(theme::LOG_TEXT),
                                        )
                                        .wrap(),
                                    );
                                    ui.add_space(2.0);
                                }
                            });
                    },
                );

                ui.add_space(6.0);
                let btn_row_h = 40.0;
                let (btn_row, _) = ui.allocate_exact_size(
                    Vec2::new(full_w, btn_row_h),
                    Sense::hover(),
                );
                let third = full_w / 3.0;
                let copy_rect = Rect::from_min_size(
                    btn_row.min,
                    Vec2::new(third, btn_row_h),
                );
                let clear_rect = Rect::from_min_size(
                    Pos2::new(btn_row.left() + third, btn_row.top()),
                    Vec2::new(third, btn_row_h),
                );
                let download_rect = Rect::from_min_size(
                    Pos2::new(btn_row.left() + third * 2.0, btn_row.top()),
                    Vec2::new(third, btn_row_h),
                );
                if w::button_in_rect(
                    ui,
                    copy_rect,
                    "btn_logs_copy",
                    "Копировать",
                    ButtonKind::Text,
                    12.0,
                    18,
                    true,
                    false,
                )
                .clicked()
                {
                    if filtered.is_empty() {
                        self.toast("Нет записей по фильтру");
                    } else {
                        let text = filtered
                            .iter()
                            .map(|e| e.to_display_line())
                            .collect::<Vec<_>>()
                            .join("\n");
                        ui.ctx().copy_text(text);
                        self.toast("Журнал скопирован");
                    }
                }
                if w::button_in_rect(
                    ui,
                    clear_rect,
                    "btn_logs_clear",
                    "Очистить",
                    ButtonKind::Text,
                    12.0,
                    18,
                    true,
                    false,
                )
                .clicked()
                {
                    self.modal = Modal::ClearLogConfirm;
                }
                if w::button_in_rect(
                    ui,
                    download_rect,
                    "btn_logs_download",
                    "Скачать",
                    ButtonKind::Text,
                    12.0,
                    18,
                    true,
                    false,
                )
                .clicked()
                {
                    self.export_logs();
                }
            });
    }

    pub(crate) fn render_domains(&mut self, ui: &mut Ui) {
        egui::Frame::new()
            .inner_margin(Margin {
                left: 18,
                right: 18,
                top: 12,
                bottom: 16,
            })
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                let width = ui.available_width();

                // Шапка
                let title_h = w::line_height(&theme::bold(22.0));
                let sub_font = theme::regular(12.0);
                let sub_text = "Белый список — обход DPI включён, чёрный — без обхода. По одному домену на строку.";
                let title_w = width - 44.0;
                let sub_h = w::measure_paragraph(ui, sub_text, sub_font.clone(), title_w);
                let header_h = (title_h + 2.0 + sub_h).max(56.0);
                let (header_rect, _) =
                    ui.allocate_exact_size(Vec2::new(width, header_h), Sense::hover());
                let back_rect =
                    Rect::from_min_size(header_rect.min, Vec2::new(44.0, header_rect.height()));
                let back_resp = ui.interact(
                    back_rect,
                    ui.make_persistent_id("domains_back"),
                    Sense::click(),
                );
                if back_resp.hovered() {
                    ui.painter().rect_filled(
                        back_rect.shrink2(Vec2::new(2.0, 4.0)),
                        CornerRadius::same(18),
                        Color32::from_rgba_unmultiplied(30, 142, 90, 18),
                    );
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                if back_resp.clicked() {
                    self.screen = Screen::Settings;
                }
                w::draw_back_icon(ui.painter(), back_rect.center(), theme::BRAND_GREEN);

                let title_x = back_rect.right();
                let y_offset = ((header_rect.height() - (title_h + 2.0 + sub_h)) * 0.5).max(0.0);
                let title_rect = Rect::from_min_size(
                    Pos2::new(title_x, header_rect.top() + y_offset),
                    Vec2::new(title_w, title_h),
                );
                w::text_in(
                    ui,
                    title_rect,
                    "Списки доменов",
                    theme::bold(22.0),
                    theme::TEXT_PRIMARY,
                    HAlign::Left,
                );
                let sub_rect = Rect::from_min_size(
                    Pos2::new(title_x, title_rect.bottom() + 2.0),
                    Vec2::new(title_w, sub_h),
                );
                let job = egui::text::LayoutJob::simple(
                    sub_text.to_owned(),
                    sub_font,
                    theme::TEXT_SECONDARY,
                    title_w,
                );
                let galley = ui.fonts(|f| f.layout_job(job));
                ui.painter().galley(sub_rect.min, galley, theme::TEXT_SECONDARY);
                ui.add_space(10.0);

                let hint_wl = "Домены, для которых применяется обход. Поддомены включаются автоматически. # — комментарий.";
                let hint_bl = "Домены, для которых desync не применяется. Приоритетнее белого списка.";
                let font_title = theme::bold(14.0);
                let font_hint = theme::regular(11.0);
                let h_title = w::line_height(&font_title);
                let h_hint_wl = w::measure_paragraph(ui, hint_wl, font_hint.clone(), width);
                let h_hint_bl = w::measure_paragraph(ui, hint_bl, font_hint.clone(), width);
                let h_count = w::line_height(&theme::regular(11.0));
                let fixed_other = 10.0
                    + h_title
                    + h_hint_wl
                    + 4.0
                    + h_count
                    + 2.0
                    + 8.0
                    + h_title
                    + h_hint_bl
                    + 4.0
                    + h_count
                    + 2.0
                    + 10.0
                    + 40.0;
                let area_h = ((ui.available_height() - fixed_other) * 0.5).max(90.0);

                // Белый список
                w::label_n(ui, "Белый список (обход DPI включён)", font_title.clone(), theme::TEXT_PRIMARY, HAlign::Left);
                w::paragraph(ui, hint_wl, font_hint.clone(), theme::TEXT_SECONDARY);
                ui.add_space(4.0);
                text_area(
                    ui,
                    "wl_edit",
                    &mut self.domains_whitelist,
                    area_h,
                );
                ui.add_space(2.0);
                let white_count = config::count_domains(&self.domains_whitelist);
                w::label_n(
                    ui,
                    &format!("В белом списке: {white_count}"),
                    theme::regular(11.0),
                    theme::TEXT_SECONDARY,
                    HAlign::Left,
                );

                // Чёрный список
                ui.add_space(8.0);
                w::label_n(ui, "Чёрный список (без обхода)", font_title, theme::TEXT_PRIMARY, HAlign::Left);
                w::paragraph(ui, hint_bl, font_hint, theme::TEXT_SECONDARY);
                ui.add_space(4.0);
                text_area(
                    ui,
                    "bl_edit",
                    &mut self.domains_blacklist,
                    area_h,
                );
                ui.add_space(2.0);
                let black_count = config::count_domains(&self.domains_blacklist);
                w::label_n(
                    ui,
                    &format!("В чёрном списке: {black_count}"),
                    theme::regular(11.0),
                    theme::TEXT_SECONDARY,
                    HAlign::Left,
                );

                ui.add_space(10.0);
                if w::filled_button(ui, "btn_domains_save", "Сохранить", 40.0, 14, true).clicked() {
                    self.save_domains();
                }
            });
    }

    pub(crate) fn render_modals(&mut self, ctx: &egui::Context) {
        let modal = self.modal.clone();
        if matches!(modal, Modal::None) {
            return;
        }
        let screen = ctx.screen_rect();
        let mut close = false;
        egui::Area::new(Id::new("modal_backdrop"))
            .order(egui::Order::Middle)
            .fixed_pos(screen.min)
            .show(ctx, |ui| {
                let (rect, response) =
                    ui.allocate_exact_size(screen.size(), Sense::click());
                ui.painter().rect_filled(
                    rect,
                    0.0,
                    Color32::from_black_alpha(96),
                );
                if response.clicked() {
                    close = true;
                }
            });
        if close {
            self.modal = Modal::None;
            return;
        }

        egui::Area::new(Id::new("modal_dialog"))
            .order(egui::Order::Foreground)
            .anchor(Align2::CENTER_CENTER, [0.0, 0.0])
            .show(ctx, |ui| {
                let dialog_width = match modal {
                    Modal::PresetPicker => 340.0,
                    Modal::Faq => 360.0,
                    _ => 312.314,
                };
                egui::Frame::new()
                    .fill(theme::CARD)
                    .corner_radius(CornerRadius::same(24))
                    .inner_margin(Margin::same(22))
                    .show(ui, |ui| {
                        ui.set_width(dialog_width);
                        match modal {
                            Modal::PresetPicker => self.modal_preset_picker(ui),
                            Modal::Faq => self.modal_faq(ui),
                            Modal::ClearLogConfirm => self.modal_clear_logs(ui),
                            Modal::AdminNeeded => self.modal_admin_needed(ui),
                            Modal::BackupImportConfirm(path) => {
                                self.modal_import_confirm(ui, &path)
                            }
                            Modal::None => {}
                        }
                    });
            });
    }

    fn modal_preset_picker(&mut self, ui: &mut Ui) {
        w::label_n(
            ui,
            "Пресет обхода",
            theme::medium(20.0),
            theme::TEXT_PRIMARY,
            HAlign::Left,
        );
        ui.add_space(8.0);
        let width = ui.available_width();
        let items: Vec<(String, String)> = {
            let mut v = vec![(
                "Авто (рекомендация автопилота)".to_string(),
                String::new(),
            )];
            for name in config::preset_names() {
                v.push((name.clone(), name));
            }
            v
        };
        ScrollArea::vertical()
            .id_salt("preset_picker_scroll")
            .max_height(430.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                ui.set_width(width);
                for (label, value) in items {
                    let (rect, response) =
                        ui.allocate_exact_size(Vec2::new(width, 46.0), Sense::click());
                    if response.hovered() {
                        ui.painter().rect_filled(
                            rect,
                            CornerRadius::same(8),
                            Color32::from_rgba_unmultiplied(30, 142, 90, 16),
                        );
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    let is_current = if value.is_empty() {
                        !self.settings.preset_manual
                    } else {
                        self.settings.preset_manual
                            && config::resolve_preset_name(&self.settings.preset) == value
                    };
                    w::text_in(
                        ui,
                        rect.shrink2(Vec2::new(12.0, 0.0)),
                        &label,
                        if is_current {
                            theme::medium(15.0)
                        } else {
                            theme::regular(15.0)
                        },
                        if is_current {
                            theme::BRAND_GREEN
                        } else {
                            theme::TEXT_PRIMARY
                        },
                        HAlign::Left,
                    );
                    if response.clicked() {
                        if value.is_empty() {
                            self.choose_preset("");
                        } else {
                            self.choose_preset(&value);
                        }
                    }
                }
            });
    }

    fn modal_faq(&mut self, ui: &mut Ui) {
        w::label_n(
            ui,
            "Что это за приложение",
            theme::medium(20.0),
            theme::TEXT_PRIMARY,
            HAlign::Left,
        );
        ui.add_space(10.0);
        let text = "Это не анониматор и не VPN-сервис.\n\n• IP-адрес не меняется: сайты, банки и сервисы видят ваш настоящий адрес и страну.\n• Трафик не идёт через чужие серверы: обход работает прямо на компьютере.\n• Приложение обходит DPI-блокировки провайдера (YouTube, Discord, Telegram и т. п.), но не запреты по IP или геолокации.\n• Telegram-прокси тоже локальный: он переупаковывает трафик в WebSocket и не скрывает IP.\n\nИгры Supercell (Clash of Clans, Clash Royale, Brawl Stars)\nДля них включается отдельный DNS dns.nullsproxy.com: он подменяет адрес игрового сервера на прокси Null's Proxy. Это единственное исключение: игровой трафик идёт через прокси Null's Team (Швейцария/Нидерланды), поэтому в бою возможен повышенный пинг. Игры должны оставаться внутри VPN — иначе DNS не применится.\n\nЧего приложение не делает: не меняет страну и IP, не обходит блокировки по IP, не защищает от слежки сайтов и не заменяет полноценный VPN.";
        ScrollArea::vertical()
            .id_salt("faq_scroll")
            .max_height(430.0)
            .auto_shrink([false, true])
            .show(ui, |ui| {
                w::paragraph(ui, text, theme::regular(14.0), theme::TEXT_PRIMARY);
            });
        ui.add_space(12.0);
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
        let btn_w = 96.0;
        let close_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        if small_text_button(ui, close_rect, "faq_close", "Закрыть", 14.0, true) {
            self.modal = Modal::None;
        }
    }

    fn modal_clear_logs(&mut self, ui: &mut Ui) {
        w::label_n(
            ui,
            "Очистить журнал?",
            theme::medium(20.0),
            theme::TEXT_PRIMARY,
            HAlign::Left,
        );
        ui.add_space(14.0);
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
        let btn_w = 96.0;
        let cancel_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w * 2.0 - 4.0, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        let ok_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        if small_text_button(ui, cancel_rect, "clear_cancel", "Отмена", 14.0, true) {
            self.modal = Modal::None;
        }
        if small_text_button(ui, ok_rect, "clear_ok", "Очистить", 14.0, true) {
            self.clear_logs_immediate();
            self.modal = Modal::None;
        }
    }

    fn modal_admin_needed(&mut self, ui: &mut Ui) {
        w::label_n(
            ui,
            "Нужны права администратора",
            theme::medium(20.0),
            theme::TEXT_PRIMARY,
            HAlign::Left,
        );
        ui.add_space(8.0);
        w::paragraph(
            ui,
            "VPN-режим (TUN) создаёт сетевой адаптер и меняет маршрут/DNS. На Windows запустите приложение от имени администратора; на macOS — через sudo. Либо включите режим только SOCKS5-прокси.",
            theme::regular(13.0),
            theme::TEXT_SECONDARY,
        );
        ui.add_space(12.0);
        #[cfg(windows)]
        {
            if w::filled_button(
                ui,
                "admin_relaunch",
                "Перезапустить от администратора",
                40.0,
                14,
                true,
            )
            .clicked()
            {
                self.try_relaunch_elevated();
            }
            ui.add_space(8.0);
        }
        if w::tonal_button(
            ui,
            "admin_proxy_only",
            "Запустить только SOCKS5-прокси",
            38.0,
            19,
            true,
        )
        .clicked()
        {
            self.apply_admin_choice_proxy();
        }
        ui.add_space(4.0);
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 36.0), Sense::hover());
        let btn_w = 90.0;
        let cancel_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        if small_text_button(ui, cancel_rect, "admin_cancel", "Отмена", 14.0, true) {
            self.modal = Modal::None;
        }
    }

    fn modal_import_confirm(&mut self, ui: &mut Ui, path: &std::path::Path) {
        w::label_n(
            ui,
            "Загрузить из файла",
            theme::medium(20.0),
            theme::TEXT_PRIMARY,
            HAlign::Left,
        );
        ui.add_space(10.0);
        w::paragraph(
            ui,
            "Заменить текущие настройки содержимым файла? Свои домены тоже будут заменены.",
            theme::regular(14.0),
            theme::TEXT_PRIMARY,
        );
        ui.add_space(14.0);
        let (row_rect, _) =
            ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), Sense::hover());
        let btn_w = 100.0;
        let cancel_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w * 2.0 - 4.0, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        let ok_rect = Rect::from_min_size(
            Pos2::new(row_rect.right() - btn_w, row_rect.top()),
            Vec2::new(btn_w, row_rect.height()),
        );
        if small_text_button(ui, cancel_rect, "import_cancel", "Отмена", 14.0, true) {
            self.modal = Modal::None;
        }
        if small_text_button(ui, ok_rect, "import_ok", "Загрузить", 14.0, true) {
            let path = path.to_path_buf();
            self.import_backup(path);
        }
    }
}

fn text_area(ui: &mut Ui, id_salt: &str, text: &mut String, height: f32) {
    let width = ui.available_width();
    let (outer_rect, _) = ui.allocate_exact_size(Vec2::new(width, height), Sense::hover());
    ui.painter().rect_filled(outer_rect, CornerRadius::same(4), theme::CARD);
    let inner = outer_rect.shrink(0.0);
    ui.scope_builder(egui::UiBuilder::new().max_rect(inner), |ui| {
        ScrollArea::vertical()
            .id_salt(id_salt)
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.set_width(width);
                ui.add(
                    TextEdit::multiline(text)
                        .frame(false)
                        .desired_width(f32::INFINITY)
                        .font(theme::mono(13.0))
                        .text_color(theme::TEXT_PRIMARY)
                        .margin(Margin::same(10))
                        .lock_focus(true),
                );
            });
    });
}
