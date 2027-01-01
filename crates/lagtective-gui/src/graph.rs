//! The live latency graph.

use std::time::Duration;

use eframe::egui::{
    self, Align2, CursorIcon, Mesh, Painter, Pos2, Rect, Role, Sense, Shape, Stroke, StrokeKind,
    Ui, WidgetInfo, epaint::PathStroke, pos2, vec2,
};

use crate::bars::Bars;
use crate::icons;
use crate::motion::{Motion, SMOOTH, SNAPPY, Spring, lerp, smoothstep};
use crate::session::{Phase, Sample, Session, format_ms};
use crate::stretches::spikes;
use crate::theme::{self, Palette};
use crate::widgets::{IconButton, Segment, Segmented, Surface, TextButton, focus_ring, pill};

/// Spans offered as presets, in seconds.
const SPANS: [f64; 3] = [60.0, 600.0, 3600.0];
const SPAN_LIMITS: (f64, f64) = (15.0, 86_400.0);

/// Room for the scale on the left, "now" on the right, the controls at the
/// top and the clock at the bottom.
const LEFT: f32 = 66.0;
const RIGHT: f32 = 30.0;
const TOP: f32 = 54.0;
const BOTTOM: f32 = 40.0;

/// What was asked for with a button here.
#[derive(Clone, Copy, PartialEq)]
pub enum Ask {
    Mark,
    GameMode,
}

/// A button that is only an icon if there is no room for text.
#[derive(Default)]
struct Asking {
    text: TextButton,
    icon: IconButton,
}

pub struct Graph {
    /// The time at the right edge while live. Runs with the clock, and glides
    /// to a halt when pinging stops.
    clock: Spring,
    /// How far back in time the user panned, in seconds.
    back: Spring,
    /// Natural logarithm of the visible seconds, so zooming feels even.
    zoom: Spring,
    /// Latency at the top of the graph, in ms.
    top: Spring,
    grid: Grid,
    /// How far the line has grown towards the newest sample.
    head: Spring,
    /// The echo that spreads from the newest reply.
    echo: Spring,
    cursor: Option<(Spring, Spring)>,
    spans: Segmented,
    previous: IconButton,
    next: IconButton,
    live: IconButton,
    live_shown: Spring,
    pub bars: Bars,
    mark: Asking,
    game: Asking,
    /// Taken by whoever does it.
    pub asked: Option<Ask>,
    /// The keys that mark lag, to tell about them.
    pub shortcut: String,
    /// The mark that is pointed at.
    pub over_mark: Option<usize>,
    /// The moment that was clicked or gone to. It stays until released, and
    /// holds the view meanwhile.
    pin: Option<f64>,
    /// After a key moved the pin, the pointer counts once it moves again.
    ignore_pointer: bool,
    /// Times at the left and right edge.
    in_view: (f64, f64),
    /// The times of all spikes, losses and marks, and what they were found in.
    spikes: (Option<(u64, usize, usize)>, Vec<f64>),
}

struct Grid {
    step: f64,
    previous: f64,
    fade: Spring,
}

impl Default for Graph {
    fn default() -> Self {
        Self {
            clock: Spring::new(0.0),
            back: Spring::new(0.0),
            zoom: Spring::new(SPANS[0].ln()),
            top: Spring::new(20.0),
            grid: Grid {
                step: 5.0,
                previous: 5.0,
                fade: Spring::new(1.0),
            },
            head: Spring::new(1.0),
            echo: Spring::new(1.0),
            cursor: None,
            spans: Segmented::default(),
            previous: IconButton::default(),
            next: IconButton::default(),
            live: IconButton::default(),
            live_shown: Spring::new(0.0),
            bars: Bars::default(),
            mark: Asking::default(),
            game: Asking::default(),
            asked: None,
            shortcut: String::new(),
            over_mark: None,
            pin: None,
            ignore_pointer: false,
            in_view: (0.0, 0.0),
            spikes: (None, Vec::new()),
        }
    }
}

/// Maps time and latency to the screen.
#[derive(Clone, Copy)]
pub struct View {
    pub plot: Rect,
    /// Time at the right edge of the plot.
    pub end: f64,
    /// Points per second.
    pub scale: f64,
    /// Points between two pings.
    per_ping: f32,
    /// Latency at the top of the plot.
    top: f32,
}

impl View {
    pub fn x(&self, time: f64) -> f32 {
        self.plot.right() - ((self.end - time) * self.scale) as f32
    }

    fn y(&self, ms: f32) -> f32 {
        self.plot.bottom() - ms / self.top * self.plot.height()
    }

    pub fn time(&self, x: f32) -> f64 {
        self.end - f64::from(self.plot.right() - x) / self.scale
    }

    /// Things fade out as they approach the scale on the left.
    pub fn edge(&self, x: f32) -> f32 {
        smoothstep(self.plot.left() - 12.0, self.plot.left() + 36.0, x)
    }
}

impl Graph {
    /// A new session starts at the live end but keeps the chosen span.
    pub fn restart(&mut self) {
        let zoom = self.zoom;
        *self = Self::default();
        self.zoom = zoom;
    }

    /// Zoom out if the pings are so far apart that hardly any would be in view.
    pub fn make_room(&mut self, interval: Duration) {
        let least = 10.0 * interval.as_secs_f64();
        if self.zoom.target.exp() < least * 0.999 {
            let (min, max) = SPAN_LIMITS;
            let span = SPANS.into_iter().find(|span| *span >= least);
            self.zoom.jump(span.unwrap_or(least).clamp(min, max).ln());
        }
    }

