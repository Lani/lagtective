//! The few controls the app needs, drawn from scratch.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Painter, Pos2, Rect, Response, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, epaint::PathShape, pos2, vec2,
};

use crate::motion::{Motion, SMOOTH, SNAPPY, Spring, lerp};
use crate::theme::{self, Palette};

/// Fully rounded ends for a shape of this height.
pub fn pill(height: f32) -> CornerRadius {
    CornerRadius::same((height / 2.0).round() as u8)
}

pub fn focus_ring(ui: &Ui, response: &Response, palette: &Palette) {
    if response.has_focus() {
        ui.painter().rect_stroke(
            response.rect.expand(2.0),
            pill(response.rect.height() + 4.0),
            Stroke::new(2.0, palette.ink),
            StrokeKind::Outside,
        );
    }
}

/// Text placed by its baseline, so that different sizes line up.
pub fn text_on_baseline(
    painter: &Painter,
    pos: Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
) -> Rect {
    let top = pos.y - font.size * theme::ASCENT;
    painter.text(pos2(pos.x, top), Align2::LEFT_TOP, text, font, color)
}

/// Hover and press feedback shared by all buttons.
pub struct Touch {
    hover: Spring,
    press: Spring,
}

impl Default for Touch {
    fn default() -> Self {
        Self {
            hover: Spring::new(0.0),
            press: Spring::new(0.0),
        }
    }
}

impl Touch {
    /// Returns how far the button is hovered and pressed, from 0 to 1.
    fn step(&mut self, response: &Response, motion: &Motion) -> (f32, f32) {
        let on = |b: bool| f64::from(u8::from(b));
        let down = response.is_pointer_button_down_on();
        (
            self.hover.toward(on(response.hovered()), motion, 0.16),
            self.press.toward(on(down), motion, 0.12),
        )
    }
}

/// A quiet text button.
#[derive(Default)]
pub struct TextButton {
    touch: Touch,
}

impl TextButton {
    pub fn width(ui: &Ui, label: &str) -> f32 {
        let galley =
            ui.painter()
                .layout_no_wrap(label.to_owned(), theme::strong(13.0), Color32::WHITE);
        galley.size().x + 28.0
    }

    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        id: &str,
        label: &str,
        opacity: f32,
        palette: &Palette,
        motion: &Motion,
    ) -> Response {
        let response = ui
            .interact(rect, ui.scope_id().with(id), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
        let (hover, press) = self.touch.step(&response, motion);
        let fill = palette
            .tonal
            .lerp_to_gamma(palette.muted, 0.12 * hover + 0.1 * press);
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(opacity);
        painter.rect_filled(rect.shrink(press), pill(rect.height()), fill);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::strong(13.0),
            palette.ink,
        );
        focus_ring(ui, &response, palette);
        response
    }
}

/// Start and Stop in one button whose icon morphs between the two.
pub struct RunButton {
    touch: Touch,
    running: Spring,
}

impl Default for RunButton {
    fn default() -> Self {
        Self {
            touch: Touch::default(),
            running: Spring::new(0.0),
        }
    }
}

impl RunButton {
    pub const WIDTH: f32 = 98.0;

    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        running: bool,
        palette: &Palette,
        motion: &Motion,
    ) -> Response {
        let label = if running { "Stop" } else { "Start" };
        let response = ui
            .interact(rect, ui.scope_id().with("run"), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));

        let (hover, press) = self.touch.step(&response, motion);
        let t = self
            .running
            .toward(f64::from(u8::from(running)), motion, SNAPPY);
        let fill = palette
            .ink
            .lerp_to_gamma(palette.tonal, t)
            .lerp_to_gamma(palette.muted, 0.14 * hover + 0.1 * press);
        let content = palette.raised.lerp_to_gamma(palette.ink, t);

        let painter = ui.painter();
        painter.rect_filled(rect.shrink(press * 1.5), pill(rect.height()), fill);

        // A triangle is a square with its two right corners pulled together.
        let c = pos2(rect.left() + 27.0, rect.center().y);
        let half = lerp(6.0, 5.0, t);
        let right = c.x + lerp(6.5, 5.0, t);
        let left = c.x - lerp(4.0, 5.0, t);
        painter.add(PathShape::convex_polygon(
            vec![
                pos2(left, c.y - half),
                pos2(right, c.y - half * t),
                pos2(right, c.y + half * t),
                pos2(left, c.y + half),
            ],
            content,
            Stroke::new(1.5, content),
        ));
        painter.text(
            pos2(rect.left() + 43.0, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            theme::strong(15.0),
            content,
        );
        focus_ring(ui, &response, palette);
        response
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    System,
    Light,
    Dark,
}

