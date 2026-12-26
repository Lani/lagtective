//! The window: layout, input, and everything that is not graph or log.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{
    self, Align2, Color32, Galley, Id, Key, KeyboardShortcut, Modifiers, Rect, Stroke, StrokeKind,
    TextEdit, ThemePreference, Ui, epaint::text::LayoutJob, pos2, text::TextFormat,
    text::TextWrapping, vec2,
};
use mundy::{ColorScheme, Interest, Preferences, ReducedMotion, Subscription};
use serde::{Deserialize, Serialize};

use crate::graph::Graph;
use crate::icons;
use crate::log::Log;
use crate::motion::{Motion, SMOOTH, SNAPPY, Spring, lerp};
use crate::session::{Missing, Phase, Session, format_ms, parse_hosts};
use crate::stretches::{self, Text, Tone};
use crate::theme::{self, Palette};
use crate::widgets::{
    Icon, IconButton, RollingText, RunButton, Segment, Segmented, Surface, TextButton, pill,
};

const MARGIN: f32 = 20.0;
const FOCUS_HOST: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::L);
const OPEN_LOG: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const MAX_RECENT: usize = 4;

/// What is remembered between runs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    theme: ThemePreference,
    recent: Vec<String>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            recent: Vec::new(),
        }
    }
}

/// System preferences that egui does not know about on every platform.
/// Updated from another thread.
#[derive(Default)]
struct System {
    /// 0 = unknown, 1 = light, 2 = dark.
    scheme: AtomicU8,
    reduced_motion: AtomicU8,
}

pub struct App {
    saved: Saved,
    system: Arc<System>,
    _subscription: Option<Subscription>,
    host: String,
    problem: Option<String>,
    session: Option<Session>,
    /// A log that is being read on another thread.
    opening: Option<Receiver<Result<Session, String>>>,
    /// The sample the pointer is on, and whether that is in the graph.
    pointed: Option<(usize, bool)>,