    /// Fit all of a session that is over, as far as zooming out goes.
    pub fn show_all(&mut self, session: &Session) {
        let tracks = || session.tracks.iter();
        let firsts = tracks().filter_map(|t| t.samples.first());
        let first = firsts.map(|s| s.sent).reduce(f64::min).unwrap_or(0.0);
        let lasts = tracks().filter_map(|t| t.samples.last());
        let last = lasts.map(|s| s.sent).reduce(f64::max).unwrap_or(0.0);
        let (min, max) = SPAN_LIMITS;
        let span = ((last - first) * 1.03).clamp(min, max);
        self.clock.jump(last);
        self.zoom.jump(span.ln());
        self.bars.open_now();
    }

    /// The samples of a session that are in view.
    pub fn visible(&self, session: &Session) -> std::ops::Range<usize> {
        let (from, to) = self.in_view;
        let from = session.samples.partition_point(|s| s.sent < from);
        from..session.samples.partition_point(|s| s.sent <= to)
    }

    /// Times at the left and right edge.
    pub fn in_view(&self) -> (f64, f64) {
        self.in_view
    }

    pub fn pinned(&self) -> Option<f64> {
        self.pin
    }

    /// Whether it shows something else than what is live.
    pub fn is_away(&self) -> bool {
        self.pin.is_some() || self.back.target > 0.0
    }

    pub fn go_live(&mut self) {
        self.pin = None;
        self.back.target = 0.0;
        self.ignore_pointer = true;
    }

    /// Let go of the pinned moment, but stay there.
    pub fn unpin(&mut self) {
        self.pin = None;
    }

    /// The mark that is pinned.
    pub fn pinned_mark(&self, session: &Session) -> Option<usize> {
        let time = self.pin?;
        session.marks.iter().position(|mark| mark.at == time)
    }

    /// Pin a mark, or let go of it if it is.
    pub fn toggle_mark(&mut self, session: &Session, index: usize) {
        if self.pinned_mark(session) == Some(index) {
            self.pin = None;
        } else if let Some(mark) = session.marks.get(index) {
            self.go_to(mark.at);
        }
    }

    /// Pin a moment, and bring it into view if it is not.
    fn go_to(&mut self, time: f64) {
        self.pin = Some(time);
        self.ignore_pointer = true;
        let span = self.zoom.target.exp();
        let age = self.clock.pos - self.back.target - time;
        if !(span * 0.02..=span * 0.95).contains(&age) {
            self.back.target = (self.clock.pos - time - span / 2.0).max(0.0);
        }
    }

    /// Pin the ping before or after the pinned one.
    pub fn step(&mut self, session: &Session, forward: bool) {
        let samples = &session.samples;
        let at = self.pin.and_then(|time| session.index_at(time));
        let to = match at {
            None if forward => None,
            None => self.visible(session).last(),
            Some(i) if forward => Some(i + 1),
            Some(i) => i.checked_sub(1),
        };
        if let Some(sample) = to.and_then(|i| samples.get(i)) {
            self.go_to(sample.sent);
        }
    }

    /// The time of the nearest spike, loss or mark before or after the pinned
    /// moment, or else the edge of the view.
    fn spike(&mut self, session: &Session, forward: bool) -> Option<f64> {
        let version = Some(session.version());
        if self.spikes.0 != version {
            let samples = &session.samples;
            let found = spikes(samples, 0..samples.len());
            let times = found.iter().map(|spike| samples[spike.peak].sent);
            let mut times: Vec<_> = times.chain(session.marks.iter().map(|m| m.at)).collect();
            times.sort_by(f64::total_cmp);
            self.spikes = (version, times);
        }
        let from = self.pin.unwrap_or(self.in_view.1);
        let mut times = self.spikes.1.iter().copied();
        if forward {
            times.find(|time| *time > from + 1e-6)
        } else {
            times.rfind(|time| *time < from - 1e-6)
        }
    }

    pub fn jump(&mut self, session: &Session, forward: bool) {
        if let Some(time) = self.spike(session, forward) {
            self.go_to(time);
        }
    }

