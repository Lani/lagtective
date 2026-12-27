//! The page of the dialog with the version, the links and who made it.

use eframe::egui::{
    self, Align2, Color32, ColorImage, Pos2, Rect, Stroke, TextureHandle, TextureOptions, Ui, pos2,
    vec2,
};

use crate::brand;
use crate::dialog::{Go, buttons, heading};
use crate::motion::Motion;
use crate::theme::{self, Palette};
use crate::widgets::{Kind, Link, TextButton, label, text_on_baseline};

/// These addresses must not change, as older versions link to them.
const LINKS: [(&str, &str); 4] = [
    ("Website", "https://apps.lani78.com/lagtective/"),
    (
        "Release notes",
        "https://apps.lani78.com/lagtective/releases/",
    ),
    ("Source code", "https://github.com/Lani/lagtective"),
    (
        "Third-party licenses",
        "https://apps.lani78.com/lagtective/licenses/",
    ),
];
const LICENSE: &str = "https://www.gnu.org/licenses/agpl-3.0.html";
const CLAUDE: &str = "https://claude.ai";
const ORBIT_CULTURE: &str = "https://www.orbitculture.com";

const ICON: f32 = 64.0;

/// A piece of a line of text.
enum Part<'a> {
    Text(&'a str),
    /// With its tooltip and address.
    Link(&'a mut Link, &'a str, &'a str, &'a str),
    /// The horns, as a link.
    Horns(&'a mut Link),
}

pub struct Page {
    /// Opened by keyboard, so go on from its button.
    pub take_focus: bool,
    /// The app icon, and how many pixels wide it is.
    icon: Option<(usize, TextureHandle)>,
    links: [TextButton; 4],
    license: Link,
    claude: Link,
    horns: Link,
    back: TextButton,
}

impl Default for Page {
    fn default() -> Self {
        Self {
            take_focus: false,
            icon: None,
            links: std::array::from_fn(|_| TextButton::new(Kind::Link)),
            license: Link::default(),
            claude: Link::default(),
            horns: Link::default(),
            back: TextButton::default(),
        }
    }
}

impl Page {
    /// Returns where to go next, and the height it takes.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        palette: &Palette,
        motion: &Motion,
    ) -> (Option<Go>, f32) {
        let title = heading(ui, area, "About", palette);
        let middle = area.center().x;
        let mut y = title.bottom() + 8.0;
        self.draw_icon(ui, pos2(middle - ICON / 2.0, y));
        y += ICON + 10.0;

        let version = concat!("Version ", env!("CARGO_PKG_VERSION"));
        for (key, text, font, color, height) in [
            (
                "name",
                "Lagtective",
                theme::display(28.0),
                palette.ink,
                38.0,
            ),
            ("version", version, theme::text(14.0), palette.muted, 38.0),
        ] {
            let at = pos2(middle, y);
            label(ui, key, at, Align2::CENTER_TOP, text, font, color);
            y += height;
        }

        let size = vec2((area.width() - 8.0) / 2.0, 36.0);
        for (i, (name, url)) in LINKS.into_iter().enumerate() {
            let (column, row) = ((i % 2) as f32, (i / 2) as f32);
            let at = pos2(
                area.left() + column * (size.x + 8.0),
                y + row * (size.y + 8.0),
            );
            let place = Rect::from_min_size(at, size);
            if self.links[i]
                .show(ui, place, name, name, 1.0, palette, motion)
                .on_hover_text(url.trim_start_matches("https://"))
                .clicked()
            {
                ui.ctx().open_url(egui::OpenUrl::new_tab(url));
            }
        }
        y += 2.0 * size.y + 8.0 + 18.0;

        for text in [
            "Copyright © 2026 Niklas Lagergren",
            "Free software without any warranty. You may use,",
        ] {
            let font = theme::text(13.0);
            let at = pos2(middle, y);
            label(ui, text, at, Align2::CENTER_TOP, text, font, palette.muted);
            y += 19.0;
        }
        let license = "GNU AGPL 3.0";
        let parts = [
            Part::Text("share and change it under the "),
            Part::Link(
                &mut self.license,
                license,
                "GNU Affero General Public License, version 3",
                LICENSE,
            ),
            Part::Text("."),
        ];
        let baseline = y + 13.0 * theme::ASCENT;
        line(
            ui,
            pos2(middle, baseline),
            0.5,
            parts,
            false,
            palette,
            motion,
        );
        y += 19.0 + 18.0;

        let rule = Stroke::new(1.0, palette.hairline);
        ui.painter().hline(area.x_range(), y, rule);
        y += 16.0;
        let height = 18.0;
        let logo = brand::logo(ui.painter(), pos2(area.left(), y), height, palette);
        let id = ui.scope_id().with("logo");
        ui.interact(logo, id, egui::Sense::hover())
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, "Apps by Lani"));
        let parts = [
            Part::Text("Made with "),
            Part::Link(&mut self.claude, "Claude", "claude.ai", CLAUDE),
            Part::Text(" & "),
            Part::Horns(&mut self.horns),
        ];
        // On the baseline of the logo.
        let end = pos2(area.right(), y + height * 0.75);
        line(ui, end, 1.0, parts, true, palette, motion);
        y += height + 22.0;

        let place = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), 38.0));
        let text = "Back to settings";
        let [back] = buttons(ui, place, [text]);
        let response = self.back.show(ui, back, "back", text, 1.0, palette, motion);
        if std::mem::take(&mut self.take_focus) {
            response.request_focus();
        }
        // Enter does what the only button does, unless something has the focus.
        let enter = ui.memory(|m| m.focused().is_none())
            && ui.input(|input| input.key_pressed(egui::Key::Enter));
        let go = (response.clicked() || enter).then_some(Go::Back);
        (go, place.bottom() - area.top())
    }

    /// The icon in the size that needs the least scaling.
    fn draw_icon(&mut self, ui: &Ui, at: Pos2) {
        macro_rules! png {
            ($size:literal) => {
                include_bytes!(concat!(
                    "../../../packaging/linux/icons/hicolor/",
                    $size,
                    "/apps/com.lani78.Lagtective.png"
                ))
            };
        }
        const SIZES: [(usize, &[u8]); 3] = [
            (64, png!("64x64")),
            (128, png!("128x128")),
            (256, png!("256x256")),
        ];
        let scale = ui.pixels_per_point();
        let wanted = (ICON * scale).round() as usize;
        let (size, png) = SIZES
            .into_iter()
            .find(|(size, _)| *size >= wanted)
            .unwrap_or(SIZES[2]);
        if self.icon.as_ref().is_none_or(|(known, _)| *known != size) {
            let icon = eframe::icon_data::from_png_bytes(png).expect("the icon is a PNG");
            let image = ColorImage::from_rgba_unmultiplied([size, size], &icon.rgba);
            let texture = ui.ctx().load_texture("icon", image, TextureOptions::LINEAR);
            self.icon = Some((size, texture));
        }
        if let Some((_, texture)) = &self.icon {
            // On whole pixels, or it is blurred.
            let at = (at.to_vec2() * scale).round() / scale;
            let place = Rect::from_min_size(at.to_pos2(), vec2(ICON, ICON));
            let whole = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
            ui.painter()
                .image(texture.id(), place, whole, Color32::WHITE);
        }
    }
}

