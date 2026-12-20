use eframe::egui::{self, Color32, FontData, FontDefinitions, FontFamily, FontId, Visuals};
use std::sync::Arc;

pub const SURFACE: Color32 = Color32::from_rgb(244, 247, 243);
pub const CARD: Color32 = Color32::from_rgb(255, 255, 255);
pub const OUTLINE: Color32 = Color32::from_rgb(220, 229, 221);
pub const TEXT_PRIMARY: Color32 = Color32::from_rgb(20, 32, 26);
pub const TEXT_SECONDARY: Color32 = Color32::from_rgb(91, 107, 96);
pub const BRAND_GREEN: Color32 = Color32::from_rgb(30, 142, 90);
pub const BRAND_GREEN_CONTAINER: Color32 = Color32::from_rgb(214, 245, 227);
pub const BRAND_ON_CONTAINER: Color32 = Color32::from_rgb(6, 48, 31);
pub const STATE_ON: Color32 = Color32::from_rgb(30, 142, 90);
pub const STATE_OFF: Color32 = Color32::from_rgb(196, 61, 61);
pub const STATE_BUSY: Color32 = Color32::from_rgb(208, 138, 31);
pub const LOG_BG: Color32 = Color32::from_rgb(15, 23, 18);
pub const LOG_TEXT: Color32 = Color32::from_rgb(185, 246, 202);
pub const WHITE: Color32 = Color32::WHITE;
pub const SWITCH_OFF_TRACK: Color32 = Color32::from_rgb(224, 232, 225);

pub fn medium_family() -> FontFamily {
    FontFamily::Name(Arc::from("zapret_medium"))
}

pub fn bold_family() -> FontFamily {
    FontFamily::Name(Arc::from("zapret_bold"))
}

pub fn regular(px: f32) -> FontId {
    FontId::new(px, FontFamily::Proportional)
}

pub fn medium(px: f32) -> FontId {
    FontId::new(px, medium_family())
}

pub fn bold(px: f32) -> FontId {
    FontId::new(px, bold_family())
}

pub fn mono(px: f32) -> FontId {
    FontId::new(px, FontFamily::Monospace)
}

pub fn install(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert(
        "roboto_regular".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Roboto-Regular.ttf")).into(),
    );
    fonts.font_data.insert(
        "roboto_medium".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Roboto-Medium.ttf")).into(),
    );
    fonts.font_data.insert(
        "roboto_bold".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/Roboto-Bold.ttf")).into(),
    );
    fonts.font_data.insert(
        "roboto_mono".to_owned(),
        FontData::from_static(include_bytes!("../assets/fonts/RobotoMono-Regular.ttf")).into(),
    );

    // System fallback fonts for symbols (arrows) and CJK glyphs.
    let mut fallbacks: Vec<String> = Vec::new();
    #[cfg(target_os = "windows")]
    let system_fonts: &[(&str, &[&str])] = &[
        (
            "fallback_symbols",
            &[r"C:\Windows\Fonts\seguisym.ttf"],
        ),
        (
            "fallback_cjk",
            &[
                r"C:\Windows\Fonts\msyh.ttc",
                r"C:\Windows\Fonts\simhei.ttf",
            ],
        ),
    ];
    #[cfg(target_os = "macos")]
    let system_fonts: &[(&str, &[&str])] = &[
        (
            "fallback_symbols",
            &[
                "/System/Library/Fonts/Apple Symbols.ttf",
                "/System/Library/Fonts/Supplemental/Arial Unicode.ttf",
            ],
        ),
        (
            "fallback_cjk",
            &[
                "/System/Library/Fonts/PingFang.ttc",
                "/System/Library/Fonts/STHeiti Light.ttc",
            ],
        ),
    ];
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let system_fonts: &[(&str, &[&str])] = &[];
    for (name, paths) in system_fonts {
        for path in *paths {
            if let Ok(bytes) = std::fs::read(path) {
                fonts
                    .font_data
                    .insert((*name).to_owned(), FontData::from_owned(bytes).into());
                fallbacks.push((*name).to_owned());
                break;
            }
        }
    }

    let default_prop = fonts
        .families
        .get(&FontFamily::Proportional)
        .cloned()
        .unwrap_or_default();
    let default_mono = fonts
        .families
        .get(&FontFamily::Monospace)
        .cloned()
        .unwrap_or_default();

    let mut prop = vec!["roboto_regular".to_owned()];
    prop.extend(default_prop.iter().cloned());
    prop.extend(fallbacks.iter().cloned());
    fonts.families.insert(FontFamily::Proportional, prop.clone());

    let mut med = vec!["roboto_medium".to_owned()];
    med.extend(prop.iter().skip(1).cloned());
    fonts.families.insert(medium_family(), med);

    let mut bold_list = vec!["roboto_bold".to_owned()];
    bold_list.extend(prop.iter().skip(1).cloned());
    fonts.families.insert(bold_family(), bold_list);

    let mut mono = vec!["roboto_mono".to_owned()];
    mono.extend(default_mono);
    mono.extend(fallbacks);
    fonts.families.insert(FontFamily::Monospace, mono);

    ctx.set_fonts(fonts);

    let mut visuals = Visuals::light();
    visuals.panel_fill = SURFACE;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = CARD;
    visuals.faint_bg_color = SURFACE;
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.hyperlink_color = BRAND_GREEN;
    visuals.selection.bg_fill = BRAND_GREEN;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, WHITE);
    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.inactive.bg_fill = SURFACE;
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = BRAND_GREEN_CONTAINER;
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.active.bg_fill = BRAND_GREEN_CONTAINER;
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(0.0, 0.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    style.spacing.scroll.bar_width = 4.0;
    style.spacing.scroll.floating = false;
    style.interaction.selectable_labels = false;
    ctx.set_style(style);
}