    /// `highlight` is the sample pointed at in the log. Returns the one
    /// pointed at here.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session: &Session,
        arrived: usize,
        highlight: Option<usize>,
        highlight_mark: Option<usize>,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<usize> {
        let own = rect.height() - TOP - BOTTOM;
        let room = self.bars.room(ui, session, rect.width(), own, motion);
        let plot = Rect::from_min_max(
            rect.min + vec2(room.left.max(LEFT), TOP),
            rect.max - vec2(room.right.max(RIGHT), BOTTOM + room.height),
        );
        let samples = &session.samples;
        if arrived > 0 {
            self.head.restart(0.0);
            self.echo.restart(0.0);
        }

        let response = ui.interact(rect, ui.scope_id().with("graph"), Sense::click_and_drag());
        response.widget_info(|| {
            let label = match session.stats.avg() {
                Some(avg) => format!(
                    "Latency graph, average {} ms, {:.1}% lost",
                    format_ms(avg.as_secs_f32() * 1000.0),
                    session.stats.loss_percent()
                ),
                None => "Latency graph, no replies".to_owned(),
            };
            WidgetInfo::labeled(Role::Image, true, label)
        });

        let previous_clock = self.clock.pos;
        self.run_clock(session, motion);
        if self.is_away() {
            // Stay on the same stretch of history while time goes on.
            let passed = self.clock.pos - previous_clock;
            self.back.pos += passed;
            self.back.target += passed;
        }
        self.navigate(ui, &response, plot, samples);
        let back = f64::from(self.back.step(motion, SMOOTH));
        let span = f64::from(self.zoom.step(motion, SMOOTH)).exp();

        let mut view = View {
            plot,
            end: self.clock.pos - back,
            scale: f64::from(plot.width()) / span,
            per_ping: (f64::from(plot.width()) / span * session.interval.as_secs_f64()) as f32,
            top: 0.0,
        };
        let from = samples.partition_point(|s| s.sent < view.time(rect.left()));
        let to = samples.partition_point(|s| s.sent <= view.time(rect.right()));
        // Include a neighbour on each side, so the line runs off the edges.
        let range = from.saturating_sub(1)..(to + 1).min(samples.len());
        self.scale_to(&samples[range.clone()], motion);
        view.top = self.top.pos as f32;
        self.in_view = (view.time(plot.left()), view.end);

        let painter = ui.painter_at(rect);
        // The lines of the rows end at the plot, to leave room for the values.
        let right = plot.right() + RIGHT * (1.0 - room.open);
        self.draw_scale(&painter, view, right, palette);
        let below = Rect::from_min_max(pos2(rect.left(), plot.bottom() + BOTTOM), rect.max);
        draw_clock(&painter, view, session, span, palette);

        let head = self.head.toward(1.0, motion, 0.3);
        let echo = self.echo.toward(1.0, motion, 0.55);
        // While looking back there are newer pings. They run off the window, or
        // stop where the values of the rows begin.
        let edge = lerp(rect.right(), plot.right(), room.open);
        let inside = painter.with_clip_rect(rect.with_max_x(edge));
        draw_losses(&inside, view, samples, range.clone(), head, palette);
        let tip = draw_line(&inside, view, samples, range.clone(), head, palette);
        if let Some(sent) = session.in_flight().filter(|t| view.x(*t) <= edge + 1.0) {
            draw_waiting(&painter, view, sent, session.now(), palette);
        }
        if let Some((tip, ms)) = tip.filter(|(tip, _)| tip.x <= edge + 1.0) {
            let color = palette.latency(ms);
            if session.phase == Phase::Running && !motion.reduced {
                let ring = Stroke::new(1.5, color.gamma_multiply(0.6 * (1.0 - echo)));
                painter.circle_stroke(tip, lerp(4.0, 20.0, echo), ring);
            }
            painter.circle_filled(tip, 7.0, palette.ground);
            painter.circle_filled(tip, 4.5, color);
        }

        self.flags(ui, &painter, view, session, highlight_mark, palette);

        let hovered = response
            .hover_pos()
            .filter(|p| p.y > plot.top() - 6.0 && !response.dragged())
            // The names and the values of the rows are not about a moment.
            .filter(|p| p.y < below.top() || p.x > plot.left() - 6.0)
            .filter(|p| p.x < plot.right() + RIGHT)
            .and_then(|p| nearest(samples, range, view, p.x))
            .filter(|i| view.x(samples[*i].sent) <= plot.right() + 1.0);
        if ui.input(|i| i.pointer.delta() != egui::Vec2::ZERO || i.pointer.any_pressed()) {
            self.ignore_pointer = false;
        }
        let hovered = hovered.filter(|_| !self.ignore_pointer);
        if response.clicked()
            && let Some(sample) = hovered.and_then(|i| samples.get(i))
        {
            let again = self.pin.is_some_and(|time| time == sample.sent);
            self.pin = (!again).then_some(sample.sent);
        }
        let pinned = self.pin.and_then(|time| session.index_at(time));
        let pointed = hovered.or(highlight).or(pinned);
        let time = pointed.and_then(|i| samples.get(i)).map(|s| s.sent);
        let time = time.filter(|t| (plot.left()..=plot.right() + 1.0).contains(&view.x(*t)));
        self.bars
            .show(ui, below, &room, view, session, time, palette, motion);
        // The large number tells about the pinned moment already.
        let with_label = hovered.or(highlight).is_some();
        let bottom = below.top() + room.height - 16.0;
        self.draw_cursor(
            &painter, view, session, pointed, with_label, bottom, palette, motion,
        );
        self.controls(ui, rect, session, palette, motion);

        if session.is_active() && !motion.reduced {
            keep_moving(ui, session, view.scale);
        }
        hovered
    }

    /// The marks, as flags on poles.
    fn flags(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        view: View,
        session: &Session,
        highlight: Option<usize>,
        palette: &Palette,
    ) {
        self.over_mark = None;
        let pinned = self.pinned_mark(session);
        let first = session.marks.partition_point(|m| m.at < self.in_view.0);
        let mut clicked = None;
        for (i, mark) in session.marks.iter().enumerate().skip(first) {
            let x = view.x(mark.at);
            if x > view.plot.right() + RIGHT {
                break;
            }
            // The pole is at the moment, and the cloth beside it.
            let c = pos2(x + 4.0, view.plot.top() + 6.5);
            let place = Rect::from_center_size(c, vec2(20.0, 24.0));
            let id = ui.scope_id().with(("mark", i));
            let response = ui
                .interact(place, id, Sense::click())
                .on_hover_cursor(CursorIcon::PointingHand);
            let label = format!("Lag marked at {}", session.time_of_mark(mark));
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            if response.hovered() {
                self.over_mark = Some(i);
            }
            if response.clicked() {
                clicked = Some(i);
            }
            let lit = response.hovered() || pinned == Some(i) || highlight == Some(i);
            let color = if lit { palette.ink } else { palette.muted };
            let color = color.gamma_multiply(view.edge(x));
            let line = Stroke::new(1.0, color.gamma_multiply(0.45));
            painter.vline(x, view.plot.top() + 13.0..=view.plot.bottom(), line);
            icons::flag(painter, c, color);
            focus_ring(ui, &response, palette);
        }
        if let Some(i) = clicked {
            self.toggle_mark(session, i);
        }
    }