/// A line of muted text with links in it. `anchor` tells which part of it is
/// at `x`: 0 is its left end, and 1 the right one.
fn line<const N: usize>(
    ui: &Ui,
    at: Pos2,
    anchor: f32,
    parts: [Part; N],
    footer: bool,
    palette: &Palette,
    motion: &Motion,
) {
    const HORNS: f32 = 16.0;
    let font = theme::text(if footer { 13.5 } else { 13.0 });
    let width = |text: &str| {
        let text = text.to_owned();
        let galley = ui.painter().layout_no_wrap(text, font.clone(), palette.ink);
        galley.size().x
    };
    let widths = parts.each_ref().map(|part| match part {
        Part::Text(text) | Part::Link(_, text, ..) => width(text),
        Part::Horns(_) => HORNS,
    });
    let mut x = at.x - anchor * widths.iter().sum::<f32>();
    let (top, height) = (at.y - font.size * theme::ASCENT, font.size * 1.2);
    for (part, width) in parts.into_iter().zip(widths) {
        let place = Rect::from_min_size(pos2(x, top), vec2(width, height));
        let start = pos2(x, at.y);
        x += width;
        match part {
            Part::Text(text) => {
                text_on_baseline(ui.painter(), start, text, font.clone(), palette.muted);
            }
            Part::Link(link, text, hint, url) => {
                let color = link.show(ui, place, text, hint, url, palette, motion);
                text_on_baseline(ui.painter(), start, text, font.clone(), color);
                let under = Stroke::new(1.0, color.gamma_multiply(0.5));
                ui.painter().hline(place.x_range(), at.y + 2.5, under);
            }
            Part::Horns(link) => {
                let hint = "Orbit Culture";
                let color = link.show(ui, place, hint, hint, ORBIT_CULTURE, palette, motion);
                let middle = pos2(place.center().x, at.y - font.size * 0.36);
                brand::horns(ui.painter(), middle, HORNS, color);
            }
        }
    }
}
