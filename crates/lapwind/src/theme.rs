//! The design's look: colours, fonts and text styles. Sizes are the design's CSS pixels, which
//! egui treats as points, so the app scales with the system's display setting as the design does.

use std::sync::Arc;

use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, RichText, Stroke, TextStyle,
    epaint::text::{FontTweak, VariationCoords},
};
use lapwind_core::fan::Mode;

// Surfaces, darkest first.
pub const BG: Color32 = Color32::from_rgb(0x07, 0x09, 0x0D);
pub const PANEL: Color32 = Color32::from_rgb(0x0B, 0x0E, 0x14);
pub const CARD: Color32 = Color32::from_rgb(0x10, 0x14, 0x1B);
pub const RAISED: Color32 = Color32::from_rgb(0x1A, 0x20, 0x29);
pub const HOVER: Color32 = Color32::from_rgb(0x16, 0x1C, 0x25);
pub const BORDER: Color32 = Color32::from_rgb(0x1F, 0x27, 0x33);
pub const BORDER_STRONG: Color32 = Color32::from_rgb(0x2A, 0x34, 0x42);
pub const DASHED: Color32 = Color32::from_rgb(0x5B, 0x66, 0x76);

// Text, brightest first.
pub const TEXT: Color32 = Color32::from_rgb(0xE8, 0xED, 0xF4);
pub const TEXT_SOFT: Color32 = Color32::from_rgb(0xC3, 0xCC, 0xD8);
pub const TEXT_2: Color32 = Color32::from_rgb(0xAE, 0xB8, 0xC6);
pub const MUTED: Color32 = Color32::from_rgb(0x8C, 0x97, 0xA8);
/// Labels of disabled controls: dimmer than muted text, but still readable.
pub const DISABLED: Color32 = Color32::from_rgb(0x6B, 0x76, 0x86);

// Accents.
pub const CYAN: Color32 = Color32::from_rgb(0x22, 0xD3, 0xEE);
pub const CYAN_HOVER: Color32 = Color32::from_rgb(0x67, 0xE8, 0xF9);
/// Selected chips and cards.
pub const CYAN_DIM: Color32 = Color32::from_rgb(0x0E, 0x2A, 0x33);
/// The selected navigation item.
pub const NAV_ON: Color32 = Color32::from_rgb(0x12, 0x30, 0x3A);
/// Text on a cyan fill.
pub const ON_CYAN: Color32 = Color32::from_rgb(0x06, 0x23, 0x2A);
pub const ORANGE: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x3D);
pub const ORANGE_DIM: Color32 = Color32::from_rgb(0x2A, 0x1A, 0x0E);
pub const ORANGE_SOFT: Color32 = Color32::from_rgb(0xFF, 0xB2, 0x7A);
pub const RED: Color32 = Color32::from_rgb(0xFF, 0x4D, 0x5E);
pub const RED_DIM: Color32 = Color32::from_rgb(0x1A, 0x0F, 0x13);
pub const RED_TEXT: Color32 = Color32::from_rgb(0xFF, 0x8A, 0x95);
pub const RED_LABEL: Color32 = Color32::from_rgb(0xFF, 0x6B, 0x78);

/// The CPU's colour in graphs and labels; the GPU's is orange.
pub const CPU: Color32 = CYAN;
pub const GPU: Color32 = ORANGE;

pub fn mode_colour(mode: Mode) -> Color32 {
    match mode {
        Mode::Quiet => CYAN,
        Mode::Gaming => ORANGE,
        Mode::Turbo => RED,
    }
}

/// A colour with an alpha, as the design's `#RRGGBBAA`.
pub fn alpha(c: Color32, a: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(c.r(), c.g(), c.b(), a)
}

/// Font families: Inter for text in three weights, Chakra Petch for headings and numbers.
pub fn text_font(size: f32) -> FontId {
    FontId::new(size, FontFamily::Proportional)
}
pub fn semibold(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("semibold".into()))
}
/// Chakra Petch bold: page titles, mode names, big numbers.
pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}
/// Chakra Petch semibold: card titles.
pub fn display_semi(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display-semi".into()))
}

/// The design's page title (30 px, capitals, spaced).
pub fn h1(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).font(display(30.0)).extra_letter_spacing(1.2).color(TEXT)
}

/// A card title (17 px, capitals, spaced).
pub fn h2(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).font(display_semi(17.0)).extra_letter_spacing(1.0).color(TEXT)
}

/// A small label in capitals, as above a reading.
pub fn caps(text: &str) -> RichText {
    RichText::new(text.to_uppercase()).font(text_font(12.0)).extra_letter_spacing(1.0).color(MUTED)
}

pub fn body(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).font(text_font(14.0)).color(TEXT)
}

pub fn muted(text: impl Into<String>) -> RichText {
    RichText::new(text.into()).font(text_font(14.0)).color(MUTED)
}

pub fn small(text: impl Into<String>, colour: Color32) -> RichText {
    RichText::new(text.into()).font(text_font(13.0)).color(colour)
}

pub fn tiny(text: impl Into<String>, colour: Color32) -> RichText {
    RichText::new(text.into()).font(text_font(12.0)).color(colour)
}