    fn run_clock(&mut self, session: &Session, motion: &Motion) {
        if session.is_active() {
            let now = if motion.reduced {
                // Move once per probe instead of continuously.
                let last = session.samples.last().map(|s| s.sent);
                session.in_flight().or(last).unwrap_or(0.0)
            } else {
                session.now()
            };
            // The target lies a little ahead: that is where it rolls to a stop.
            self.clock = Spring {
                pos: now,
                vel: 1.0,
                target: now + 0.12,
            };
        } else {
            self.clock.step(motion, 0.6);
        }
    }

    fn navigate(&mut self, ui: &Ui, response: &egui::Response, plot: Rect, samples: &[Sample]) {
        let span = self.zoom.pos.exp();
        let seconds_per_point = span / f64::from(plot.width());
        let oldest = samples.first().map_or(0.0, |s| s.sent);
        // The oldest sample can be brought to the middle, not further.
        let limit = (self.clock.pos - oldest - span * 0.5).max(0.0);

        if response.dragged() {
            ui.set_cursor_icon(CursorIcon::Grabbing);
            let delta = f64::from(response.drag_delta().x) * seconds_per_point;
            // Past either end it follows the hand only partly.
            let outside = self.back.pos < 0.0 || self.back.pos > limit;
            self.back
                .jump(self.back.pos + if outside { delta * 0.35 } else { delta });
        }
        if response.drag_stopped() {
            let velocity = f64::from(ui.input(|i| i.pointer.velocity().x)) * seconds_per_point;
            self.back.vel = velocity;
            self.back.target = self.back.pos + velocity * 0.2;
        }
        if response.hovered() {
            let (scroll, pinch) = ui.input(|i| (i.smooth_scroll_delta(), i.zoom_delta()));
            if scroll.x != 0.0 {
                let delta = f64::from(scroll.x) * seconds_per_point;
                self.back.jump(self.back.pos + delta);
            }
            let zoom = f64::from(pinch).ln() + f64::from(scroll.y) * 0.004;
            if zoom != 0.0 {
                let (min, max) = SPAN_LIMITS;
                self.zoom.target = (self.zoom.target - zoom).clamp(min.ln(), max.ln());
            }
        }
        if !response.dragged() {
            self.back.target = self.back.target.clamp(0.0, limit);
            // Close enough to now means now.
            if self.back.target < span * 0.02 && self.pin.is_none() {
                self.back.target = 0.0;
            }
        }
    }

    /// Fit the vertical scale to what is visible.
    fn scale_to(&mut self, visible: &[Sample], motion: &Motion) {
        let max = visible
            .iter()
            .filter_map(|s| s.result.as_ref().ok())
            .fold(0.0f32, |a, b| a.max(*b));
        if max > 0.0 {
            let want = f64::from(max) * 1.15;
            let step = nice_step(want / 3.6);
            let top = (want / step).ceil() * step;
            if step != self.grid.step {
                self.grid.previous = self.grid.step;
                self.grid.step = step;
                self.grid.fade.restart(0.0);
            }
            self.top.target = top;
        }
        self.top.step(motion, SMOOTH);
        self.grid.fade.toward(1.0, motion, SMOOTH);
    }

    fn draw_scale(&self, painter: &Painter, view: View, right: f32, palette: &Palette) {
        let fade = self.grid.fade.pos as f32;
        let lines = |step: f64, opacity: f32| {
            if opacity < 0.01 {
                return;
            }
            for i in 0.. {
                let ms = step * f64::from(i);
                let y = view.y(ms as f32);
                if y < view.plot.top() - 1.0 || i > 40 {
                    break;
                }
                // Lines leave softly at the top while the scale changes.
                let opacity =
                    opacity * smoothstep(view.plot.top() - 2.0, view.plot.top() + 4.0, y + 4.0);
                let line = Stroke::new(1.0, palette.hairline.gamma_multiply(opacity));
                painter.hline(view.plot.left()..=right, y, line);
                let label = if i == 0 {
                    "0".to_owned()
                } else {
                    // Undo the noise of adding up decimal steps.
                    format!("{} ms", (ms * 1000.0).round() / 1000.0)
                };
                painter.text(
                    pos2(view.plot.left() - 12.0, y),
                    Align2::RIGHT_CENTER,
                    label,
                    theme::text(12.0),
                    palette.muted.gamma_multiply(opacity),
                );
            }
        };
        if self.grid.previous != self.grid.step {
            lines(self.grid.previous, 1.0 - fade);
            lines(self.grid.step, fade);
        } else {
            lines(self.grid.step, 1.0);
        }
    }

