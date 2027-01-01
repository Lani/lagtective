//! Colours and type. Controls are monochrome on purpose: colour is reserved
//! for data, so anything coloured on screen says something about the network.

use std::sync::Arc;

use eframe::egui::epaint::text::{FontTweak, VariationCoords};
use eframe::egui::{
    self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Shadow, Stroke,
};
use lagtective_core::Steadiness;

use crate::session::Missing;

#[derive(Clone, Copy, PartialEq)]
pub struct Palette {
    pub ground: Color32,
    /// Panels and fields that sit above the ground.
    pub raised: Color32,
    /// Quiet control backgrounds and hovered rows.
    pub tonal: Color32,
    /// The movable part of a switch.
    pub thumb: Color32,
    pub hairline: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub shadow: Color32,
    /// Over the window while a dialog is open.
    pub dim: Color32,
    /// Latency colours, from fast to slow. See [`Palette::latency`].
    scale: [Color32; 4],
    /// A delay that is longer than usual: bars, and text about it.
    pub slow: Color32,
    pub slow_text: Color32,
    pub lost: Color32,
    /// Opacity of the area below the graph line.
    pub fill: f32,
}

const LIGHT: Palette = Palette {
    ground: Color32::from_rgb(0xF2, 0xF5, 0xF5),
    raised: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    tonal: Color32::from_rgb(0xE4, 0xE9, 0xEA),
    thumb: Color32::from_rgb(0xFF, 0xFF, 0xFF),
    hairline: Color32::from_rgb(0xDC, 0xE2, 0xE4),
    ink: Color32::from_rgb(0x0F, 0x18, 0x1B),
    muted: Color32::from_rgb(0x56, 0x64, 0x6A),
    shadow: Color32::from_rgba_premultiplied(2, 5, 6, 26),
    dim: Color32::from_rgba_premultiplied(4, 7, 8, 82),
    scale: [
        Color32::from_rgb(0x00, 0x8A, 0x83),
        Color32::from_rgb(0x6F, 0x8A, 0x12),
        Color32::from_rgb(0xBF, 0x74, 0x00),
        Color32::from_rgb(0xCF, 0x4A, 0x12),
    ],
    slow: Color32::from_rgb(0xDB, 0x6A, 0x00),
    slow_text: Color32::from_rgb(0xA8, 0x4B, 0x00),
    lost: Color32::from_rgb(0xC4, 0x1E, 0x4A),
    fill: 0.30,
};

const DARK: Palette = Palette {
    ground: Color32::from_rgb(0x0B, 0x10, 0x12),
    raised: Color32::from_rgb(0x14, 0x1B, 0x1E),
    tonal: Color32::from_rgb(0x22, 0x2B, 0x2F),
    thumb: Color32::from_rgb(0x3D, 0x4A, 0x50),
    hairline: Color32::from_rgb(0x22, 0x2B, 0x2F),
    ink: Color32::from_rgb(0xEC, 0xF3, 0xF4),
    muted: Color32::from_rgb(0x93, 0xA3, 0xA9),
    shadow: Color32::from_rgba_premultiplied(0, 0, 0, 90),
    dim: Color32::from_rgba_premultiplied(0, 0, 0, 120),
    scale: [
        Color32::from_rgb(0x41, 0xDF, 0xCF),
        Color32::from_rgb(0xC5, 0xDC, 0x55),
        Color32::from_rgb(0xFF, 0xB6, 0x3D),
        Color32::from_rgb(0xFF, 0x82, 0x4A),
    ],
    slow: Color32::from_rgb(0xFF, 0xA2, 0x3D),
    slow_text: Color32::from_rgb(0xFF, 0xA2, 0x3D),
    lost: Color32::from_rgb(0xFF, 0x5C, 0x83),
    fill: 0.42,
};

/// Latencies in ms at which `Palette::scale` colours apply.
const SCALE_MS: [f32; 4] = [30.0, 75.0, 140.0, 260.0];

impl Palette {
    /// For a dot beside a word that says the same, from good to bad.
    pub fn rating(&self, steadiness: Steadiness) -> Color32 {
        match steadiness {
            Steadiness::Steady => self.scale[0],
            Steadiness::Fairly => self.scale[2],
            Steadiness::Uneven => self.scale[3],
        }
    }

    /// `dark` runs from 0 (light) to 1 (dark), so switching theme can fade.
    pub fn new(dark: f32) -> Self {
        let mix = |a: Color32, b: Color32| a.lerp_to_gamma(b, dark);
        let (l, d) = (LIGHT, DARK);
        Self {
            ground: mix(l.ground, d.ground),
            raised: mix(l.raised, d.raised),
            tonal: mix(l.tonal, d.tonal),
            thumb: mix(l.thumb, d.thumb),
            hairline: mix(l.hairline, d.hairline),
            ink: mix(l.ink, d.ink),
            muted: mix(l.muted, d.muted),
            shadow: mix(l.shadow, d.shadow),
            dim: mix(l.dim, d.dim),
            scale: std::array::from_fn(|i| mix(l.scale[i], d.scale[i])),
            slow: mix(l.slow, d.slow),
            slow_text: mix(l.slow_text, d.slow_text),
            lost: mix(l.lost, d.lost),
            fill: egui::lerp(l.fill..=d.fill, dark),
        }
    }

