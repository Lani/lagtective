//! The few controls the app needs, drawn from scratch.

use eframe::egui::{
    self, Align2, Color32, CornerRadius, Id, Key, Modifiers, Painter, Pos2, Rect, Response, Role,
    Sense, Stroke, StrokeKind, TextEdit, Ui, WidgetInfo, pos2,
    text::{CCursor, CCursorRange, LayoutJob, TextWrapping},
    vec2,
};

use crate::icons;
use crate::motion::{Motion, SMOOTH, SNAPPY, Spring};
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

/// Text that is cut off at `width`.
pub fn text_within(
    painter: &Painter,
    pos: Pos2,
    text: &str,
    font: egui::FontId,
    color: Color32,
    width: f32,
) {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    let galley = painter.layout_job(job);
    painter.galley(pos, galley, color);
}

/// Text that screen readers and tests find as well. `key` tells it apart from
/// other text nearby.
pub fn label(
    ui: &Ui,
    key: &str,
    pos: Pos2,
    anchor: Align2,
    text: &str,
    font: egui::FontId,
    color: Color32,
) -> Rect {
    let rect = ui.painter().text(pos, anchor, text, font, color);
    let id = ui.scope_id().with(("label", key));
    ui.interact(rect, id, Sense::hover())
        .widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    rect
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
    pub fn step(&mut self, response: &Response, motion: &Motion) -> (f32, f32) {
        let on = |b: bool| f64::from(u8::from(b));
        let down = response.is_pointer_button_down_on();
        (
            self.hover.toward(on(response.hovered()), motion, 0.16),
            self.press.toward(on(down), motion, 0.12),
        )
    }
}

/// What a [`TextButton`] is for.
#[derive(Clone, Copy, Default, PartialEq)]
pub enum Kind {
    #[default]
    Quiet,
    /// The one that a dialog is about.
    Main,
    /// Opens a page in the browser.
    Link,
}

/// A button with a label, quiet unless it is the main one.
#[derive(Default)]
pub struct TextButton {
    touch: Touch,
    kind: Kind,
}

impl TextButton {
    pub fn new(kind: Kind) -> Self {
        let touch = Touch::default();
        Self { touch, kind }
    }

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
        let role = if self.kind == Kind::Link {
            Role::Link
        } else {
            Role::Button
        };
        response.widget_info(|| WidgetInfo::labeled(role, true, label));
        let (hover, press) = self.touch.step(&response, motion);
        let (fill, color) = if self.kind == Kind::Main {
            (palette.ink, palette.raised)
        } else {
            (palette.tonal, palette.ink)
        };
        let fill = fill.lerp_to_gamma(palette.muted, 0.12 * hover + 0.1 * press);
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(opacity);
        painter.rect_filled(rect.shrink(press), pill(rect.height()), fill);
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            theme::strong(13.0),
            color,
        );
        focus_ring(ui, &response, palette);
        response
    }
}

/// What was done with a [`Suggestion`].
#[derive(Clone, Copy, PartialEq)]
pub enum Picked {
    Chosen,
    Removed,
}

/// Hosts to start with. Those that were used before can be removed, with the
/// cross that appears when they are pointed at or have the focus.
pub struct Suggestion {
    /// Separated by a space.
    pub hosts: String,
    touch: Touch,
    cross: Spring,
    on_cross: Spring,
    /// From the middle of the row to its left end, to close a gap.
    place: Spring,
}

impl Suggestion {
    /// Width of the end that removes it.
    const CROSS: f32 = 24.0;

    pub fn new(hosts: &str) -> Self {
        Self {
            hosts: hosts.to_owned(),
            touch: Touch::default(),
            cross: Spring::new(0.0),
            on_cross: Spring::new(0.0),
            place: Spring::new(f64::NAN),
        }
    }

    /// Two hosts are easier to tell apart with more room between them.
    fn text(hosts: &str) -> String {
        hosts.replace(' ', "  ")
    }

    pub fn width(ui: &Ui, hosts: &str) -> f32 {
        TextButton::width(ui, &Self::text(hosts))
    }

    pub fn id(ui: &Ui, hosts: &str) -> Id {
        ui.scope_id().with(("suggestion", hosts))
    }