    /// A line through the graph and the rows below it, down to `bottom`.
    #[expect(clippy::too_many_arguments)]
    fn draw_cursor(
        &mut self,
        painter: &Painter,
        view: View,
        session: &Session,
        index: Option<usize>,
        with_label: bool,
        bottom: f32,
        palette: &Palette,
        motion: &Motion,
    ) {
        let Some((index, sample)) = index.and_then(|i| Some((i, session.samples.get(i)?))) else {
            self.cursor = None;
            return;
        };
        let x = view.x(sample.sent);
        if x < view.plot.left() || x > view.plot.right() + 1.0 {
            self.cursor = None;
            return;
        }
        let y = match &sample.result {
            Ok(ms) => view.y(*ms),
            Err(_) => view.plot.bottom(),
        };
        // Slide between samples in time, so scrolling does not add a lag.
        let (at, height) = self
            .cursor
            .get_or_insert((Spring::new(index as f64), Spring::new(f64::from(y))));
        let at = f64::from(at.toward(index as f64, motion, 0.1));
        let y = height.toward(f64::from(y), motion, 0.1);
        let time_at = |i: usize| session.samples.get(i).map_or(sample.sent, |s| s.sent);
        let (a, b) = (time_at(at.floor() as usize), time_at(at.ceil() as usize));
        let x = view.x(a + (b - a) * at.fract());

        let line = Stroke::new(1.0, palette.ink.gamma_multiply(0.55));
        painter.vline(x, view.plot.top()..=view.plot.bottom(), line);
        let rows = view.plot.bottom() + BOTTOM;
        if bottom > rows {
            painter.vline(x, rows..=bottom, line);
        }
        if self.pin.is_some_and(|time| time == sample.sent) {
            painter.circle_filled(pos2(x, view.plot.top() - 4.0), 4.0, palette.ink);
        }
        let (value, color) = match &sample.result {
            Ok(ms) => (format!("{} ms", format_ms(*ms)), palette.latency(*ms)),
            Err(missing) => (missing.detail(), palette.missing(missing)),
        };
        painter.circle_filled(pos2(x, y), 7.0, palette.ground);
        painter.circle_filled(pos2(x, y), 5.0, color);
        if !with_label {
            return;
        }

        let time = session.time_of(sample);
        let value = painter.layout_no_wrap(value, theme::strong(14.0), palette.ink);
        let time = painter.layout_no_wrap(time, theme::text(12.5), palette.muted);
        let size = vec2(value.size().x + time.size().x + 38.0, 32.0);
        let bounds = painter.clip_rect().shrink(8.0);
        let left =
            (x - size.x / 2.0).clamp(bounds.left(), (bounds.right() - size.x).max(bounds.left()));
        let above = y - 16.0 - size.y;
        let top = if above > view.plot.top() - 20.0 {
            above
        } else {
            y + 16.0
        };
        let label = Rect::from_min_size(pos2(left, top), size);
        let shadow = egui::Shadow {
            offset: [0, 4],
            blur: 16,
            spread: 0,
            color: palette.shadow,
        };
        painter.add(shadow.as_shape(label, pill(size.y)));
        painter.rect(
            label,
            pill(size.y),
            palette.raised,
            Stroke::new(1.0, palette.hairline),
            StrokeKind::Inside,
        );
        let middle = label.center().y;
        let place = |x: f32, galley: &egui::Galley| pos2(x, middle - galley.size().y / 2.0);
        let time_x = label.right() - 14.0 - time.size().x;
        painter.galley(place(label.left() + 14.0, &value), value, palette.ink);
        painter.galley(place(time_x, &time), time, palette.muted);
    }

    fn controls(
        &mut self,
        ui: &Ui,
        rect: Rect,
        session: &Session,
        palette: &Palette,
        motion: &Motion,
    ) {
        let size = vec2(196.0, 32.0);
        let spans = Rect::from_min_size(pos2(rect.right() - size.x - 20.0, rect.top() + 6.0), size);
        let selected = SPANS
            .iter()
            .position(|s| (s.ln() - self.zoom.target).abs() < 1e-3);
        let segments = [
            Segment::Text("1 min"),
            Segment::Text("10 min"),
            Segment::Text("1 hour"),
        ];
        if let Some(i) = self
            .spans
            .show(ui, spans, "span", &segments, selected, palette, motion)
        {
            self.zoom.target = SPANS[i].ln();
        }

        // From right to left, so that nothing moves when the last one fades in.
        let button = |place: f32| {
            let right = spans.left() - 8.0 - place * (IconButton::SIZE + 4.0);
            Rect::from_min_max(
                pos2(right - IconButton::SIZE, spans.top()),
                pos2(right, spans.bottom()),
            )
        };
        let mut jump = None;
        for forward in [true, false] {
            let there = self.spike(session, forward).is_some();
            let (state, place, label, none, key) = if forward {
                let none = "Nothing later";
                (&mut self.next, 0.0, "Next spike", none, "Shift+Right")
            } else {
                let none = "Nothing earlier";
                (
                    &mut self.previous,
                    1.0,
                    "Previous spike",
                    none,
                    "Shift+Left",
                )
            };
            state.disabled = !there;
            let hint = if there {
                format!("{label}, loss or mark ({key})")
            } else {
                none.to_owned()
            };
            if state
                .show(
                    ui,
                    button(place),
                    label,
                    Surface::Tonal,
                    1.0,
                    palette,
                    motion,
                    |painter, c, color| icons::spike(painter, c, color, forward),
                )
                .on_hover_text(hint)
                .clicked()
            {
                jump = Some(forward);
            }
        }
        if let Some(forward) = jump {
            self.jump(session, forward);
        }

        if session.phase == Phase::Running {
            let marking = format!(
                "Mark this moment, also in other programs ({})",
                self.shortcut
            );
            let playing = "Close this window and go on in the background (Ctrl+G)".to_owned();
            // Nothing to go on with yet.
            let ready = !session.samples.is_empty();
            let wide = rect.width() >= 580.0;
            let mut left = rect.left() + if wide { 20.0 } else { 14.0 };
            for (ask, label, hint, ready) in [
                (Ask::Mark, "Mark lag", marking, true),
                (Ask::GameMode, "Game mode", playing, ready),
            ] {
                let state = match ask {
                    Ask::Mark => &mut self.mark,
                    Ask::GameMode => &mut self.game,
                };
                let width = if wide {
                    TextButton::width(ui, label)
                } else {
                    IconButton::SIZE
                };
                let place = Rect::from_min_size(pos2(left, spans.top()), vec2(width, size.y));
                left = place.right() + if wide { 6.0 } else { 4.0 };
                let response = if wide {
                    let id = label;
                    state.text.show(ui, place, id, label, 1.0, palette, motion)
                } else {
                    let on = Surface::Tonal;
                    let icon = &mut state.icon;
                    icon.show(
                        ui,
                        place,
                        label,
                        on,
                        1.0,
                        palette,
                        motion,
                        |painter, c, color| match ask {
                            Ask::Mark => icons::flag(painter, c, color),
                            Ask::GameMode => icons::gamepad(painter, c, color),
                        },
                    )
                };
                if response.on_hover_text(hint).clicked() && ready {
                    self.asked = Some(ask);
                }
            }
        }

        let shown = f64::from(u8::from(self.is_away()));
        let shown = self.live_shown.toward(shown, motion, SNAPPY);
        if shown > 0.01 {
            let active = session.is_active();
            let label = if active {
                "Back to live"
            } else {
                "Back to end"
            };
            let echo = if motion.reduced {
                1.0
            } else {
                self.echo.pos as f32
            };
            let clicked = self
                .live
                .show(
                    ui,
                    button(2.0),
                    label,
                    Surface::Tonal,
                    shown,
                    palette,
                    motion,
                    |painter, c, color| {
                        if active {
                            icons::live(painter, c, color, echo);
                        } else {
                            icons::end(painter, c, color);
                        }
                    },
                )
                .on_hover_text(format!("{label} (Esc)"))
                .clicked();
            if clicked {
                self.go_live();
            }
        }
    }
}