pub enum Segment {
    Text(&'static str),
    Icon(Icon, &'static str),
}

/// A choice between a few options, with a thumb that slides to the chosen one.
pub struct Segmented {
    thumb: Spring,
    visible: Spring,
}

impl Default for Segmented {
    fn default() -> Self {
        Self {
            thumb: Spring::new(f64::NAN),
            visible: Spring::new(1.0),
        }
    }
}

impl Segmented {
    /// Returns the index of the option that was clicked.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        id: &str,
        segments: &[Segment],
        selected: Option<usize>,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<usize> {
        let painter = ui.painter();
        painter.rect_filled(rect, pill(rect.height()), palette.tonal);
        let inner = rect.shrink(3.0);
        let width = inner.width() / segments.len() as f32;
        let cell = |i: f32| {
            Rect::from_min_size(
                inner.min + vec2(i * width, 0.0),
                vec2(width, inner.height()),
            )
        };

        if let Some(i) = selected {
            if self.thumb.pos.is_nan() {
                self.thumb.jump(i as f64);
            }
            self.thumb.target = i as f64;
        }
        if !self.thumb.pos.is_nan() {
            let at = self.thumb.step(motion, SNAPPY);
            let shown = f64::from(u8::from(selected.is_some()));
            let opacity = self.visible.toward(shown, motion, SNAPPY);
            let thumb = cell(at);
            let shadow = egui::Shadow {
                offset: [0, 1],
                blur: 4,
                spread: 0,
                color: palette.shadow.gamma_multiply(opacity),
            };
            painter.add(shadow.as_shape(thumb, pill(thumb.height())));
            let fill = palette.thumb.gamma_multiply(opacity);
            painter.rect_filled(thumb, pill(thumb.height()), fill);
        }

        let mut clicked = None;
        for (i, segment) in segments.iter().enumerate() {
            let rect = cell(i as f32);
            let mut response = ui
                .interact(rect, ui.scope_id().with((id, i)), Sense::click())
                .on_hover_cursor(egui::CursorIcon::PointingHand);
            let on = selected == Some(i);
            let color = if on || response.hovered() {
                palette.ink
            } else {
                palette.muted
            };
            let label = match segment {
                Segment::Text(label) => {
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        label,
                        theme::strong(12.5),
                        color,
                    );
                    label
                }
                Segment::Icon(icon, label) => {
                    draw_icon(painter, *icon, rect.center(), color);
                    response = response.on_hover_text(*label);
                    label
                }
            };
            response.widget_info(|| {
                WidgetInfo::selected(Role::RadioButton, true, on, label.to_string())
            });
            focus_ring(ui, &response, palette);
            if response.clicked() {
                clicked = Some(i);
            }
        }
        clicked
    }
}

fn draw_icon(painter: &Painter, icon: Icon, c: Pos2, color: Color32) {
    let stroke = Stroke::new(1.5, color);
    match icon {
        Icon::System => {
            let screen = Rect::from_center_size(c - vec2(0.0, 1.5), vec2(14.0, 9.5));
            painter.rect_stroke(screen, 2.0, stroke, StrokeKind::Middle);
            painter.hline(c.x - 3.5..=c.x + 3.5, c.y + 6.5, stroke);
        }
        Icon::Light => {
            painter.circle_stroke(c, 3.25, stroke);
            for i in 0..8 {
                let direction = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([c + direction * 5.75, c + direction * 7.5], stroke);
            }
        }
        Icon::Dark => {
            // Two circles overlap; the moon is what the second leaves of the
            // first. The angles are where they cross.
            let arc = |center: Pos2, radius: f32, from: f32, to: f32| {
                let points = (0..=24).map(|i| {
                    let angle = lerp(from, to, i as f32 / 24.0).to_radians();
                    center + egui::Vec2::angled(angle) * radius
                });
                painter.line(points.collect(), stroke);
            };
            let c = c + vec2(-0.5, 0.5);
            arc(c, 6.5, 4.3, 265.7);
            arc(c + vec2(3.6, -3.6), 5.0, 54.8, 215.2);
            // Round off the two tips.
            for angle in [4.3f32, 265.7] {
                let tip = c + egui::Vec2::angled(angle.to_radians()) * 6.5;
                painter.circle_filled(tip, 0.75, color);
            }
        }
    }
}

/// Large text where only the characters that change move: up when the value
/// rises, down when it falls.
#[derive(Default)]
pub struct RollingText {
    text: String,
    /// From right to left, so that digits keep their place value.
    slots: Vec<Slot>,
    end: Option<Spring>,
}

struct Slot {
    new: char,
    old: char,
    turn: Spring,
    x: Spring,
}

impl RollingText {
    /// Paint with the left end of the baseline at `pos`. Returns the right edge.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        painter: &Painter,
        pos: Pos2,
        text: &str,
        rising: bool,
        size: f32,
        color: Color32,
        motion: &Motion,
    ) -> f32 {
        let font = theme::display(size);
        let width = |c: char| painter.fonts_mut(|f| f.glyph_width(&font, c)) * 0.92;

        if self.text != text {
            self.text = text.to_owned();
            let count = text.chars().count();
            self.slots.truncate(count);
            for (i, c) in text.chars().rev().enumerate() {
                let direction = if rising { 1.0 } else { -1.0 };
                match self.slots.get_mut(i) {
                    Some(slot) if slot.new == c => {}
                    Some(slot) => {
                        slot.old = slot.new;
                        slot.new = c;
                        slot.turn = Spring {
                            pos: direction,
                            vel: 0.0,
                            target: 0.0,
                        };
                    }
                    None => self.slots.push(Slot {
                        new: c,
                        old: ' ',
                        turn: Spring {
                            pos: direction,
                            vel: 0.0,
                            target: 0.0,
                        },
                        x: Spring::new(f64::NAN),
                    }),
                }
            }
        }

        let mut x = 0.0;
        for slot in self.slots.iter_mut().rev() {
            if slot.x.pos.is_nan() {
                slot.x.jump(f64::from(x));
            }
            let at = slot.x.toward(f64::from(x), motion, SNAPPY);
            let turn = slot.turn.step(motion, 0.3);
            let travel = size * 0.42;
            let draw = |c: char, shift: f32, opacity: f32| {
                if opacity > 0.01 {
                    let pos = pos2(pos.x + at, pos.y + shift);
                    let mut utf8 = [0; 4];
                    let color = color.gamma_multiply(opacity);
                    text_on_baseline(painter, pos, c.encode_utf8(&mut utf8), font.clone(), color);
                }
            };
            let progress = 1.0 - turn.abs();
            draw(slot.new, turn * travel, progress * progress);
            draw(
                slot.old,
                (turn - turn.signum()) * travel,
                turn.abs() * turn.abs(),
            );
            x += width(slot.new);
        }
        let end = self.end.get_or_insert(Spring::new(f64::from(x)));
        pos.x + end.toward(f64::from(x), motion, SMOOTH)
    }
}