    /// `middle` is the middle of the row, and `left` how far from there this
    /// one belongs.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        middle: Pos2,
        left: f32,
        size: egui::Vec2,
        removable: bool,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<Picked> {
        if self.place.pos.is_nan() {
            self.place.jump(f64::from(left));
        }
        let left = self.place.toward(f64::from(left), motion, SNAPPY);
        let rect = Rect::from_min_size(middle + vec2(left, -size.y / 2.0), size);
        let response = ui
            .interact(rect, Self::id(ui, &self.hosts), Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand);
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &self.hosts));

        let mut picked = response.clicked().then_some(Picked::Chosen);
        let offered = removable && (response.contains_pointer() || response.has_focus());
        let mut on_cross = false;
        if offered {
            let end = rect.with_min_x(rect.right() - Self::CROSS);
            // Not for the Tab key, as the Delete key does the same.
            let cross = ui
                .interact(end, response.id.with("cross"), Sense::CLICK)
                .on_hover_cursor(egui::CursorIcon::PointingHand)
                .on_hover_text("Remove (Delete)");
            let label = format!("Remove {}", self.hosts);
            cross.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            on_cross = cross.hovered();
            let key = || ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Delete));
            if cross.clicked() || response.has_focus() && key() {
                picked = Some(Picked::Removed);
            }
        }
        let on = |b: bool| f64::from(u8::from(b));
        let cross = self.cross.toward(on(offered), motion, SNAPPY);
        let on_cross = self.on_cross.toward(on(on_cross), motion, 0.16);
        let (hover, press) = self.touch.step(&response, motion);
        let hover = hover.max(on_cross);

        let fill = palette
            .tonal
            .lerp_to_gamma(palette.muted, 0.12 * hover + 0.1 * press);
        let painter = ui.painter();
        painter.rect_filled(rect.shrink(press), pill(rect.height()), fill);
        // The text makes room for the cross, so that the size stays the same.
        painter.text(
            rect.center() - vec2(6.0 * cross, 0.0),
            Align2::CENTER_CENTER,
            Self::text(&self.hosts),
            theme::strong(13.0),
            palette.ink,
        );
        if cross > 0.01 {
            let color = palette.muted.lerp_to_gamma(palette.ink, on_cross);
            let at = pos2(rect.right() - 13.0, rect.center().y);
            icons::cross(painter, at, color.gamma_multiply(cross));
        }
        focus_ring(ui, &response, palette);
        picked
    }
}

/// A short text field with its unit, for a dialog.
pub struct Field {
    focused: bool,
    focus: Spring,
}

impl Default for Field {
    fn default() -> Self {
        Self {
            focused: false,
            focus: Spring::new(0.0),
        }
    }
}

impl Field {
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        id: Id,
        label: &str,
        unit: &str,
        text: &mut String,
        wrong: bool,
        palette: &Palette,
        motion: &Motion,
    ) -> Response {
        let focused = ui.memory(|m| m.has_focus(id));
        let focus = self
            .focus
            .toward(f64::from(u8::from(focused)), motion, SNAPPY);
        let border = palette.hairline.lerp_to_gamma(palette.ink, focus);
        let border = if wrong { palette.lost } else { border };
        let painter = ui.painter();
        painter.rect(
            rect,
            pill(rect.height()),
            palette.ground,
            Stroke::new(1.0 + 0.75 * focus, border),
            StrokeKind::Inside,
        );
        let unit = painter.text(
            rect.right_center() - vec2(14.0, 0.0),
            Align2::RIGHT_CENTER,
            unit,
            theme::text(13.0),
            palette.muted,
        );
        // Clicking anywhere in it is meant for the text.
        let around = ui
            .interact(rect, id.with("around"), Sense::CLICK)
            .on_hover_cursor(egui::CursorIcon::Text);
        let place = Rect::from_min_max(
            rect.min + vec2(14.0, 2.0),
            pos2(unit.left() - 5.0, rect.bottom() - 2.0),
        );
        let response = ui.put(
            place,
            TextEdit::singleline(text)
                .id(id)
                .font(theme::strong(14.0))
                .frame(egui::Frame::NONE)
                .align(Align2::RIGHT_CENTER)
                .desired_width(place.width()),
        );
        ui.ctx()
            .accesskit_node_builder(id, |node| node.set_label(label));
        let gained = response.has_focus() && !self.focused;
        self.focused = response.has_focus();
        let by_keyboard = gained && !ui.input(|i| i.pointer.any_down());
        if by_keyboard || around.clicked() {
            response.request_focus();
            // Ready to type another number.
            if let Some(mut state) = TextEdit::load_state(ui.ctx(), id) {
                let all = CCursorRange::two(CCursor::new(0), CCursor::new(text.chars().count()));
                state.cursor.set_char_range(Some(all));
                state.store(ui.ctx(), id);
            }
        }
        response
    }
}

/// A word in a line of text, or an icon, that opens a page in the browser.
#[derive(Default)]
pub struct Link {
    touch: Touch,
}