/// Ask for the next frame no sooner than the graph has visibly moved, so long
/// spans cost next to nothing. New replies request a frame by themselves.
fn keep_moving(ui: &Ui, session: &Session, points_per_second: f64) {
    let (hidden, focused) = ui.input(|i| {
        let viewport = i.viewport();
        let hidden = viewport.minimized == Some(true) || viewport.occluded == Some(true);
        (hidden, viewport.focused != Some(false))
    });
    if hidden {
        return;
    }
    let mut wait = 0.25 / (points_per_second * f64::from(ui.pixels_per_point()));
    if session.in_flight().is_some() {
        wait = wait.min(1.0 / 60.0);
    }
    if !focused {
        wait = wait.max(1.0 / 30.0);
    }
    ui.request_repaint_after_secs(wait.min(1.0) as f32);
}

/// 1, 2, 2.5 or 5 times a power of ten, at least `min`.
fn nice_step(min: f64) -> f64 {
    let power = 10f64.powf(min.log10().floor());
    [1.0, 2.0, 2.5, 5.0, 10.0]
        .into_iter()
        .map(|m| m * power)
        .find(|step| *step >= min * 0.999)
        .unwrap_or(10.0 * power)
}

fn nearest(samples: &[Sample], range: std::ops::Range<usize>, view: View, x: f32) -> Option<usize> {
    let time = view.time(x);
    range.min_by(|a, b| {
        let distance = |i: usize| (samples[i].sent - time).abs();
        distance(*a).total_cmp(&distance(*b))
    })
}

fn draw_clock(painter: &Painter, view: View, session: &Session, span: f64, palette: &Palette) {
    const STEPS: [f64; 14] = [
        5.0, 10.0, 15.0, 30.0, 60.0, 120.0, 300.0, 600.0, 900.0, 1800.0, 3600.0, 7200.0, 14_400.0,
        28_800.0,
    ];
    let least = span * 90.0 / f64::from(view.plot.width());
    let step = STEPS.into_iter().find(|s| *s >= least).unwrap_or(86_400.0);
    let format = if step < 60.0 { "%H:%M:%S" } else { "%H:%M" };

    // Line up with the clock on the wall, not with the start of the session.
    let start = session.clock(0.0);
    let since_midnight = f64::from(start.hour()) * 3600.0
        + f64::from(start.minute()) * 60.0
        + f64::from(start.second())
        + f64::from(start.subsec_nanosecond()) * 1e-9;
    let mut tick = ((view.time(view.plot.left()) + since_midnight) / step).floor() * step;
    while tick - since_midnight <= view.end {
        let time = tick - since_midnight;
        tick += step;
        let x = view.x(time);
        let opacity = view.edge(x - 24.0) * (1.0 - smoothstep(-24.0, 4.0, x - view.plot.right()));
        if opacity > 0.01 {
            // Rounding hides that the start has a fraction of a second.
            let clock = session.clock(time + 0.001);
            let midnight = step >= 600.0 && clock.hour() == 0 && clock.minute() == 0;
            let format = if midnight { "%-d %b" } else { format };
            painter.text(
                pos2(x, view.plot.bottom() + 20.0),
                Align2::CENTER_CENTER,
                clock.strftime(format).to_string(),
                theme::text(12.0),
                palette.muted.gamma_multiply(opacity),
            );
        }
    }
}

