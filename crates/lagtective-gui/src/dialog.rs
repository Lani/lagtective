//! The frame that all dialogs share: it dims the window, takes the keyboard,
//! and moves in and out. What is in it comes from the page that is open.

use eframe::egui::{
    self, Align2, Area, Id, Key, Modal, Modifiers, Order, Rect, ScrollArea, Sense, Stroke,
    StrokeKind, Ui, UiBuilder, UiKind, pos2, scroll_area::ScrollBarVisibility, vec2,
};

use crate::keys::State;
use crate::motion::{Motion, SNAPPY, Spring};
use crate::settings::Settings;
use crate::theme::{self, Palette};
use crate::widgets::{TextButton, label};
use crate::{about, settings};

const WIDTH: f32 = 440.0;
const PADDING: f32 = 20.0;
const RADIUS: f32 = 22.0;
/// Room that is left around it in a small window.
const AROUND: (f32, f32) = (20.0, 12.0);

/// What a page wants to happen.
pub enum Go {
    About,
    Back,
    Save(Settings),
}

#[derive(Clone, Copy, PartialEq)]
enum Which {
    Settings,
    About,
}

pub struct Dialogs {
    open: bool,
    /// Stays while it fades out.
    page: Which,
    settings: settings::Page,
    about: about::Page,
    /// From 0 to 1.
    shown: Spring,
    /// How far the contents have come after going to another page.
    turned: Spring,
    height: Spring,
    /// What has the focus in it.
    focused: Option<Id>,
    /// What gets the focus afterwards.
    focus: Option<Id>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Self {
            open: false,
            page: Which::Settings,
            settings: settings::Page::new(&Settings::default()),
            about: about::Page::default(),
            shown: Spring::new(0.0),
            turned: Spring::new(1.0),
            height: Spring::new(f64::NAN),
            focused: None,
            focus: None,
        }
    }
}

impl Dialogs {
    pub fn is_open(&self) -> bool {
        self.open
    }

    /// Whether the next keys are for a new shortcut.
    pub fn is_capturing(&self) -> bool {
        self.open && self.page == Which::Settings && self.settings.is_capturing()
    }

    /// Afterwards the focus returns to where it was, or else goes to `next`.
    pub fn open_settings(&mut self, ctx: &egui::Context, settings: &Settings, next: Option<Id>) {
        self.open = true;
        self.page = Which::Settings;
        self.settings = settings::Page::new(settings);
        self.turned.jump(1.0);
        self.height.jump(f64::NAN);
        self.focus = ctx.memory(|m| m.focused()).or(next);
        ctx.request_repaint();
    }

    fn close(&mut self, ctx: &egui::Context) {
        self.open = false;
        ctx.request_repaint();
    }

    fn turn_to(&mut self, ctx: &egui::Context, page: Which) {
        self.page = page;
        self.turned.restart(0.0);
        ctx.request_repaint();
    }

    /// Call this last, as it lies on top of the rest. Returns settings that
    /// were saved.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        shortcut: &State,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<Settings> {
        let shown = f64::from(u8::from(self.open));
        let shown = self.shown.toward(shown, motion, SNAPPY);
        if !self.open {
            // Not at once, as nothing behind it can have the focus while it is
            // open.
            if let Some(id) = self.focus.take() {
                ctx.memory_mut(|m| m.request_focus(id));
            }
            if shown <= 0.0 {
                return None;
            }
        }
        if self.open && self.page == Which::Settings {
            self.settings.capture(ctx);
        }
        let window = ctx.content_rect();
        // The first frame is invisible, and there to measure it.
        let measuring = self.height.pos.is_nan();
        let height = if measuring {
            WIDTH
        } else {
            self.height.step(motion, SNAPPY)
        };
        let size = vec2(
            WIDTH.min(window.width() - 2.0 * AROUND.0),
            height.min(window.height() - 2.0 * AROUND.1),
        );
        let rise = vec2(0.0, 12.0 * (1.0 - shown));
        let place = Rect::from_center_size(window.center() + rise, size);
        let name = match self.page {
            Which::Settings => "Settings",
            Which::About => "About Lagtective",
        };
        let id = Id::unique("dialog");
        let area = Area::new(id)
            .kind(UiKind::Modal)
            .accessible_name(name)
            .sense(Sense::hover())
            .order(Order::Foreground)
            .fixed_pos(place.min)
            .constrain(false)
            .fade_in(false);
        let dim = palette.dim.gamma_multiply(shown);
        if !self.open {
            // On its way out it is only a picture.
            area.interactable(false).show(ctx, |ui| {
                ui.painter().rect_filled(window, 0.0, dim);
                self.contents(ui, size, shown, shortcut, palette, motion)
            });
            return None;
        }
        let modal = Modal::new(id)
            .area(area)
            .frame(egui::Frame::NONE)
            .backdrop_color(dim)
            .show(ctx, |ui| {
                self.contents(ui, size, shown, shortcut, palette, motion)
            });