    pub fn latency(&self, ms: f32) -> Color32 {
        for i in 1..SCALE_MS.len() {
            if ms < SCALE_MS[i] {
                let t = (ms - SCALE_MS[i - 1]) / (SCALE_MS[i] - SCALE_MS[i - 1]);
                return self.scale[i - 1].lerp_to_gamma(self.scale[i], t.clamp(0.0, 1.0));
            }
        }
        self.scale[3]
    }

    /// Only a loss is the network's doing, so only that stands out.
    pub fn missing(&self, missing: &Missing) -> Color32 {
        match missing {
            Missing::Lost(..) => self.lost,
            Missing::NotSent(_) => self.muted,
        }
    }

    /// Make egui's own parts (text field, tooltips, scroll bar) match.
    pub fn apply(&self, ctx: &egui::Context) {
        ctx.all_styles_mut(|style| {
            let v = &mut style.visuals;
            v.override_text_color = Some(self.ink);
            v.panel_fill = self.ground;
            v.window_fill = self.raised;
            v.window_stroke = Stroke::new(1.0, self.hairline);
            v.menu_corner_radius = CornerRadius::same(10);
            v.popup_shadow = Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: self.shadow,
            };
            v.selection.bg_fill = self.scale[0].gamma_multiply(0.35);
            v.selection.stroke = Stroke::new(1.0, self.ink);
            v.text_cursor.stroke = Stroke::new(2.0, self.ink);
            v.extreme_bg_color = Color32::TRANSPARENT;
            v.widgets.inactive.fg_stroke.color = self.muted;
            v.widgets.hovered.fg_stroke.color = self.muted;
            v.widgets.active.fg_stroke.color = self.ink;
            style.interaction.tooltip_delay = 0.4;
            style.spacing.scroll = egui::style::ScrollStyle::floating();
        });
    }
}

/// Distance from the top of a line of text to its baseline, per font size.
pub const ASCENT: f32 = 0.966;

pub fn text(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("strong".into()))
}

pub fn display(size: f32) -> FontId {
    FontId::new(size, FontFamily::Name("display".into()))
}

/// The name in the logo of Apps by Lani, or the words before it.
pub fn logo(size: f32, name: bool) -> FontId {
    let family = if name { "logo name" } else { "logo" };
    FontId::new(size, FontFamily::Name(family.into()))
}

/// Google Sans Flex, one variable font set in three voices, and those of the
/// logo. Its digits all have the same width, so numbers do not jitter as they
/// change.
pub fn install_fonts(ctx: &egui::Context) {
    static FONT: &[u8] = include_bytes!("../assets/GoogleSansFlex-tabular.ttf");
    let voice = |weight: f32, optical_size: f32, roundness: f32| {
        Arc::new(FontData::from_static(FONT).tweak(FontTweak {
            coords: VariationCoords::new([
                (b"wght", weight),
                (b"opsz", optical_size),
                (b"ROND", roundness),
            ]),
            ..Default::default()
        }))
    };
    let mut fonts = FontDefinitions::default();
    let fallback = fonts.families[&FontFamily::Proportional].clone();
    for (name, family, data) in [
        ("text", FontFamily::Proportional, voice(430.0, 14.0, 0.0)),
        (
            "strong",
            FontFamily::Name("strong".into()),
            voice(600.0, 14.0, 0.0),
        ),
        (
            "display",
            FontFamily::Name("display".into()),
            voice(520.0, 144.0, 100.0),
        ),
        (
            "logo",
            FontFamily::Name("logo".into()),
            voice(380.0, 24.0, 0.0),
        ),
        (
            "logo name",
            FontFamily::Name("logo name".into()),
            voice(520.0, 24.0, 0.0),
        ),
    ] {
        fonts.font_data.insert(name.to_owned(), data);
        let mut list = vec![name.to_owned()];
        list.extend(fallback.iter().cloned());
        fonts.families.insert(family, list);
    }
    ctx.set_fonts(fonts);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn contrast(a: Color32, b: Color32) -> f32 {
        let luminance = |c: Color32| {
            let c = egui::Rgba::from(c);
            0.2126 * c.r() + 0.7152 * c.g() + 0.0722 * c.b()
        };
        let (a, b) = (luminance(a) + 0.05, luminance(b) + 0.05);
        a.max(b) / a.min(b)
    }

    /// WCAG AA: 4.5 for text, 3 for graphics.
    #[test]
    fn colours_are_readable_in_both_themes() {
        for p in [LIGHT, DARK] {
            for surface in [p.ground, p.raised, p.tonal] {
                assert!(contrast(p.ink, surface) >= 7.0);
                assert!(contrast(p.muted, surface) >= 4.5);
            }
            assert!(contrast(p.lost, p.raised) >= 4.5);
            assert!(contrast(p.slow_text, p.ground) >= 4.5);
            assert!(contrast(p.slow, p.ground) >= 3.0);
            for c in p.scale {
                assert!(contrast(c, p.ground) >= 3.0, "{c:?}");
                assert!(contrast(c, p.raised) >= 3.0, "{c:?}");
            }
        }
    }
}