/// Lost probes are bands over the full height with a cross at the bottom, so
/// they stand out without relying on colour. Probes that were not sent get a
/// quiet band with a dash, as the network is not to blame.
fn draw_losses(
    painter: &Painter,
    view: View,
    samples: &[Sample],
    range: std::ops::Range<usize>,
    head: f32,
    palette: &Palette,
) {
    let mut i = range.start;
    while i < range.end {
        let Err(missing) = &samples[i].result else {
            i += 1;
            continue;
        };
        let lost = missing.is_lost();
        let color = palette.missing(missing);
        let first = i;
        while i < range.end
            && let Err(other) = &samples[i].result
            && other.is_lost() == lost
            && (i == first || !samples[i].after_gap)
        {
            i += 1;
        }
        let newest = i == samples.len();
        let opacity = if newest && i - first == 1 { head } else { 1.0 };
        let half = (view.per_ping * 0.5).clamp(1.0, 8.0);
        let last = view.x(samples[i - 1].sent);
        let last = if newest && i - first > 1 {
            lerp(view.x(samples[i - 2].sent), last, head)
        } else {
            last
        };
        let band = Rect::from_x_y_ranges(
            view.x(samples[first].sent) - half..=last + half,
            view.plot.y_range(),
        );
        let edge = view.edge(band.right());
        let strong = color.gamma_multiply(0.24 * opacity * edge);
        let faint = color.gamma_multiply(0.05 * opacity * edge);
        let mut mesh = Mesh::default();
        for (pos, color) in [
            (band.left_top(), faint),
            (band.right_top(), faint),
            (band.right_bottom(), strong),
            (band.left_bottom(), strong),
        ] {
            mesh.colored_vertex(pos, color);
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(0, 2, 3);
        painter.add(mesh);

        let mark = |x: f32| {
            let (c, r) = (pos2(x, view.plot.bottom()), 4.0 * opacity);
            let stroke = Stroke::new(2.0, color.gamma_multiply(opacity * view.edge(x)));
            draw_mark(painter, c, r, lost, stroke);
        };
        if view.per_ping >= 11.0 {
            for sample in &samples[first..i] {
                mark(view.x(sample.sent));
            }
        } else if band.width() >= 10.0 {
            mark(band.center().x);
        }
    }
}

/// A cross for a lost probe, a dash for one that was not sent.
pub fn draw_mark(painter: &Painter, center: Pos2, radius: f32, lost: bool, stroke: Stroke) {
    let (c, r) = (center, radius);
    if lost {
        icons::path(painter, &[c + vec2(-r, -r), c + vec2(r, r)], stroke);
        icons::path(painter, &[c + vec2(-r, r), c + vec2(r, -r)], stroke);
    } else {
        icons::path(painter, &[c + vec2(-r, 0.0), c + vec2(r, 0.0)], stroke);
    }
}

/// Draw the latency line. Returns its tip if the newest probe got a reply.
fn draw_line(
    painter: &Painter,
    view: View,
    samples: &[Sample],
    range: std::ops::Range<usize>,
    head: f32,
    palette: &Palette,
) -> Option<(Pos2, f32)> {
    let mut runs: Vec<Vec<Pos2>> = vec![Vec::new()];
    // With many samples per pixel, keep the extremes of each slice of time.
    // Slices have fixed bounds, or the line would shimmer while it scrolls.
    let slice = (1.5 / view.scale).max(1e-9).log2().ceil().exp2();
    let dense = view.per_ping < 1.0;
    let mut i = range.start;
    while i < range.end {
        let Ok(ms) = samples[i].result else {
            runs.push(Vec::new());
            i += 1;
            continue;
        };
        // Nothing is known about a gap, so do not draw a line across it.
        if samples[i].after_gap {
            runs.push(Vec::new());
        }
        let run = runs.last_mut().expect("starts with one run");
        let point = |i: usize, ms: f32| pos2(view.x(samples[i].sent), view.y(ms));
        if !dense {
            run.push(point(i, ms));
            i += 1;
            continue;
        }
        let bucket = (samples[i].sent / slice).floor();
        let (mut low, mut high) = ((i, ms), (i, ms));
        let first = i;
        while i < range.end
            && (samples[i].sent / slice).floor() == bucket
            && (i == first || !samples[i].after_gap)
        {
            let Ok(ms) = samples[i].result else { break };
            if ms < low.1 {
                low = (i, ms);
            }
            if ms > high.1 {
                high = (i, ms);
            }
            i += 1;
        }
        let (a, b) = if low.0 <= high.0 {
            (low, high)
        } else {
            (high, low)
        };
        run.push(point(a.0, a.1));
        if a.0 != b.0 {
            run.push(point(b.0, b.1));
        }
    }

    let newest = samples.last().and_then(|s| s.result.as_ref().ok());
    let at_end = range.end == samples.len();
    let count = runs.len();
    let mut tip = None;
    for (i, points) in runs.iter().enumerate() {
        let Some(last) = points.last() else { continue };
        let grows = at_end && i + 1 == count && newest.is_some();
        let mut curve = if dense {
            points.clone()
        } else {
            smooth(points)
        };
        let mut end = *last;
        if grows {
            if points.len() > 1 && !dense {
                end = cut(&mut curve, lerp(points[points.len() - 2].x, last.x, head));
            }
            let ms = (view.plot.bottom() - end.y) / view.plot.height() * view.top;
            tip = Some((end, ms));
        }
        if curve.len() > 1 {
            draw_fill(painter, view, &curve, palette);
            let palette = *palette;
            let color = move |_: Rect, p: Pos2| {
                let ms = (view.plot.bottom() - p.y) / view.plot.height() * view.top;
                palette.latency(ms).gamma_multiply(view.edge(p.x))
            };
            let width = if dense { 1.5 } else { 2.25 };
            painter.add(Shape::line(curve, PathStroke::new_uv(width, color)));
        }
        // Dots show where the measurements are, once there is room for them.
        // A lone reply between losses has no line, so it always gets one.
        let room = smoothstep(9.0, 18.0, view.per_ping);
        let radius = if points.len() == 1 { 2.5 } else { 2.75 * room };
        if radius > 1.4 && !dense {
            for p in points.iter().filter(|p| p.x <= end.x + 0.5) {
                let ms = (view.plot.bottom() - p.y) / view.plot.height() * view.top;
                let color = palette.latency(ms).gamma_multiply(view.edge(p.x));
                painter.circle_filled(*p, radius, color);
            }
        }
    }
    tip
}

/// Shade the area below the line. Colour and strength depend only on height,
/// so the shading is one calm gradient and not a stripe per sample.
fn draw_fill(painter: &Painter, view: View, curve: &[Pos2], palette: &Palette) {
    const LEVELS: [f32; 7] = [0.0, 0.08, 0.18, 0.32, 0.5, 0.72, 1.0];
    let height = view.plot.height();
    let mut mesh = Mesh::default();
    for (i, p) in curve.iter().enumerate() {
        let top = (view.plot.bottom() - p.y) / height;
        let edge = view.edge(p.x);
        for level in LEVELS {
            let level = level.min(top);
            let color = palette.latency(level * view.top);
            let strength = palette.fill * level.max(0.0).sqrt() * edge;
            let y = view.plot.bottom() - level * height;
            mesh.colored_vertex(pos2(p.x, y), color.gamma_multiply(strength));
        }
        if i > 0 {
            let count = LEVELS.len() as u32;
            let (left, right) = ((i as u32 - 1) * count, i as u32 * count);
            for k in 0..count - 1 {
                mesh.add_triangle(left + k, left + k + 1, right + k);
                mesh.add_triangle(left + k + 1, right + k, right + k + 1);
            }
        }
    }
    painter.add(mesh);
}

/// A probe that takes noticeably long rises in real time, until the reply
/// lands or it is given up.
fn draw_waiting(painter: &Painter, view: View, sent: f64, now: f64, palette: &Palette) {
    let waited = ((now - sent) * 1000.0) as f32;
    let opacity = smoothstep(60.0, 160.0, waited);
    let x = view.x(sent);
    if opacity > 0.0 && x < view.plot.right() + RIGHT {
        let y = view.y(waited.min(view.top));
        let color = palette.muted.gamma_multiply(opacity);
        painter.vline(x, y..=view.plot.bottom(), Stroke::new(1.5, color));
        painter.circle_filled(pos2(x, y), 3.5, color);
    }
}

/// A smooth curve through all points that never overshoots them, so it does
/// not show latencies that were not measured (Fritsch–Carlson).
fn smooth(points: &[Pos2]) -> Vec<Pos2> {
    let n = points.len();
    if n < 3 {
        return points.to_vec();
    }
    let slope = |i: usize| {
        let d = points[i + 1] - points[i];
        d.y / d.x.max(1e-3)
    };
    let tangent = |i: usize| {
        if i == 0 {
            return slope(0);
        }
        if i == n - 1 {
            return slope(n - 2);
        }
        let (a, b) = (slope(i - 1), slope(i));
        if a * b <= 0.0 {
            0.0
        } else {
            2.0 * a * b / (a + b)
        }
    };
    let mut curve = Vec::with_capacity(n * 6);
    for i in 0..n - 1 {
        let (a, b) = (points[i], points[i + 1]);
        let width = b.x - a.x;
        let (ta, tb) = (tangent(i) * width, tangent(i + 1) * width);
        let steps = ((width / 2.0).ceil() as usize).clamp(1, 32);
        for step in 0..steps {
            let t = step as f32 / steps as f32;
            let (t2, t3) = (t * t, t * t * t);
            let y = (2.0 * t3 - 3.0 * t2 + 1.0) * a.y
                + (t3 - 2.0 * t2 + t) * ta
                + (3.0 * t2 - 2.0 * t3) * b.y
                + (t3 - t2) * tb;
            curve.push(pos2(a.x + width * t, y));
        }
    }
    curve.push(points[n - 1]);
    curve
}

/// End the curve at `x` and return its new last point.
fn cut(curve: &mut Vec<Pos2>, x: f32) -> Pos2 {
    let keep = curve.partition_point(|p| p.x < x).max(1);
    let a = curve[keep - 1];
    let end = match curve.get(keep) {
        Some(b) => a + (*b - a) * ((x - a.x) / (b.x - a.x).max(1e-3)).clamp(0.0, 1.0),
        None => a,
    };
    curve.truncate(keep);
    curve.push(end);
    end
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grid_steps_are_round() {
        for (min, step) in [(0.03, 0.05), (1.0, 1.0), (22.0, 25.0), (72.0, 100.0)] {
            assert!((nice_step(min) - step).abs() < 1e-9, "{min}");
        }
    }

    #[test]
    fn curve_stays_within_its_points() {
        let points: Vec<_> = [5.0, 5.0, 80.0, 4.0, 6.0, 6.0]
            .into_iter()
            .enumerate()
            .map(|(i, y)| pos2(i as f32 * 12.0, y))
            .collect();
        let curve = smooth(&points);
        for p in &curve {
            let i = ((p.x / 12.0) as usize).min(points.len() - 2);
            let (a, b) = (points[i].y, points[i + 1].y);
            assert!(p.y >= a.min(b) - 1e-3 && p.y <= a.max(b) + 1e-3, "{p:?}");
        }
        let mut curve = curve;
        assert_eq!(cut(&mut curve, 24.0).x, 24.0);
    }
}