    graph: Graph,
    log: Log,
    dark: Option<Spring>,
    applied: Option<Palette>,
    /// 0 = start screen, 1 = results.
    open: Spring,
    focus: Spring,
    /// Room for a problem report between the field and the results.
    notice: Spring,
    run: RunButton,
    themes: Segmented,
    open_log: IconButton,
    suggestions: Vec<TextButton>,
    latency: RollingText,
    last_shown: f32,
    /// The large number is about another moment than the newest.
    looking_back: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, host: Option<String>) -> Self {
        let saved = cc
            .storage
            .and_then(|s| eframe::get_value(s, eframe::APP_KEY))
            .unwrap_or_default();
        let mut app = Self::with(&cc.egui_ctx, saved);
        app.watch_system(&cc.egui_ctx);
        if let Some(file) = host.as_ref().map(Path::new).filter(|f| f.is_file()) {
            app.read_log(&cc.egui_ctx, Some(file.to_owned()));
        } else if let Some(host) = host {
            app.host = host;
            app.start(&cc.egui_ctx);
            // Opened for one host: go straight to the results.
            app.open.jump(1.0);
        } else {
            // Ready to type.
            cc.egui_ctx
                .memory_mut(|m| m.request_focus(Id::unique("host")));
        }
        app
    }

    fn with(ctx: &egui::Context, saved: Saved) -> Self {
        theme::install_fonts(ctx);
        Self {
            host: String::new(),
            saved,
            system: Arc::default(),
            _subscription: None,
            problem: None,
            session: None,
            opening: None,
            pointed: None,
            graph: Graph::default(),
            log: Log::default(),
            dark: None,
            applied: None,
            open: Spring::new(0.0),
            focus: Spring::new(0.0),
            notice: Spring::new(0.0),
            run: RunButton::default(),
            themes: Segmented::default(),
            open_log: IconButton::default(),
            suggestions: Vec::new(),
            latency: RollingText::default(),
            last_shown: 0.0,
            looking_back: false,
        }
    }

    fn watch_system(&mut self, ctx: &egui::Context) {
        let (system, ctx) = (self.system.clone(), ctx.clone());
        let interest = Interest::ColorScheme | Interest::ReducedMotion;
        self._subscription = Some(Preferences::subscribe(interest, move |p| {
            let scheme = match p.color_scheme {
                ColorScheme::NoPreference => 0,
                ColorScheme::Light => 1,
                ColorScheme::Dark => 2,
            };
            let reduced = u8::from(p.reduced_motion == ReducedMotion::Reduce);
            system.scheme.store(scheme, Ordering::Relaxed);
            system.reduced_motion.store(reduced, Ordering::Relaxed);
            ctx.request_repaint();
        }));
    }

    fn start(&mut self, ctx: &egui::Context) {
        let host = parse_hosts(&self.host);
        if host.is_empty() {
            self.problem = Some("Enter a host name or IP address first.".to_owned());
            return;
        }
        self.host.clone_from(&host);
        self.problem = None;
        self.pointed = None;
        self.graph.restart();
        self.log = Log::default();
        self.latency = RollingText::default();
        self.session = Some(Session::start(host, ctx));
    }

    /// Read a log on another thread, as it can be large. Asks for the file if
    /// there is none given.
    fn read_log(&mut self, ctx: &egui::Context, path: Option<PathBuf>) {
        let (tx, rx) = channel();
        self.opening = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            let ask = || {
                rfd::FileDialog::new()
                    .set_title("Open log")
                    .add_filter("Log (CSV)", &["csv"])
                    .pick_file()
            };
            if let Some(path) = path.or_else(ask) {
                let name = path.file_name().unwrap_or_default().display();
                let result = Session::open(&path)
                    .map_err(|reason| format!("Couldn’t open “{name}”: {reason}."));
                _ = tx.send(result);
                ctx.request_repaint();
            }
        });
    }

    fn show_log(&mut self, session: Session) {
        self.host.clone_from(&session.host);
        self.problem = None;
        self.pointed = None;
        self.graph.restart();
        self.graph.show_all(&session);
        self.log = Log::default();
        self.latency = RollingText::default();
        self.session = Some(session);
    }

    fn remember(&mut self, host: &str) {
        self.saved.recent.retain(|h| h != host);
        self.saved.recent.insert(0, host.to_owned());
        self.saved.recent.truncate(MAX_RECENT);
    }

    /// Whether the field still holds the host that is being pinged.
    fn is_pinging_field(&self) -> bool {
        self.session
            .as_ref()
            .is_some_and(|s| s.is_active() && s.host == parse_hosts(&self.host))
    }

    fn toggle(&mut self, ctx: &egui::Context) {
        if self.is_pinging_field() {
            if let Some(session) = &mut self.session {
                session.stop();
            }
        } else {
            self.start(ctx);
        }
    }

    fn palette(&mut self, ctx: &egui::Context, motion: &Motion) -> Palette {
        let preference = match (self.saved.theme, self.system.scheme.load(Ordering::Relaxed)) {
            // On Linux egui cannot tell, so say what the desktop said.
            (ThemePreference::System, 1) if cfg!(target_os = "linux") => ThemePreference::Light,
            (ThemePreference::System, 2) if cfg!(target_os = "linux") => ThemePreference::Dark,
            (theme, _) => theme,
        };
        ctx.set_theme(preference);
        let is_dark = f64::from(u8::from(ctx.theme() == egui::Theme::Dark));
        let dark = self.dark.get_or_insert(Spring::new(is_dark));
        let palette = Palette::new(dark.toward(is_dark, motion, SMOOTH).clamp(0.0, 1.0));
        if self.applied != Some(palette) {
            palette.apply(ctx);
            self.applied = Some(palette);
        }
        palette
    }

    /// The host field with the start button inside it. It sits in the middle
    /// of the start screen and moves to the top once there are results.
    fn command_bar(&mut self, ui: &mut Ui, rect: Rect, palette: &Palette, motion: &Motion) {
        let id = Id::unique("host");
        let focused = ui.memory(|m| m.has_focus(id));
        let focus = self
            .focus
            .toward(f64::from(u8::from(focused)), motion, SNAPPY);
        let shadow = egui::Shadow {
            offset: [0, 4],
            blur: 20,
            spread: 0,
            color: palette.shadow,
        };
        let painter = ui.painter();
        painter.add(shadow.as_shape(rect, pill(rect.height())));
        let border = palette.hairline.lerp_to_gamma(palette.ink, focus);
        painter.rect(
            rect,
            pill(rect.height()),
            palette.raised,
            Stroke::new(1.0 + 0.75 * focus, border),
            StrokeKind::Inside,
        );

        let inset = 5.0;
        let button = Rect::from_min_max(
            pos2(rect.right() - inset - RunButton::WIDTH, rect.top() + inset),
            rect.max - vec2(inset, inset),
        );
        let field = Rect::from_min_max(
            pos2(rect.left() + 22.0, rect.top() + 2.0),
            pos2(button.left() - 10.0, rect.bottom() - 2.0),
        );
        let font = theme::text(17.0);
        let response = ui.put(
            field,
            TextEdit::singleline(&mut self.host)
                .id(id)
                .font(font.clone())
                .frame(egui::Frame::NONE)
                .align(Align2::LEFT_CENTER)
                .hint_text(egui::RichText::new("Host name or IP address").color(palette.muted))
                .desired_width(field.width()),
        );
        if response.changed() {
            self.problem = None;
        }
        let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));

        let running = self.is_pinging_field();
        let clicked = self
            .run
            .show(ui, button, running, palette, motion)
            .on_hover_text(if running {
                "Stop (Esc)"
            } else {
                "Start (Enter)"
            })
            .clicked();
        // Enter never stops: pressing it twice should not undo the first.
        if clicked || (entered && !running) {
            self.toggle(ui.ctx());
        }
    }

    fn theme_switch(&mut self, ui: &Ui, rect: Rect, palette: &Palette, motion: &Motion) {
        const THEMES: [ThemePreference; 3] = [
            ThemePreference::System,
            ThemePreference::Light,
            ThemePreference::Dark,
        ];
        let segments = [
            Segment::Icon(Icon::System, "Same as system"),
            Segment::Icon(Icon::Light, "Light"),
            Segment::Icon(Icon::Dark, "Dark"),
        ];
        let selected = THEMES.iter().position(|t| *t == self.saved.theme);
        if let Some(i) = self
            .themes
            .show(ui, rect, "theme", &segments, selected, palette, motion)
        {
            self.saved.theme = THEMES[i];
            ui.request_repaint();
        }
    }

    /// Headline above the field and hosts to pick from below it.
    fn start_screen(
        &mut self,
        ui: &Ui,
        field: Rect,
        open: f32,
        palette: &Palette,
        motion: &Motion,
    ) {
        let mut painter = ui.painter().clone();
        painter.set_opacity((1.0 - open * 2.0).max(0.0));
        let size = (field.width() / 11.5).clamp(28.0, 46.0);
        painter.text(
            pos2(field.center().x, field.top() - 34.0),
            Align2::CENTER_BOTTOM,
            "What do you want to ping?",
            theme::display(size),
            palette.ink,
        );
        if open > 0.0 {
            return;
        }

        let mut hosts = self.saved.recent.clone();
        for common in ["1.1.1.1", "8.8.8.8"] {
            if hosts.len() < MAX_RECENT && !hosts.iter().any(|h| h == common) {
                hosts.push(common.to_owned());
            }
        }
        self.suggestions.resize_with(hosts.len(), Default::default);
        // Leave out what does not fit on one line.
        let mut widths = Vec::new();
        let mut total = 0.0;
        for host in &hosts {
            let width = TextButton::width(ui, host);
            if total + width > field.width() {
                break;
            }
            total += width + 8.0;
            widths.push(width);
        }
        let mut x = field.center().x - (total - 8.0) / 2.0;
        let top = field.bottom() + if self.problem.is_some() { 52.0 } else { 20.0 };
        for (i, width) in widths.into_iter().enumerate() {
            let rect = Rect::from_min_size(pos2(x, top), vec2(width, 34.0));
            x += width + 8.0;
            let id = format!("suggestion {i}");
            if self.suggestions[i]
                .show(ui, rect, &id, &hosts[i], 1.0, palette, motion)
                .clicked()
            {
                self.host.clone_from(&hosts[i]);
                self.start(ui.ctx());
            }
        }
    }

    /// Where a delay or loss at the moment that is pointed at came from, or
    /// else what stands out in view. The short version is for when the first
    /// does not fit.
    fn story(&self, session: &Session, moment: Option<usize>, wide: bool) -> Option<(Text, Text)> {
        if let Some(index) = moment {
            let mut texts = [false, true].map(|brief| stretches::explain(session, index, brief));
            if wide {
                let time = session.time_of(&session.samples[index]);
                texts[0].insert(0, (format!("{time} · "), Tone::Quiet));
            }
            let [full, short] = texts;
            return Some((full, short));
        }
        // Losses in a row are news, unless they are told as an outage.
        let several = session.tracks.len() > 1;
        let told = several && session.recent_outage().is_some();
        let sent = !matches!(
            session.samples.last().map(|s| &s.result),
            Some(Err(Missing::NotSent(_)))
        );
        if session.phase != Phase::Running || !sent || session.losing_streak() > 0 && !told {
            return None;
        }
        let range = self.graph.visible(session);
        stretches::overview(session, range, self.graph.in_view())
    }

    /// The current latency in large type, or the one that is pointed at, with
    /// totals beside or below it. Returns the height used.
    fn summary(&mut self, ui: &Ui, rect: Rect, palette: &Palette, motion: &Motion) -> f32 {
        let Some(session) = &self.session else {
            return 0.0;
        };
        let painter = ui.painter();
        let wide = rect.width() >= 640.0;
        let size = if wide { 92.0 } else { 72.0 };
        let baseline = rect.top() + size * 0.86;
        let origin = pos2(rect.left(), baseline);

        let waiting = |text: &str, color: Color32| {
            let font = theme::display(size * 0.56);
            crate::widgets::text_on_baseline(painter, origin, text, font, color);
        };
        let moment = self.pointed.map(|p| p.0);
        let moment = moment.filter(|i| *i < session.samples.len());
        let sample = match moment {
            Some(index) => session.samples.get(index),
            None => session.samples.last(),
        };
        let was_looking_back = std::mem::replace(&mut self.looking_back, moment.is_some());
        match sample.map(|s| &s.result) {
            // The last ping of a log is nothing special. The loss is.
            Some(_) if moment.is_none() && matches!(session.phase, Phase::Opened(_)) => {
                match (session.stats.sent, session.stats.lost()) {
                    (0, _) => waiting("Nothing sent", palette.muted),
                    (_, 0) => waiting("Nothing lost", palette.ink),
                    _ => {
                        let lost = format!("{:.1} % lost", session.stats.loss_percent());
                        waiting(&lost, palette.lost);
                    }
                }
            }
            Some(Ok(ms)) => {
                let rising = *ms >= self.last_shown;
                let text = format_ms(*ms);
                if moment.is_some() || was_looking_back {
                    self.latency.set(&text);
                }
                let end =
                    self.latency
                        .show(painter, origin, &text, rising, size, palette.ink, motion);
                crate::widgets::text_on_baseline(
                    painter,
                    pos2(end + size * 0.1, baseline),
                    "ms",
                    theme::display(size * 0.36),
                    palette.muted,
                );
                self.last_shown = *ms;
            }
            Some(Err(missing)) => {
                self.latency = RollingText::default();
                waiting(missing.label(), palette.missing(missing));
            }
            None if session.is_active() => waiting("Pinging…", palette.muted),
            None => waiting("No pings yet", palette.muted),
        }

        let address = match session.hop {
            // In the middle of a sentence.
            Some(_) => Some(session.title().replacen('H', "h", 1)),
            None => session.address.map(|a| a.to_string()),
        };
        let streak = session.losing_streak();
        let (not_sent, reporter) = match session.samples.last().map(|s| &s.result) {
            Some(Err(Missing::NotSent(reason))) => (Some(reason), None),
            Some(Err(Missing::Lost(_, from))) => (None, *from),
            _ => (None, None),
        };
        let reported = reporter.map_or(String::new(), |ip| format!(", reported by {ip}"));
        let status = match (&session.phase, address) {
            (Phase::LookingUp, _) => format!("Looking up {}", session.host),
            (Phase::Failed(reason), _) => reason.clone(),
            (Phase::Stopped, _) => "Stopped".to_owned(),
            // With several targets, tell which one the figures are about.
            (Phase::Opened(summary), _) if session.tracks.len() > 1 => {
                format!("{} · {summary}", session.title())
            }
            (Phase::Opened(summary), _) => summary.clone(),
            (Phase::Running, _) if let Some(reason) = not_sent => {
                format!("Couldn’t send: {reason}. Check this computer’s connection.")
            }
            (Phase::Running, Some(a)) if streak > 1 => {
                format!("{streak} pings in a row lost to {a}{reported}")
            }
            (Phase::Running, Some(a)) if streak == 1 => {
                format!("Last ping to {a} got lost{reported}")
            }
            (Phase::Running, Some(a)) => format!("Reply from {a}"),
            (Phase::Running, None) => String::new(),
        };
        let status_color = match session.phase {
            Phase::Failed(_) => palette.lost,
            _ => palette.muted,
        };
        let status = painter.layout(status, theme::text(15.0), status_color, rect.width());
        let status_height = status.size().y;
        // It takes the room of the usual text, so that nothing below moves.
        let at = pos2(rect.left() + 2.0, baseline + 14.0);
        if let Some((full, short)) = self.story(session, moment, rect.width() >= 420.0) {
            let mut story = lay_out(ui, &full, f32::INFINITY, palette);
            if story.size().x > rect.width() - 2.0 {
                story = lay_out(ui, &short, rect.width() - 2.0, palette);
            }
            if session.tracks.len() > 1 {
                let place = Rect::from_min_size(at, story.size());
                let id = ui.scope_id().with("story");
                ui.interact(place, id, egui::Sense::hover()).on_hover_text(
                    "Every router and host gets pings of its own, so one spike is only a \
                     hint of where it came from.\nLook for a place that keeps coming back.",
                );
            }
            painter.galley(at, story, palette.ink);
        } else {
            painter.galley(at, status, status_color);
        }

        let stats = &session.stats;
        let ms = |d: Option<std::time::Duration>| {
            d.map_or("–".to_owned(), |d| {
                format!("{} ms", format_ms(d.as_secs_f32() * 1000.0))
            })
        };
        let lost = match stats.lost() {
            _ if stats.sent == 0 => "–".to_owned(),
            0 => "0 %".to_owned(),
            _ => format!("{:.1} %", stats.loss_percent()),
        };
        let figures = [
            ("Average", ms(stats.avg()), palette.ink),
            ("Fastest", ms(stats.min()), palette.ink),
            ("Slowest", ms(stats.max()), palette.ink),
            (
                "Lost",
                lost,
                if stats.lost() > 0 {
                    palette.lost
                } else {
                    palette.ink
                },
            ),
        ];
        let below = baseline + 14.0 + status_height + 22.0;
        let (column, left, top) = if wide {
            (92.0, rect.right() - 4.0 * 92.0 + 14.0, baseline - 41.0)
        } else {
            (rect.width() / 4.0, rect.left() + 2.0, below)
        };
        for (i, (label, value, color)) in figures.into_iter().enumerate() {
            let x = left + column * i as f32;
            painter.text(
                pos2(x, top),
                Align2::LEFT_TOP,
                label,
                theme::text(13.0),
                palette.muted,
            );
            painter.text(
                pos2(x, top + 20.0),
                Align2::LEFT_TOP,
                value,
                theme::strong(18.0),
                color,
            );
        }
        let bottom = if wide { below - 12.0 } else { top + 52.0 };
        bottom - rect.top()
    }

    fn results(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        arrived: usize,
        palette: &Palette,
        motion: &Motion,
    ) {
        // Beside the graph if there is room, else below it.
        let beside = area.width() >= 860.0;
        let (main, log) = if beside {
            let width = (area.width() * 0.28).clamp(280.0, 360.0);
            let split = area.right() - width - 12.0;
            (
                Rect::from_min_max(area.min, pos2(split - 4.0, area.bottom())),
                Rect::from_min_max(pos2(split, area.top() + 4.0), area.max - vec2(12.0, 12.0)),
            )
        } else {
            let split = area.bottom() - (area.height() * 0.32).clamp(140.0, 340.0);
            (
                Rect::from_min_max(area.min, pos2(area.right(), split)),
                Rect::from_min_max(pos2(area.left() + 12.0, split), area.max - vec2(12.0, 12.0)),
            )
        };

        let summary = Rect::from_min_max(
            main.min + vec2(MARGIN + 2.0, 6.0),
            main.max - vec2(MARGIN, 0.0),
        );
        let used = self.summary(ui, summary, palette, motion);
        let graph = Rect::from_min_max(pos2(main.left(), summary.top() + used), main.max);

        let Some(session) = &self.session else { return };
        let pointed = self.pointed.take();
        let from_log = pointed.filter(|p| !p.1).map(|p| p.0);
        let from_graph = pointed.filter(|p| p.1).map(|p| p.0);
        let on_graph = self
            .graph
            .show(ui, graph, session, arrived, from_log, palette, motion);
        let on_log = self
            .log
            .show(ui, log, session, arrived, from_graph, palette, motion);
        if self.log.went_to_newest() {
            self.graph.unpin();
        }
        let pinned = self.graph.pinned().and_then(|time| session.index_at(time));
        self.pointed = on_graph
            .map(|i| (i, true))
            .or(on_log.map(|i| (i, false)))
            .or(pinned.map(|i| (i, true)));
        if let Some(track) = self.graph.bars.picked.take()
            && track != session.shown()
            && let Some(session) = &mut self.session
        {
            session.show_track(track);
            self.pointed = None;
            self.log.restart();
            self.latency = RollingText::default();
            ui.request_repaint();
        }
        if self.pointed != pointed {
            // The other half only learns about it in the next frame.
            ui.request_repaint();
        }
    }
}