        if measuring {
            // Ready to type, once it is there. The key that opened it is not
            // meant for it.
            ctx.memory_mut(|m| m.request_focus(settings::Page::field_id(0)));
            ctx.request_repaint();
            return None;
        }
        let escape = ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        let go = modal.inner.or(escape.then_some(Go::Back));
        match (go, self.page) {
            (Some(Go::About), _) => {
                // With the keyboard, go on with the keyboard.
                self.about.take_focus = ctx.memory(|m| m.focused().is_some());
                self.turn_to(ctx, Which::About);
            }
            (Some(Go::Back), Which::About) => {
                self.turn_to(ctx, Which::Settings);
                if ctx.memory(|m| m.focused().is_some()) {
                    self.settings.take_focus = true;
                }
            }
            (Some(Go::Back), Which::Settings) => self.close(ctx),
            (Some(Go::Save(settings)), _) => {
                self.close(ctx);
                return Some(settings);
            }
            // Clicking beside it must not lose what was entered.
            (None, _)
                if modal.backdrop_response.clicked()
                    && !self.settings.is_changed()
                    && !self.settings.is_capturing() =>
            {
                self.close(ctx);
            }
            (None, _) => {}
        }
        None
    }

    fn contents(
        &mut self,
        ui: &mut Ui,
        size: egui::Vec2,
        shown: f32,
        shortcut: &State,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<Go> {
        ui.set_opacity(shown);
        let (card, _) = ui.allocate_exact_size(size, Sense::hover());
        let shadow = egui::Shadow {
            offset: [0, 6],
            blur: 28,
            spread: 0,
            color: palette.shadow,
        };
        ui.painter().add(shadow.as_shape(card, RADIUS));
        let border = Stroke::new(1.0, palette.hairline);
        ui.painter()
            .rect(card, RADIUS, palette.raised, border, StrokeKind::Inside);

        let turned = self.turned.toward(1.0, motion, SNAPPY);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(card));
        inside.set_opacity(shown * turned);
        // Only scrolls if the window is too low for it.
        let fits = self.height.target <= f64::from(size.y) + 0.5 || self.height.pos.is_nan();
        let bar = if fits {
            ScrollBarVisibility::AlwaysHidden
        } else {
            ScrollBarVisibility::VisibleWhenNeeded
        };
        inside.spacing_mut().scroll.bar_outer_margin = 5.0;
        let output = ScrollArea::vertical()
            .id_salt(("dialog", self.page == Which::About))
            .auto_shrink(false)
            .scroll_bar_visibility(bar)
            .show(&mut inside, |ui| {
                let area = Rect::from_min_size(
                    ui.max_rect().min + vec2(PADDING, PADDING),
                    vec2(size.x - 2.0 * PADDING, 0.0),
                );
                let (go, height) = match self.page {
                    Which::Settings => self.settings.show(ui, area, shortcut, palette, motion),
                    Which::About => self.about.show(ui, area, palette, motion),
                };
                ui.set_height(height + 2.0 * PADDING);
                // The Tab key must not lead to something out of sight.
                let focused = ui.memory(|m| m.focused());
                if focused != self.focused
                    && let Some(response) = focused.and_then(|id| ui.ctx().read_response(id))
                {
                    ui.scroll_to_rect(response.rect.expand(PADDING), None);
                }
                self.focused = focused;
                (go, height)
            });
        let (go, height) = output.inner;
        let height = f64::from(height + 2.0 * PADDING);
        if self.height.pos.is_nan() {
            self.height.jump(height);
        }
        self.height.target = height;
        go
    }
}

/// The title of a page. Returns the line it is on.
pub fn heading(ui: &Ui, area: Rect, title: &str, palette: &Palette) -> Rect {
    let line = Rect::from_min_size(area.min, vec2(area.width(), 30.0));
    let at = line.left_center();
    let font = theme::strong(17.0);
    label(
        ui,
        "title",
        at,
        Align2::LEFT_CENTER,
        title,
        font,
        palette.ink,
    );
    line
}

/// Places for the buttons at the right end of the last line.
pub fn buttons<const N: usize>(ui: &Ui, line: Rect, labels: [&str; N]) -> [Rect; N] {
    let mut right = line.right();
    let mut places = labels.map(|label| {
        let width = TextButton::width(ui, label).max(76.0);
        Rect::from_min_size(line.min, vec2(width, line.height()))
    });
    for place in places.iter_mut().rev() {
        *place = Rect::from_min_size(pos2(right - place.width(), line.top()), place.size());
        right = place.left() - 8.0;
    }
    places
}