impl Link {
    /// Returns the colour to draw what is in `rect` with.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        label: &str,
        hint: &str,
        url: &str,
        palette: &Palette,
        motion: &Motion,
    ) -> Color32 {
        let id = ui.scope_id().with(("link", label));
        let response = ui
            .interact(rect.expand2(vec2(3.0, 5.0)), id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(hint);
        response.widget_info(|| WidgetInfo::labeled(Role::Link, true, label));
        let (hover, _) = self.touch.step(&response, motion);
        if response.clicked() {
            ui.ctx().open_url(egui::OpenUrl::new_tab(url));
        }
        focus_ring(ui, &response, palette);
        palette.muted.lerp_to_gamma(palette.ink, hover)
    }
}

/// What an [`IconButton`] lies on.
#[derive(Clone, Copy, PartialEq)]
pub enum Surface {
    /// Only shown when pointed at, for panel headers.
    Hover,
    /// Always filled, to match the controls next to it.
    Tonal,
    /// Raised with a shadow, to stand out from what it covers.
    Floating,
}

/// A round button that shows only an icon. It says what it does in a tooltip,
/// and to screen readers.
#[derive(Default)]
pub struct IconButton {
    touch: Touch,
    /// Shown faintly, and cannot be clicked.
    pub disabled: bool,
}

impl IconButton {
    pub const SIZE: f32 = 32.0;

    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        label: &str,
        surface: Surface,
        opacity: f32,
        palette: &Palette,
        motion: &Motion,
        icon: impl FnOnce(&Painter, Pos2, Color32),
    ) -> Response {
        // By place, as the label of a button can change.
        let id = ui.scope_id().with(("icon", rect.center().x as i32));
        let response = ui.interact(
            rect,
            id,
            if self.disabled {
                Sense::hover()
            } else {
                Sense::click()
            },
        );
        let response = if self.disabled {
            response
        } else {
            response.on_hover_cursor(egui::CursorIcon::PointingHand)
        };
        response.widget_info(|| WidgetInfo::labeled(Role::Button, !self.disabled, label));
        let (mut hover, press) = self.touch.step(&response, motion);
        let mut painter = ui.painter().clone();
        painter.multiply_opacity(opacity);
        let body = rect.shrink(press * 1.5);
        let radius = pill(rect.height());
        if self.disabled {
            hover = 0.0;
        }
        if surface == Surface::Floating {
            let shadow = egui::Shadow {
                offset: [0, 4],
                blur: 16,
                spread: 0,
                color: palette.shadow,
            };
            painter.add(shadow.as_shape(body, radius));
            let fill = palette
                .raised
                .lerp_to_gamma(palette.muted, 0.1 * hover + 0.08 * press);
            let border = Stroke::new(1.0, palette.hairline);
            painter.rect(body, radius, fill, border, StrokeKind::Inside);
        } else if surface == Surface::Tonal {
            let fill = palette
                .tonal
                .lerp_to_gamma(palette.muted, 0.12 * hover + 0.1 * press);
            painter.rect_filled(body, radius, fill);
        } else {
            let fill = palette
                .tonal
                .lerp_to_gamma(palette.muted, 0.1 * press)
                .gamma_multiply(hover);
            painter.rect_filled(body, radius, fill);
        }
        let color = match surface {
            Surface::Floating => palette.ink,
            _ => palette.muted.lerp_to_gamma(palette.ink, hover),
        };
        let faint = if self.disabled { 0.4 } else { 1.0 };
        icon(&painter, rect.center(), color.gamma_multiply(faint));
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

        icons::run(
            painter,
            pos2(rect.left() + 27.0, rect.center().y),
            content,
            t,
        );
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
    /// Text that means nothing by itself, and what it does.
    Named(&'static str, &'static str),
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
                Segment::Text(text) | Segment::Named(text, _) => {
                    painter.text(
                        rect.center(),
                        Align2::CENTER_CENTER,
                        text,
                        theme::strong(12.5),
                        color,
                    );
                    match segment {
                        Segment::Named(_, label) => label,
                        _ => text,
                    }
                }
                Segment::Icon(icon, label) => {
                    let draw = match icon {
                        Icon::System => icons::system,
                        Icon::Light => icons::light,
                        Icon::Dark => icons::dark,
                    };
                    draw(painter, rect.center(), color);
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
    /// Change the text at once, without rolling.
    pub fn set(&mut self, text: &str) {
        if self.text != text {
            self.text = text.to_owned();
            let slots = text.chars().rev().map(|c| Slot {
                new: c,
                old: ' ',
                turn: Spring::new(0.0),
                x: Spring::new(f64::NAN),
            });
            self.slots = slots.collect();
            self.end = None;
        }
    }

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