/// One line of text in the colours of its parts, cut off at `width`.
fn lay_out(ui: &Ui, text: &Text, width: f32, palette: &Palette) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    for (part, tone) in text {
        let (font, color) = match tone {
            Tone::Plain => (theme::text(15.0), palette.ink),
            Tone::Quiet => (theme::text(15.0), palette.muted),
            Tone::Slow => (theme::strong(15.0), palette.slow_text),
            Tone::Lost => (theme::strong(15.0), palette.lost),
        };
        job.append(part, 0.0, TextFormat::simple(font, color));
    }
    job.wrap = TextWrapping::truncate_at_width(width);
    ui.painter().layout_job(job)
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        let reduced = self.system.reduced_motion.load(Ordering::Relaxed) != 0;
        let motion = Motion::new(f64::from(ctx.input(|i| i.stable_dt)), reduced);
        let palette = self.palette(&ctx, &motion);

        let arrived = self.session.as_mut().map_or(0, Session::update);
        if let Some(session) = &self.session {
            match &session.phase {
                Phase::Running if self.saved.recent.first() != Some(&session.host) => {
                    let host = session.host.clone();
                    self.remember(&host);
                }
                // Nothing to show: back to the start screen with the reason.
                Phase::Failed(reason) if session.samples.is_empty() => {
                    self.problem = Some(reason.clone());
                    self.session = None;
                }
                _ => {}
            }
        }
        if ctx.input_mut(|i| i.consume_shortcut(&FOCUS_HOST)) {
            ctx.memory_mut(|m| m.request_focus(Id::unique("host")));
        }
        if let Some(Ok(result)) = self.opening.as_ref().map(Receiver::try_recv) {
            self.opening = None;
            match result {
                Ok(session) => self.show_log(session),
                Err(problem) => self.problem = Some(problem),
            }
        }
        if let Some(problem) = self.session.as_ref().and_then(Session::save_problem) {
            self.problem = Some(format!("Couldn’t save the log: {problem}."));
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if dropped.is_some() {
            self.read_log(&ctx, dropped);
        }
        if ctx.input_mut(|i| i.consume_shortcut(&OPEN_LOG)) {
            self.read_log(&ctx, None);
        }
        if ctx.input(|i| i.key_pressed(Key::Escape))
            && let Some(session) = &mut self.session
        {
            // First back to what is live, so that a look back can be ended
            // without ending the pings.
            if self.graph.is_away() {
                self.graph.go_live();
            } else {
                session.stop();
            }
        }
        // Arrow keys belong to whatever has the focus.
        if let Some(session) = &self.session
            && ctx.memory(|m| m.focused().is_none())
        {
            for (key, forward) in [(Key::ArrowLeft, false), (Key::ArrowRight, true)] {
                if ctx.input_mut(|i| i.consume_key(Modifiers::SHIFT, key)) {
                    self.graph.jump(session, forward);
                } else if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, key)) {
                    self.graph.step(session, forward);
                }
            }
        }

        let window = ui.max_rect();
        ui.painter().rect_filled(window, 0.0, palette.ground);
        let target = f64::from(u8::from(self.session.is_some()));
        let open = self.open.toward(target, &motion, 0.45);

        let themes = Rect::from_min_size(
            pos2(window.right() - MARGIN - 114.0, window.top() + MARGIN + 6.0),
            vec2(114.0, 36.0),
        );
        let width = (window.width() - 2.0 * MARGIN).min(540.0);
        let centered = Rect::from_center_size(
            window.center() + vec2(0.0, -window.height() * 0.02),
            vec2(width, 52.0),
        );
        // In a narrow window the host field needs the room.
        let open_size = themes.height();
        let has_room = window.width() >= 500.0;
        let left_of_themes = if has_room { open_size + 20.0 } else { 16.0 };
        let docked = Rect::from_min_max(
            window.min + vec2(MARGIN, MARGIN),
            pos2(
                (themes.left() - left_of_themes).min(window.left() + MARGIN + 460.0),
                window.top() + MARGIN + 48.0,
            ),
        );
        let field = Rect::from_min_max(
            centered.min.lerp(docked.min, open),
            centered.max.lerp(docked.max, open),
        );

        if self.session.is_some() {
            let rise = lerp(28.0, 0.0, open);
            let notice = f64::from(u8::from(self.problem.is_some()));
            let notice = self.notice.toward(notice, &motion, SNAPPY);
            let top = docked.bottom() + 18.0 + rise + notice * 20.0;
            let area = Rect::from_min_max(pos2(window.left(), top), window.max);
            ui.scope(|ui| {
                ui.set_opacity(((open - 0.35) / 0.65).clamp(0.0, 1.0));
                self.results(ui, area, arrived, &palette, &motion);
            });
        }
        if open < 0.5 {
            self.start_screen(ui, field, open, &palette, &motion);
        }
        self.command_bar(ui, field, &palette, &motion);
        self.theme_switch(ui, themes, &palette, &motion);
        let shown = if has_room { 1.0 } else { 1.0 - open * 2.0 };
        if shown > 0.0 {
            let right = themes.left() - 8.0;
            let rect = Rect::from_x_y_ranges(right - open_size..=right, themes.y_range());
            if self
                .open_log
                .show(
                    ui,
                    rect,
                    "Open log",
                    Surface::Tonal,
                    shown,
                    &palette,
                    &motion,
                    icons::folder,
                )
                .on_hover_text("Open a saved log (Ctrl+O)")
                .clicked()
            {
                self.read_log(&ctx, None);
            }
        }

        if let Some(problem) = &self.problem {
            let (pos, anchor) = if open < 0.5 {
                (
                    pos2(field.center().x, field.bottom() + 14.0),
                    Align2::CENTER_TOP,
                )
            } else {
                (
                    pos2(field.left() + 22.0, field.bottom() + 10.0),
                    Align2::LEFT_TOP,
                )
            };
            let font = theme::text(14.0);
            ui.painter().text(pos, anchor, problem, font, palette.lost);
        }
        if motion.moving() {
            ctx.request_repaint();
        }
    }

    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        let palette = self.applied.unwrap_or(Palette::new(1.0));
        palette.ground.to_normalized_gamma_f32()
    }

    fn on_exit(&mut self) {
        if let Some(session) = &mut self.session {
            session.close();
        }
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.saved);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui_kittest::{Harness, kittest::Queryable};

    fn latencies(count: usize) -> Vec<Option<f32>> {
        (0..count)
            .map(|i| {
                let t = i as f32;
                let noise = ((t * 12.9898).sin() * 43_758.547).fract().abs();
                let spike = if i % 23 == 17 { 70.0 * noise } else { 0.0 };
                let lost = count - i > 24 && count - i < 29 || i % 97 == 5;
                (!lost).then_some(18.0 + 5.0 * (t / 7.0).sin() + 9.0 * noise + spike)
            })
            .collect()
    }

    fn harness(size: [f32; 2], theme: ThemePreference, samples: usize) -> Harness<'static, App> {
        let mut harness = Harness::builder()
            .with_size(size)
            .with_pixels_per_point(1.5)
            .with_step_dt(1.0 / 60.0)
            .build_eframe(|cc| {
                let saved = Saved {
                    theme,
                    recent: vec!["example.com".into()],
                };
                let mut app = App::with(&cc.egui_ctx, saved);
                if samples > 0 {
                    app.host = "example.com".into();
                    app.session = Some(Session::recorded("example.com", &latencies(samples)));
                }
                app
            });
        harness.run_steps(90);
        harness
    }

    /// Set LAGTECTIVE_SHOTS to a folder to save what the tests look at.
    fn shot(harness: &mut Harness<'static, App>, name: &str) {
        if let Some(dir) = std::env::var_os("LAGTECTIVE_SHOTS") {
            let path = std::path::Path::new(&dir).join(format!("{name}.png"));
            harness.render().unwrap().save(path).unwrap();
        }
    }

    #[test]
    fn start_screen() {
        for (theme, name) in [
            (ThemePreference::Light, "start-light"),
            (ThemePreference::Dark, "start-dark"),
        ] {
            let mut harness = harness([1120.0, 720.0], theme, 0);
            harness.get_by_label("Start");
            harness.get_by_label("8.8.8.8");
            shot(&mut harness, name);
        }
    }

    #[test]
    fn results_fit_any_window() {
        let dark = ThemePreference::Dark;
        let light = ThemePreference::Light;
        for (size, theme, count, name) in [
            ([1120.0, 720.0], dark, 200, "results-dark"),
            ([1120.0, 720.0], light, 200, "results-light"),
            ([420.0, 660.0], dark, 200, "results-smallest"),
            ([720.0, 860.0], light, 40, "results-narrow"),
            ([1600.0, 900.0], dark, 5000, "results-large"),
        ] {
            let mut harness = harness(size, theme, count);
            harness.get_by_label("Stop");
            harness.get_by_label("Copy");
            shot(&mut harness, name);
        }
    }

    #[test]
    fn not_sent_looks_different_from_lost() {
        for (theme, name) in [
            (ThemePreference::Light, "not-sent-light"),
            (ThemePreference::Dark, "not-sent-dark"),
        ] {
            let mut harness = harness([1120.0, 720.0], theme, 50);
            let session = harness.state_mut().session.as_mut().unwrap();
            let lost = session.stats.lost();
            for i in 0..5 {
                let error = std::io::Error::other("Network is unreachable");
                session.record_result(50.0 + f64::from(i), Err(error));
            }
            assert_eq!(session.stats.lost(), lost);
            assert_eq!(session.losing_streak(), 0);
            harness.run_steps(90);
            shot(&mut harness, name);
        }
    }

    /// A day of pings from every 10 seconds, with two outages and a few hours
    /// in which the computer slept.
    fn day_log(name: &str) -> PathBuf {
        use lagtective_core::{Config, Entry, LogFile, Probe, ProbeResult, Recorder, Target};
        let address = "93.184.215.14".parse().unwrap();
        let target = Target::new("example.com", address);
        let config = Config {
            interval: std::time::Duration::from_secs(10),
            ..Config::default()
        };
        let (_, mut start) = Recorder::start(&target, &config);
        let first = jiff::Timestamp::from_second(1_782_640_800).unwrap();
        if let Entry::Start(start) = &mut start {
            start.time = first;
        }
        let mut entries = vec![start];
        for (i, latency) in latencies(8640).into_iter().enumerate() {
            if (2000..3500).contains(&i) {
                continue;
            }
            let outage = (5000..5040).contains(&i) || (7000..7200).contains(&i);
            let result = match latency {
                Some(ms) if !outage => ProbeResult::Reply {
                    from: address,
                    rtt: std::time::Duration::from_secs_f32(ms / 1000.0),
                    ttl: Some(54),
                    late: false,
                },
                _ => ProbeResult::Unreachable {
                    from: "10.0.0.1".parse().ok(),
                    reason: "Host is unreachable".into(),
                },
            };
            entries.push(Entry::Probe(Probe {
                seq: i as u64 + 1,
                time: first + jiff::SignedDuration::from_secs(10 * i as i64),
                result,
            }));
        }
        let path =
            std::env::temp_dir().join(format!("lagtective-gui-{}-{name}.csv", std::process::id()));
        let file = LogFile::create(&path).unwrap();
        file.write(&target, &entries);
        file.close().unwrap();
        path
    }

    #[test]
    fn an_opened_log_is_shown_whole() {
        let path = day_log("day");
        let session = Session::open(&path);
        std::fs::remove_file(&path).unwrap();
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.get_by_label("Open log");
        harness.state_mut().show_log(session.unwrap());
        harness.run_steps(90);
        // It is a file already, and not running.
        assert!(harness.query_by_label("Save").is_none());
        harness.get_by_label("Start");
        shot(&mut harness, "log-light");
        harness.hover_at(pos2(690.0, 500.0));
        harness.run_steps(60);
        shot(&mut harness, "log-hover");
        harness.set_size(egui::vec2(420.0, 660.0));
        harness.run_steps(90);
        shot(&mut harness, "log-smallest");
    }

    /// A connection that fails behind the first router, and later behind the
    /// second. In between, the first one ignores a few pings.
    fn way() -> Session {
        use lagtective_core::Target;
        let results = |base: f32, lost: &[(usize, usize)]| -> Vec<_> {
            let noise = |i: usize| ((i as f32 * (12.9 + base)).sin() * 43_758.5).fract().abs();
            let result =
                |i| (!lost.iter().any(|l| (l.0..l.1).contains(&i))).then(|| base + 3.0 * noise(i));
            (0..90).map(result).collect::<Vec<_>>()
        };
        // Delays, and the first and last of the way that they show up at.
        let slow = |mut results: Vec<Option<f32>>, delays: &[(usize, f32)]| {
            for (at, ms) in delays {
                results[*at] = results[*at].map(|own| own + ms);
            }
            results
        };
        let host = |ip: &str| Target::new(ip, ip.parse().unwrap());
        let hop = |n, ip: &str| Target::hop(n, ip.parse().unwrap());
        Session::recorded_all(&[
            (
                host("1.1.1.1"),
                slow(
                    results(7.0, &[(45, 52), (76, 79)]),
                    &[(35, 24.0), (39, 31.0), (56, 18.0), (72, 22.0), (84, 41.0)],
                ),
            ),
            (
                host("8.8.8.8"),
                slow(
                    results(12.0, &[(45, 52), (60, 61), (76, 79)]),
                    &[(35, 24.0), (39, 31.0), (72, 22.0), (84, 41.0)],
                ),
            ),
            (
                hop(1, "192.168.1.1"),
                slow(results(1.0, &[(66, 69)]), &[(35, 24.0)]),
            ),
            (
                hop(2, "203.0.113.1"),
                slow(
                    results(4.0, &[(45, 52)]),
                    &[(35, 24.0), (39, 31.0), (63, 60.0), (84, 12.0)],
                ),
            ),
        ])
    }

    #[test]
    fn rows_show_where_delays_and_losses_are() {
        for (theme, name) in [
            (ThemePreference::Light, "bars-light"),
            (ThemePreference::Dark, "bars-dark"),
        ] {
            let mut harness = harness([1120.0, 720.0], theme, 0);
            let session = way();
            harness.state_mut().host.clone_from(&session.host);
            harness.state_mut().session = Some(session);
            harness.run_steps(90);
            shot(&mut harness, name);
        }
    }

    #[test]
    fn a_row_can_be_picked() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().session = Some(way());
        harness.run_steps(90);
        let shown = |h: &Harness<'static, App>| h.state().session.as_ref().unwrap().label();
        assert_eq!(shown(&harness), "1.1.1.1");
        harness.get_by_label("Hop 2").click();
        harness.run_steps(90);
        assert_eq!(shown(&harness), "Hop 2");
        shot(&mut harness, "bars-hop");
        // Pointing at the bars points at the same moment in the graph.
        let name = harness.get_by_label("Hop 1").rect();
        harness.hover_at(pos2(name.right() + 250.0, name.center().y));
        harness.run_steps(60);
        assert!(harness.state().pointed.is_some_and(|p| p.1));
        shot(&mut harness, "bars-pointed");
        harness.hover_at(pos2(name.right() - 20.0, name.center().y));
        harness.run_steps(60);
        assert!(harness.state().pointed.is_none());
        shot(&mut harness, "bars-hint");
        // Dragging the bars moves the graph.
        harness.drag_at(pos2(300.0, name.center().y));
        harness.run_steps(2);
        for i in 0..20 {
            harness.hover_at(pos2(300.0 + 12.0 * i as f32, name.center().y));
            harness.run_steps(1);
        }
        harness.drop_at(pos2(540.0, name.center().y));
        harness.run_steps(60);
        assert_eq!(shown(&harness), "Hop 2");
        harness.get_by_label("Back to live");
    }

    /// What the text under the large number says.
    fn story(harness: &Harness<'static, App>) -> String {
        let app = harness.state();
        let session = app.session.as_ref().unwrap();
        let story = app
            .story(session, app.pointed.map(|p| p.0), true)
            .unwrap()
            .0;
        let parts: Vec<_> = story.into_iter().map(|(text, _)| text).collect();
        parts.concat()
    }

    #[test]
    fn spikes_can_be_gone_to() {
        for (theme, name) in [
            (ThemePreference::Light, "spike-light"),
            (ThemePreference::Dark, "spike-dark"),
        ] {
            let mut harness = harness([1120.0, 720.0], theme, 0);
            harness.state_mut().session = Some(way());
            harness.run_steps(90);
            assert!(harness.query_by_label("Back to live").is_none());
            let mut click = |label: &str| {
                harness.get_by_label(label).click();
                harness.run_steps(60);
                story(&harness)
            };
            // Both stretches added to this one.
            let both = click("Previous spike");
            assert!(both.contains("between hop 1 and hop 2 and +"), "{both}");
            assert!(click("Previous spike").contains("Outage of 3.0 s beyond hop 2"));
            let far = click("Previous spike");
            assert!(far.ends_with("ms beyond hop 2"), "{far}");
            let only = click("Previous spike");
            assert!(only.contains("beyond hop 2, but only to 1.1.1.1"), "{only}");
            click("Previous spike");
            let middle = click("Previous spike");
            assert!(middle.contains("between hop 1 and hop 2"), "{middle}");
            shot(&mut harness, name);
            harness.hover_at(harness.get_by_label("Next spike").rect().center());
            harness.run_steps(60);
            shot(&mut harness, &format!("{name}-hint"));
            harness.get_by_label("Back to live").click();
            harness.run_steps(90);
            assert!(!harness.state().graph.is_away());
        }
    }

    #[test]
    fn keys_go_from_ping_to_ping() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().session = Some(way());
        harness.run_steps(90);
        let at = |h: &Harness<'static, App>| h.state().pointed.map(|p| p.0);
        let mut press = |modifiers, key| {
            harness.key_press_modifiers(modifiers, key);
            harness.run_steps(60);
            at(&harness)
        };
        assert_eq!(press(Modifiers::SHIFT, Key::ArrowLeft), Some(84));
        assert_eq!(press(Modifiers::NONE, Key::ArrowLeft), Some(83));
        assert_eq!(press(Modifiers::NONE, Key::ArrowRight), Some(84));
        assert_eq!(press(Modifiers::SHIFT, Key::ArrowLeft), Some(76));
        assert_eq!(press(Modifiers::SHIFT, Key::ArrowRight), Some(84));
        // Escape only stops once there is nothing else to leave.
        assert_eq!(press(Modifiers::NONE, Key::Escape), None);
        let running = |h: &Harness<'static, App>| h.state().session.as_ref().unwrap().is_active();
        assert!(running(&harness));
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(!running(&harness));
        // In the host field they move the text cursor.
        harness
            .get_by_role(egui::accesskit::Role::TextInput)
            .focus();
        harness.run_steps(2);
        harness.key_press(Key::ArrowLeft);
        harness.run_steps(2);
        assert!(at(&harness).is_none());
    }

    #[test]
    fn a_click_pins_the_moment() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 0);
        harness.state_mut().session = Some(way());
        harness.run_steps(90);
        let place = pos2(400.0, 420.0);
        let away = pos2(400.0, 130.0);
        let click = |h: &mut Harness<'static, App>, away| {
            h.hover_at(place);
            h.run_steps(2);
            h.drag_at(place);
            h.run_steps(1);
            h.drop_at(place);
            h.run_steps(2);
            h.hover_at(away);
            h.run_steps(60);
        };
        click(&mut harness, away);
        let pinned = harness.state().pointed;
        assert!(pinned.is_some());
        shot(&mut harness, "pinned");
        // It stays when another target is shown.
        harness.get_by_label("Hop 1").click();
        harness.run_steps(60);
        harness.hover_at(away);
        harness.run_steps(60);
        assert_eq!(harness.state().pointed, pinned);
        click(&mut harness, away);
        assert_eq!(harness.state().pointed, None);
        // Back to live, which unpinning does by itself if hardly any time has
        // passed. Then there is no button.
        if let Some(button) = harness.query_by_label("Back to live") {
            button.click();
        }
        harness.run_steps(90);
        assert!(!harness.state().graph.is_away());
        // Newer pings lie beyond the edge after a drag, and cannot be pointed
        // at there.
        harness.drag_at(pos2(300.0, 420.0));
        harness.run_steps(2);
        for i in 0..20 {
            harness.hover_at(pos2(300.0 + 12.0 * i as f32, 420.0));
            harness.run_steps(1);
        }
        harness.drop_at(pos2(540.0, 420.0));
        harness.run_steps(90);
        shot(&mut harness, "beyond-edge");
        harness.hover_at(pos2(725.0, 420.0));
        harness.run_steps(5);
        let (_, end) = harness.state().graph.in_view();
        let session = harness.state().session.as_ref().unwrap();
        let pointed = harness.state().pointed.map(|p| session.samples[p.0].sent);
        assert!(session.samples.last().unwrap().sent > end + 1.0);
        assert!(pointed.is_none_or(|sent| sent <= end + 0.1), "{pointed:?}");
    }

    #[test]
    #[ignore = "needs an internet connection"]
    fn routers_are_found_while_pinging() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().host = "1.1.1.1, 8.8.8.8".into();
        let ctx = harness.ctx.clone();
        harness.state_mut().start(&ctx);
        let session = |h: &Harness<'static, App>| {
            let session = h.state().session.as_ref().unwrap();
            let routers = session.tracks.iter().filter(|t| t.hop.is_some());
            let least = session.tracks.iter().map(|t| t.samples.len()).min();
            (routers.count(), least.unwrap())
        };
        let begin = std::time::Instant::now();
        while begin.elapsed().as_secs() < 15 {
            harness.run_steps(1);
            std::thread::sleep(std::time::Duration::from_millis(10));
            if session(&harness).0 > 0 && session(&harness).1 >= 5 {
                break;
            }
        }
        shot(&mut harness, "bars-real");
        let (routers, pings) = session(&harness);
        assert!(
            routers > 0 && pings >= 5,
            "{routers} routers, {pings} pings"
        );
        harness.get_by_label("1.1.1.1");
        harness.get_by_label("Hop 2");
    }

    #[test]
    fn small_windows_have_the_rows_or_the_text() {
        for (size, name) in [
            ([860.0, 660.0], "bars-low"),
            ([600.0, 900.0], "bars-narrow"),
            ([420.0, 660.0], "bars-smallest"),
        ] {
            let mut harness = harness(size, ThemePreference::Dark, 0);
            harness.state_mut().session = Some(way());
            harness.run_steps(90);
            shot(&mut harness, name);
            harness.get_by_label("Previous spike").click();
            harness.run_steps(60);
            assert!(story(&harness).contains("beyond hop 2"));
            shot(&mut harness, &format!("{name}-spike"));
        }
    }

    #[test]
    fn a_file_that_is_no_log_is_reported() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 0);
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml");
        let ctx = harness.ctx.clone();
        harness.state_mut().read_log(&ctx, Some(path));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        while harness.state().problem.is_none() && std::time::Instant::now() < deadline {
            harness.run_steps(1);
        }
        let problem = harness.state().problem.clone().unwrap();
        assert!(
            problem.starts_with("Couldn’t open “Cargo.toml”"),
            "{problem}"
        );
        shot(&mut harness, "log-problem");
    }

    fn scroll(harness: &mut Harness<'static, App>, points: f32) {
        harness.event(egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta: vec2(0.0, points),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: Modifiers::NONE,
        });
        harness.run_steps(60);
    }

    #[test]
    fn a_scrolled_log_offers_the_way_back() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 200);
        assert!(harness.query_by_label("Back to newest").is_none());
        harness.hover_at(pos2(950.0, 400.0));
        scroll(&mut harness, -2000.0);
        shot(&mut harness, "log-scrolled");
        harness.get_by_label("Back to newest").click();
        harness.run_steps(90);
        assert!(harness.query_by_label("Back to newest").is_none());
        let session = harness.state().session.as_ref().unwrap();
        let newest = session.time_of(session.samples.last().unwrap());
        harness.get_by_label_contains(&newest);
    }

    #[test]
    fn moving_the_log_from_the_graph_offers_the_way_back() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 2000);
        let offered = |h: &Harness<'static, App>| h.query_by_label("Back to newest").is_some();
        let away = pos2(500.0, 130.0);
        // Pointing at an older ping scrolls the log to it.
        harness.hover_at(pos2(150.0, 500.0));
        harness.run_steps(60);
        assert!(offered(&harness));
        harness.hover_at(away);
        harness.run_steps(90);
        assert!(!offered(&harness));
        // So does zooming, and then pointing somewhere.
        harness.hover_at(pos2(150.0, 500.0));
        scroll(&mut harness, -300.0);
        assert!(offered(&harness));
        // And panning, once the pointer rests on an older ping.
        harness.drag_at(pos2(300.0, 500.0));
        harness.run_steps(2);
        for i in 0..20 {
            harness.hover_at(pos2(300.0 + 20.0 * i as f32, 500.0));
            harness.run_steps(1);
        }
        harness.drop_at(pos2(680.0, 500.0));
        harness.hover_at(pos2(600.0, 500.0));
        harness.run_steps(90);
        assert!(offered(&harness));
    }

    #[test]
    fn the_save_button_tells_what_is_on_disk() {
        let path =
            std::env::temp_dir().join(format!("lagtective-gui-{}-icon.csv", std::process::id()));
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 40);
        harness.hover_at(pos2(1056.0, 122.0));
        harness.run_steps(60);
        shot(&mut harness, "save-hint");
        let session = harness.state().session.as_ref().unwrap();
        session.save_to(path.clone());
        harness.run_steps(60);
        harness.get_by_label("Saving");
        harness.state().session.as_ref().unwrap().write_more();
        for frame in 0..5 {
            harness.run_steps(if frame == 0 { 1 } else { 5 });
            shot(&mut harness, &format!("writing-{frame}"));
        }
        harness.key_press(Key::Escape);
        harness.run_steps(90);
        harness.get_by_label("Saved");
        shot(&mut harness, "saved");
        harness.get_by_label("Copy").click();
        harness.run_steps(30);
        harness.get_by_label("Copied");
        shot(&mut harness, "copied");
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn graph_and_log_point_at_the_same_ping() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 200);
        harness.hover_at(pos2(300.0, 500.0));
        harness.run_steps(60);
        let (index, on_graph) = harness.state().pointed.unwrap();
        assert!(on_graph);
        let session = harness.state().session.as_ref().unwrap();
        let time = session.time_of(&session.samples[index]);
        // The log scrolled there by itself.
        harness.get_by_label_contains(&time);
        shot(&mut harness, "hover");
    }

    #[test]
    fn zoom_pan_and_return_to_live() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 2000);
        harness.get_by_label("10 min").click();
        harness.run_steps(90);
        shot(&mut harness, "ten-minutes");
        assert!(harness.query_by_label("Back to live").is_none());
        harness.drag_at(pos2(300.0, 500.0));
        harness.run_steps(2);
        for i in 0..20 {
            harness.hover_at(pos2(300.0 + 12.0 * i as f32, 500.0));
            harness.run_steps(1);
        }
        harness.drop_at(pos2(540.0, 500.0));
        harness.run_steps(60);
        shot(&mut harness, "panned");
        harness.get_by_label("Back to live").click();
        harness.run_steps(90);
        assert!(harness.query_by_label("Back to live").is_none());
    }

    #[test]
    fn stopping_and_empty_input() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 30);
        harness.key_press(Key::Escape);
        harness.run_steps(60);
        assert!(harness.state().session.as_ref().unwrap().phase == Phase::Stopped);
        shot(&mut harness, "stopped");
        harness.state_mut().host.clear();
        harness.run_steps(2);
        harness.get_by_label("Start").click();
        harness.run_steps(2);
        assert!(harness.state().problem.is_some());
        shot(&mut harness, "problem");
    }
}