fn fonts() -> FontDefinitions {
    let mut fonts = FontDefinitions::default();
    let inter: &'static [u8] = include_bytes!("../fonts/Inter-Variable.ttf");
    let weight = |w: f32| {
        Arc::new(FontData::from_static(inter).tweak(FontTweak {
            coords: VariationCoords::new([("wght", w), ("opsz", 14.0)]),
            ..FontTweak::default()
        }))
    };
    fonts.font_data.insert("inter".into(), weight(400.0));
    fonts.font_data.insert("inter-600".into(), weight(600.0));
    fonts.font_data.insert(
        "chakra-600".into(),
        Arc::new(FontData::from_static(include_bytes!("../fonts/ChakraPetch-SemiBold.ttf"))),
    );
    fonts.font_data.insert(
        "chakra-700".into(),
        Arc::new(FontData::from_static(include_bytes!("../fonts/ChakraPetch-Bold.ttf"))),
    );
    // egui's own fonts stay behind each family, for any symbol the design fonts lack.
    let fallback = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    let family = |first: &str| {
        let mut list = vec![first.to_string()];
        list.extend(fallback.iter().cloned());
        list
    };
    fonts.families.insert(FontFamily::Proportional, family("inter"));
    for (name, first) in
        [("semibold", "inter-600"), ("display", "chakra-700"), ("display-semi", "chakra-600")]
    {
        fonts.families.insert(FontFamily::Name(name.into()), family(first));
    }
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    let mut style = (*ctx.global_style()).clone();
    style.text_styles = [
        (TextStyle::Heading, display(30.0)),
        (TextStyle::Body, text_font(14.0)),
        (TextStyle::Button, text_font(14.0)),
        (TextStyle::Small, text_font(12.0)),
        (TextStyle::Monospace, FontId::new(13.0, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(10.0, 10.0);
    style.spacing.button_padding = egui::vec2(14.0, 8.0);
    style.spacing.interact_size.y = 36.0;
    style.spacing.scroll.floating = true;
    style.interaction.selectable_labels = false;

    let v = &mut style.visuals;
    *v = egui::Visuals::dark();
    v.panel_fill = BG;
    v.window_fill = CARD;
    v.extreme_bg_color = PANEL;
    v.faint_bg_color = CARD;
    v.override_text_color = Some(TEXT);
    v.hyperlink_color = CYAN;
    v.selection.bg_fill = CYAN_DIM;
    v.selection.stroke = Stroke::new(1.0, CYAN);
    v.window_stroke = Stroke::new(1.0, BORDER_STRONG);
    v.window_corner_radius = CornerRadius::same(10);
    v.menu_corner_radius = CornerRadius::same(8);
    let radius = CornerRadius::same(6);
    for w in [
        &mut v.widgets.noninteractive,
        &mut v.widgets.inactive,
        &mut v.widgets.hovered,
        &mut v.widgets.active,
        &mut v.widgets.open,
    ] {
        w.corner_radius = radius;
    }
    // Text boxes and drop-downs, as the design's inputs: dark fill, strong border.
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, BORDER);
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0, TEXT_2);
    v.widgets.inactive.bg_fill = PANEL;
    v.widgets.inactive.weak_bg_fill = PANEL;
    v.widgets.inactive.bg_stroke = Stroke::new(1.0, BORDER_STRONG);
    v.widgets.inactive.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.hovered.bg_fill = HOVER;
    v.widgets.hovered.weak_bg_fill = HOVER;
    v.widgets.hovered.bg_stroke = Stroke::new(1.0, DASHED);
    v.widgets.hovered.fg_stroke = Stroke::new(1.0, TEXT);
    v.widgets.active.bg_fill = CYAN_DIM;
    v.widgets.active.weak_bg_fill = CYAN_DIM;
    v.widgets.active.bg_stroke = Stroke::new(1.0, CYAN);
    v.widgets.open.bg_stroke = Stroke::new(1.0, CYAN);
    ctx.set_global_style(style);
}

/// A temperature, or a dash if unknown.
pub fn temp(c: Option<u8>) -> String {
    c.map_or_else(|| "--".into(), |c| format!("{c} °C"))
}

/// Thousands with a comma, as in the design ("2,140 rpm").
pub fn thousands(n: u32) -> String {
    let s = n.to_string();
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(ch);
    }
    out
}

/// The 32 x 32 app icon: a cyan fan on a dark tile, drawn here so no image file is needed.
pub fn icon_rgba() -> (Vec<u8>, u32, u32) {
    const N: u32 = 32;
    let mut px = Vec::with_capacity((N * N * 4) as usize);
    let c = (N as f32 - 1.0) / 2.0;
    for y in 0..N {
        for x in 0..N {
            let (dx, dy) = (x as f32 - c, y as f32 - c);
            let r = (dx * dx + dy * dy).sqrt();
            let a = dy.atan2(dx);
            // Three swept blades and a hub.
            let blade = ((a / std::f32::consts::TAU * 3.0 + r * 0.035).rem_euclid(1.0)) < 0.38;
            let rgba = if r <= 3.2 || (blade && (4.0..=14.5).contains(&r)) {
                [0x22, 0xD3, 0xEE, 0xFF]
            } else if r <= 15.5 {
                [0x10, 0x14, 0x1B, 0xFF]
            } else {
                [0, 0, 0, 0]
            };
            px.extend_from_slice(&rgba);
        }
    }
    (px, N, N)
}
