//! The window: layout, input, and everything that is not graph or log.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{
    self, Align2, Color32, Galley, Id, Key, KeyboardShortcut, Modifiers, Rect, Stroke, StrokeKind,
    TextEdit, ThemePreference, Ui, ViewportCommand, epaint::text::LayoutJob, pos2,
    text::TextFormat, text::TextWrapping, vec2,
};
use lagtective_core::common_hosts;
use mundy::{ColorScheme, Interest, Preferences, ReducedMotion, Subscription};
use serde::{Deserialize, Serialize};

use crate::background::{self, Starting};
use crate::dialog::Dialogs;
use crate::graph::Graph;
use crate::icons;
use crate::instance::{Instance, Listener, Wish};
use crate::keys::{Keys, State};
use crate::library::{Did, Library};
use crate::motion::{Motion, SMOOTH, SNAPPY, Spring, lerp};
use crate::panel::Panel;
use crate::recordings;
use crate::session::{Handover, Missing, Phase, Session, format_ms, parse_hosts};
use crate::settings::Settings;
use crate::stretches::{self, Text, Tone};
use crate::theme::{self, Palette};
use crate::widgets::{
    Icon, IconButton, Picked, RollingText, RunButton, Segment, Segmented, Suggestion, Surface,
    TextButton, pill,
};

const MARGIN: f32 = 20.0;
const FOCUS_HOST: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::L);
const OPEN_LOG: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::O);
const SETTINGS: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::Comma);
const BACKGROUND: KeyboardShortcut = KeyboardShortcut::new(Modifiers::COMMAND, Key::B);
/// How long the answer for a new mark is shown, in seconds.
const ANSWER: f64 = 10.0;
const MAX_RECENT: usize = 4;

/// What is remembered between runs.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Saved {
    theme: ThemePreference,
    recent: Vec<String>,
    settings: Settings,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            theme: ThemePreference::System,
            recent: Vec::new(),
            settings: Settings::default(),
        }
    }
}

impl Saved {
    fn load(storage: &dyn eframe::Storage) -> Self {
        let saved: Self = eframe::get_value(storage, eframe::APP_KEY).unwrap_or_default();
        let settings = saved.settings.checked();
        Self { settings, ..saved }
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

/// How the program was started.
pub enum Begin {
    /// By the user.
    Fresh(Option<Listener>, Wish),
    /// To go on with what the icon in the tray did.
    Resume,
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
    /// The mark the pointer is on, or that is pinned.
    pointed_mark: Option<usize>,
    /// Listens for the shortcut in all programs, while pinging.
    keys: Option<Keys>,
    /// Not in tests, as they would take the keys from whoever is working.
    listens: bool,
    /// Whether it was said that the shortcut does not work.
    told_keys: bool,
    /// The other process, while it starts.
    leaving: Option<Starting>,
    /// What another process left to go on with.
    resuming: Option<Receiver<Option<Handover>>>,
    library: Library,
    /// Not in tests, and not while another process has the pings.
    instance: Option<Instance>,
    /// To the front, as the program was started again.
    coming: bool,

    graph: Graph,
    panel: Panel,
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
    open_settings: IconButton,
    home: IconButton,
    home_shown: Spring,
    /// With its name, or only the icon if there is no room for that.
    to_background: (TextButton, IconButton),
    background_shown: Spring,
    dialogs: Dialogs,
    suggestions: Vec<Suggestion>,
    latency: RollingText,
    last_shown: f32,
    /// The large number is about another moment than the newest.
    looking_back: bool,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, begin: Begin) -> Self {
        let saved = cc.storage.map(Saved::load).unwrap_or_default();
        let mut app = Self::with(&cc.egui_ctx, saved);
        app.watch_system(&cc.egui_ctx);
        app.listens = true;
        app.library = Library::new(app.recordings_dir());
        app.library.refresh(&cc.egui_ctx);
        let (listener, wish) = match begin {
            Begin::Fresh(listener, wish) => (listener, Some(wish)),
            Begin::Resume => (None, None),
        };
        if let Some(wish) = wish {
            app.be_there(&cc.egui_ctx, listener);
            if wish == Wish::Window {
                // Ready to type.
                cc.egui_ctx
                    .memory_mut(|m| m.request_focus(Id::unique("host")));
            } else if matches!(wish, Wish::Hosts(_)) {
                // Opened for one host: go straight to the results.
                app.open.jump(1.0);
            }
            app.fulfil(&cc.egui_ctx, wish);
        } else {
            let (tx, rx) = channel();
            app.resuming = Some(rx);
            app.open.jump(1.0);
            let ctx = cc.egui_ctx.clone();
            thread::spawn(move || {
                _ = tx.send(background::take_over());
                ctx.request_repaint();
            });
        }
        app
    }

    fn recordings_dir(&self) -> Option<PathBuf> {
        let chosen = self.saved.settings.folder.clone();
        chosen.or_else(recordings::dir)
    }

    /// From now on, starting the program again brings this window to the front.
    fn be_there(&mut self, ctx: &egui::Context, listener: Option<Listener>) {
        let ctx = ctx.clone();
        let wake = move || ctx.request_repaint();
        self.instance = Some(Instance::new(listener, wake));
    }

    fn fulfil(&mut self, ctx: &egui::Context, wish: Wish) {
        match wish {
            Wish::Window => {}
            Wish::Log(path) => self.read_log(ctx, Some(path)),
            Wish::Hosts(hosts) => {
                self.host = hosts;
                // No need to begin again with the same.
                if !self.is_pinging_field() {
                    self.start(ctx);
                }
            }
        }
    }

    fn come_to_front(&mut self, ctx: &egui::Context) {
        if ctx.input(|i| i.viewport().minimized) == Some(true) {
            ctx.send_viewport_cmd(ViewportCommand::Minimized(false));
            // A minimized window cannot get the focus, so that comes next.
            ctx.request_repaint();
            return;
        }
        self.coming = false;
        ctx.send_viewport_cmd(ViewportCommand::Focus);
        // Wayland lets no window come to the front by itself.
        let attention = egui::UserAttentionType::Informational;
        ctx.send_viewport_cmd(ViewportCommand::RequestUserAttention(attention));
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
            pointed_mark: None,
            keys: None,
            listens: false,
            told_keys: false,
            leaving: None,
            resuming: None,
            library: Library::new(None),
            instance: None,
            coming: false,
            graph: Graph::default(),
            panel: Panel::default(),
            dark: None,
            applied: None,
            open: Spring::new(0.0),
            focus: Spring::new(0.0),
            notice: Spring::new(0.0),
            run: RunButton::default(),
            themes: Segmented::default(),
            open_log: IconButton::default(),
            open_settings: IconButton::default(),
            home: IconButton::default(),
            home_shown: Spring::new(0.0),
            to_background: Default::default(),
            background_shown: Spring::new(0.0),
            dialogs: Dialogs::default(),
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
        self.graph.make_room(self.saved.settings.interval);
        self.panel.restart();
        self.latency = RollingText::default();
        let settings = &self.saved.settings;
        self.keys = None;
        let folder = self.library.dir();
        self.session = Some(Session::start(host, settings, folder, ctx));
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

    fn open_settings(&mut self, ctx: &egui::Context) {
        // Without results the host field is what comes next.
        let next = self.session.is_none().then_some(Id::unique("host"));
        self.dialogs.open_settings(ctx, &self.saved.settings, next);
    }

    fn show_log(&mut self, session: Session) {
        self.host.clone_from(&session.host);
        self.problem = None;
        self.pointed = None;
        self.graph.restart();
        if session.is_active() {
            self.graph.make_room(session.interval);
            self.graph.bars.open_now();
        } else {
            self.graph.show_all(&session);
        }
        self.panel.restart();
        self.latency = RollingText::default();
        self.session = Some(session);
    }

    /// Back to the start screen, unless that would lose something.
    fn go_home(&mut self, ctx: &egui::Context) {
        self.session = None;
        self.problem = None;
        self.pointed = None;
        self.library.refresh(ctx);
        ctx.memory_mut(|m| m.request_focus(Id::unique("host")));
    }

    /// Listen for the shortcut as long as there are pings.
    fn listen(&mut self, ctx: &egui::Context) {
        let shortcut = self.saved.settings.shortcut;
        self.graph.shortcut = shortcut.label();
        let session = self.session.as_ref().filter(|s| s.is_active());
        // The keys for a new shortcut may be the same as those of the old one.
        let session = session.filter(|_| !self.dialogs.is_capturing());
        let Some(session) = session else {
            self.keys = None;
            return;
        };
        // The window hears what the system does not tell.
        if ctx.input_mut(|input| shortcut.consume(input)) {
            session.marker().mark();
        }
        if !self.listens || self.keys.as_ref().is_some_and(|k| k.shortcut == shortcut) {
            return;
        }
        // Frees the old ones first.
        self.keys = None;
        let marker = session.marker();
        self.keys = Some(Keys::listen(shortcut, move || marker.mark()));
        self.told_keys = false;
    }

    /// Start the icon in the tray. The rest happens once it is there.
    fn run_in_background(&mut self, ctx: &egui::Context) {
        let ready = |s: &Session| s.phase == Phase::Running && !s.samples.is_empty();
        let Some(session) = self.session.as_ref().filter(|s| ready(s)) else {
            return;
        };
        if self.leaving.is_some() {
            return;
        }
        // Also if nothing is recorded otherwise.
        session.record_now();
        if session.file().is_none() {
            let problem = session.record_problem();
            let problem = problem
                .unwrap_or("Couldn’t record, which it needs to run in the background.".to_owned());
            self.problem = Some(problem);
            return;
        }
        self.problem = None;
        let ctx = ctx.clone();
        self.leaving = Some(background::launch(background::TRAY, None, move || {
            ctx.request_repaint()
        }));
    }

    /// Hand over the pings and close, once the other process is ready.
    fn leave(&mut self, ctx: &egui::Context) {
        let Some(Ok(result)) = self.leaving.as_ref().map(Receiver::try_recv) else {
            return;
        };
        self.leaving = None;
        let session = self.session.as_mut().filter(|s| s.is_active());
        let Some(session) = session else { return };
        let successor = match result {
            Ok(successor) => successor,
            Err(problem) => {
                self.problem = Some(format!("Couldn’t run in the background: {problem}."));
                return;
            }
        };
        let Some(mut handover) = session.hand_over() else {
            self.problem = Some("Couldn’t run in the background: the recording failed.".to_owned());
            return;
        };
        handover.settings.shortcut = self.saved.settings.shortcut;
        self.keys = None;
        self.instance = None;
        if successor.give(&handover).is_ok() {
            ctx.send_viewport_cmd(ViewportCommand::Close);
        } else {
            self.be_there(ctx, None);
            self.resume(ctx, &handover);
            self.problem = Some("Couldn’t run in the background: it ended right away.".to_owned());
        }
    }

    /// Go on with what another process did.
    fn resume(&mut self, ctx: &egui::Context, handover: &Handover) {
        self.keys = None;
        match Session::resume(handover, ctx) {
            Ok(session) => self.show_log(session),
            Err(problem) => {
                self.host.clone_from(&handover.host);
                self.problem = Some(format!("Couldn’t open the recording: {problem}."));
            }
        }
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
                .hint_text(egui::RichText::new("Hosts or IP addresses").color(palette.muted))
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

        // The example comes first, as it shows that several can be given.
        let common = common_hosts(self.saved.settings.family());
        let example = common.join(" ");
        let mut hosts = vec![example.clone()];
        let recent = self.saved.recent.iter();
        hosts.extend(recent.filter(|h| **h != example).cloned());
        for host in common {
            if hosts.len() < MAX_RECENT && !hosts.iter().any(|h| h == host) {
                hosts.push(host.to_owned());
            }
        }
        // Leave out what does not fit on one line.
        const GAP: f32 = 8.0;
        let mut left = field.width() + GAP;
        let fits = |host: &String| {
            let width = Suggestion::width(ui, host) + GAP;
            let fits = width <= left;
            left -= if fits { width } else { 0.0 };
            fits
        };
        hosts.retain(fits);
        let total = field.width() - left;

        // Each keeps its state when another one goes.
        let mut known = std::mem::take(&mut self.suggestions);
        for host in &hosts {
            let at = known.iter().position(|s| s.hosts == *host);
            let suggestion = match at {
                Some(at) => known.swap_remove(at),
                None => Suggestion::new(host),
            };
            self.suggestions.push(suggestion);
        }

        let below = if self.problem.is_some() { 52.0 } else { 20.0 };
        let middle = pos2(field.center().x, field.bottom() + below + 17.0);
        let mut x = -total / 2.0;
        let mut picked = None;
        for (i, suggestion) in self.suggestions.iter_mut().enumerate() {
            let hosts = &suggestion.hosts;
            let size = vec2(Suggestion::width(ui, hosts), 34.0);
            // Removing one that is always there would not make it go away.
            let removable = *hosts != example && !common.contains(&hosts.as_str());
            if let Some(what) = suggestion.show(ui, middle, x, size, removable, palette, motion) {
                picked = Some((i, what));
            }
            x += size.x + GAP;
        }
        match picked {
            Some((i, Picked::Chosen)) => {
                self.host.clone_from(&self.suggestions[i].hosts);
                self.start(ui.ctx());
            }
            Some((i, Picked::Removed)) => {
                let gone = self.suggestions.remove(i).hosts;
                self.saved.recent.retain(|h| *h != gone);
                // The keyboard goes on with the one that takes its place.
                let next = self.suggestions.get(i).or(self.suggestions.last());
                if let Some(next) = next
                    && ui.memory(|m| m.has_focus(Suggestion::id(ui, &gone)))
                {
                    let next = Suggestion::id(ui, &next.hosts);
                    ui.memory_mut(|m| m.request_focus(next));
                }
                ui.request_repaint();
            }
            None => {}
        }
    }

    /// Where a delay or loss at the moment that is pointed at came from, or
    /// else the last outage in view. The short version is for when the first
    /// does not fit.
    fn story(&self, session: &Session, moment: Option<usize>, wide: bool) -> Option<(Text, Text)> {
        let new = session.marks.last();
        let new =
            new.filter(|mark| session.phase == Phase::Running && session.now() - mark.at < ANSWER);
        let mark = match self.pointed_mark {
            Some(mark) => session.marks.get(mark),
            None => new.filter(|_| moment.is_none()),
        };
        if let Some(mark) = mark {
            let answer = stretches::answer(session, mark);
            let time = session.time_of_mark(mark);
            let mut full = vec![(format!("Lag marked {time} · "), Tone::Quiet)];
            full.extend(answer.iter().cloned());
            return Some((full, answer));
        }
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
        let outage = stretches::last_outage(session, self.graph.in_view())?;
        Some((outage.clone(), outage))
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
            (Phase::Stopped, _) => match session.finished() {
                Some(1) => "Stopped after 1 ping, as set".to_owned(),
                Some(count) => format!("Stopped after {count} pings, as set"),
                None => "Stopped".to_owned(),
            },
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
        let over_log = self.panel.log.over_mark.map(|over| over.0);
        let from_log = pointed.filter(|p| !p.1).map(|p| p.0);
        let from_graph = pointed.filter(|p| p.1).map(|p| p.0);
        let on_graph = self.graph.show(
            ui, graph, session, arrived, from_log, over_log, palette, motion,
        );
        let over_graph = self.graph.over_mark;
        let pinned_mark = self
            .graph
            .pinned_mark(session)
            .filter(|_| on_graph.is_none());
        let on_log = self.panel.show(
            ui,
            log,
            session,
            arrived,
            from_graph,
            over_graph.or(pinned_mark),
            palette,
            motion,
        );
        if let Some((mark, true)) = self.panel.log.over_mark {
            self.graph.toggle_mark(session, mark);
        }
        let over_log = self.panel.log.over_mark.map(|over| over.0);
        let pinned_mark = pinned_mark.filter(|_| on_log.is_none());
        let pointed_mark = over_graph.or(over_log).or(pinned_mark);
        if self.pointed_mark != pointed_mark {
            self.pointed_mark = pointed_mark;
            ui.request_repaint();
        }
        if self.panel.log.went_to_newest() {
            self.graph.unpin();
        }
        if let Some(time) = self.panel.asked.take() {
            self.graph.go_to(session.seconds_at(time));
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
            self.panel.log.restart();
            self.latency = RollingText::default();
            ui.request_repaint();
        }
        if std::mem::take(&mut self.graph.marked)
            && let Some(session) = &self.session
        {
            session.marker().mark();
        }
        if self.pointed != pointed {
            // The other half only learns about it in the next frame.
            ui.request_repaint();
        }
    }
}

/// For the middle of a sentence.
fn lower(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_lowercase());
    first.into_iter().chain(chars).collect()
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
    /// Also called while the window is minimized.
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let requests = self.instance.iter().flat_map(Instance::requests);
        for request in requests.collect::<Vec<_>>() {
            self.coming = true;
            self.fulfil(ctx, request.wish);
        }
        if self.coming {
            self.come_to_front(ctx);
        }
    }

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
        if let Some(Ok(result)) = self.opening.as_ref().map(Receiver::try_recv) {
            self.opening = None;
            match result {
                Ok(session) => self.show_log(session),
                Err(problem) => self.problem = Some(problem),
            }
        }
        if let Some(problem) = self.session.as_ref().and_then(Session::record_problem) {
            self.problem = Some(problem);
        }
        if let Some(Ok(handover)) = self.resuming.as_ref().map(Receiver::try_recv) {
            self.resuming = None;
            match handover {
                Some(mut handover) => {
                    let wish = std::mem::take(&mut handover.wish);
                    self.be_there(&ctx, None);
                    self.resume(&ctx, &handover);
                    self.fulfil(&ctx, wish);
                }
                // It changed its mind.
                None => ctx.send_viewport_cmd(ViewportCommand::Close),
            }
        }
        self.leave(&ctx);
        self.listen(&ctx);
        if let Some(State::Failed(why)) = self.keys.as_ref().map(Keys::state)
            && !self.told_keys
        {
            self.told_keys = true;
            let keys = self.saved.settings.shortcut.label();
            let problem = format!("{keys} only works in this window: {}.", lower(&why));
            self.problem.get_or_insert(problem);
        }
        let dropped = ctx.input(|i| i.raw.dropped_files.first().map(|f| f.path().to_owned()));
        if dropped.is_some() {
            self.read_log(&ctx, dropped);
        }
        // While a dialog is open, the keyboard belongs to that.
        let keys = !self.dialogs.is_open();
        if keys && ctx.input_mut(|i| i.consume_shortcut(&FOCUS_HOST)) {
            ctx.memory_mut(|m| m.request_focus(Id::unique("host")));
        }
        if keys && ctx.input_mut(|i| i.consume_shortcut(&OPEN_LOG)) {
            self.read_log(&ctx, None);
        }
        if keys && ctx.input_mut(|i| i.consume_shortcut(&BACKGROUND)) {
            self.run_in_background(&ctx);
        }
        if keys && ctx.input_mut(|i| i.consume_shortcut(&SETTINGS)) {
            self.open_settings(&ctx);
        }
        if keys
            && ctx.input(|i| i.key_pressed(Key::Escape))
            && let Some(session) = &mut self.session
        {
            // First back to what is live, so that a look back can be ended
            // without ending the pings.
            if self.graph.is_away() {
                self.graph.go_live();
            } else if session.is_active() {
                session.stop();
            } else if session.is_safe() {
                self.go_home(&ctx);
            }
        }
        // Arrow keys belong to whatever has the focus.
        if keys
            && let Some(session) = &self.session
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
        let results = self.session.is_some() || self.resuming.is_some();
        let target = f64::from(u8::from(results));
        let open = self.open.toward(target, &motion, 0.45);

        let themes = Rect::from_min_size(
            pos2(window.right() - MARGIN - 114.0, window.top() + MARGIN + 6.0),
            vec2(114.0, 36.0),
        );
        let width = (window.width() - 2.0 * MARGIN).min(540.0);
        // The recordings need room below it.
        let up = lerp(0.02, 0.16, self.library.step(&motion));
        let centered = Rect::from_center_size(
            window.center() + vec2(0.0, -window.height() * up),
            vec2(width, 52.0),
        );
        // In a narrow window the host field needs the room.
        let open_size = themes.height();
        let has_room = window.width() >= 560.0;
        let left_of_themes = if has_room {
            3.0 * (open_size + 8.0) + 12.0
        } else {
            16.0
        };
        let pinging = self.session.as_ref();
        let pinging = pinging.is_some_and(|s| s.phase == Phase::Running && !s.samples.is_empty());
        let game = f64::from(u8::from(pinging));
        let game = self
            .background_shown
            .toward(game, &motion, SNAPPY)
            .clamp(0.0, 1.0);
        let mut right = themes.left() - left_of_themes;
        if !has_room {
            // “Run in background” takes the place of the theme switch.
            right = lerp(right, window.right() - MARGIN - open_size - 12.0, game);
        }
        let docked = Rect::from_min_max(
            window.min + vec2(MARGIN, MARGIN),
            pos2(
                right.min(window.left() + MARGIN + 460.0),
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
            if open <= 0.0 {
                let top = field.bottom() + if self.problem.is_some() { 134.0 } else { 102.0 };
                let area = Rect::from_x_y_ranges(field.x_range(), top..=window.bottom() - 12.0);
                match self.library.show(ui, area, &palette, &motion) {
                    Some(Did::Open(path)) => self.read_log(&ctx, Some(path)),
                    Some(Did::Fail(problem)) => self.problem = Some(problem),
                    None => {}
                }
            }
        }
        self.command_bar(ui, field, &palette, &motion);
        let shown = if has_room { 1.0 } else { 1.0 - open * 2.0 };
        if shown > 0.0 {
            // From the theme switch to the left.
            let place = |i: f32| {
                let right = themes.left() - 8.0 - i * (open_size + 8.0);
                Rect::from_x_y_ranges(right - open_size..=right, themes.y_range())
            };
            let tonal = Surface::Tonal;
            if self
                .open_log
                .show(
                    ui,
                    place(1.0),
                    "Open log",
                    tonal,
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
            if self
                .open_settings
                .show(
                    ui,
                    place(0.0),
                    "Settings",
                    tonal,
                    shown,
                    &palette,
                    &motion,
                    icons::gear,
                )
                .on_hover_text("Settings (Ctrl+,)")
                .clicked()
            {
                self.open_settings(&ctx);
            }
            let over = self.session.as_ref().is_some_and(|s| !s.is_active());
            let there = f64::from(u8::from(over && has_room));
            let there = self.home_shown.toward(there, &motion, SNAPPY);
            if there > 0.01
                && self
                    .home
                    .show(
                        ui,
                        place(2.0),
                        "Back to start",
                        tonal,
                        there,
                        &palette,
                        &motion,
                        icons::home,
                    )
                    .on_hover_text("Back to the start screen")
                    .clicked()
            {
                self.go_home(&ctx);
            }
        }
        let shown = if has_room { 1.0 } else { 1.0 - game * 2.0 };
        if shown > 0.0 {
            ui.scope(|ui| {
                ui.set_opacity(shown);
                self.theme_switch(ui, themes, &palette, &motion);
            });
        }
        let shown = game * open;
        if shown > 0.01 {
            // Left of the others, where home is when nothing is pinged.
            let label = "Run in background";
            let right = if has_room {
                themes.left() - 2.0 * (open_size + 8.0) - 8.0
            } else {
                themes.right()
            };
            let place = |width: f32| {
                let x = right - width..=right;
                Rect::from_x_y_ranges(x, themes.y_range())
            };
            let named = place(TextButton::width(ui, label));
            let (text, icon) = &mut self.to_background;
            let response = if has_room && field.right() + 12.0 <= named.left() {
                text.show(ui, named, label, label, shown, &palette, &motion)
            } else {
                let place = place(open_size);
                let (on, draw) = (Surface::Tonal, icons::to_background);
                icon.show(ui, place, label, on, shown, &palette, &motion, draw)
            };
            let hint = "Close this window and keep pinging, with an icon in the tray (Ctrl+B)";
            if response.on_hover_text(hint).clicked() {
                self.run_in_background(&ctx);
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
        let state = self.keys.as_ref().map(Keys::state).unwrap_or_default();
        if let Some(settings) = self.dialogs.show(&ctx, &state, &palette, &motion) {
            let moved = settings.folder != self.saved.settings.folder;
            self.saved.settings = settings;
            if moved {
                self.library = Library::new(self.recordings_dir());
                self.library.refresh(&ctx);
                if let Some(session) = &mut self.session {
                    session.set_folder(self.library.dir());
                }
            }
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
        // Whoever starts it now gets a new one.
        self.instance = None;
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
    use crate::panel::Tab;
    use crate::settings::IpVersion;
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
                    settings: Settings::default(),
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

    fn open_log_tab(harness: &mut Harness<'static, App>) {
        harness.get_by_label("Log").click();
        harness.run_steps(60);
        assert!(harness.state().panel.tab == Tab::Log);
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
            harness.get_by_label("1.1.1.1 8.8.8.8");
            shot(&mut harness, name);
        }
    }

    /// What the first version saved.
    #[test]
    fn older_settings_can_be_read() {
        #[derive(Default)]
        struct Memory(std::collections::HashMap<String, String>);
        impl eframe::Storage for Memory {
            fn get_string(&self, key: &str) -> Option<String> {
                self.0.get(key).cloned()
            }
            fn set_string(&mut self, key: &str, value: String) {
                self.0.insert(key.to_owned(), value);
            }
            fn remove_string(&mut self, key: &str) {
                self.0.remove(key);
            }
            fn flush(&mut self) {}
        }
        let mut memory = Memory::default();
        let mut load = |text: &str| {
            eframe::Storage::set_string(&mut memory, eframe::APP_KEY, text.to_owned());
            Saved::load(&memory)
        };
        let saved = load("(theme:Dark,recent:[\"example.com\"])");
        assert_eq!(saved.theme, ThemePreference::Dark);
        assert_eq!(saved.recent, ["example.com"]);
        assert_eq!(saved.settings, Settings::default());
        // Some that are missing, and one outside the limits.
        let saved = load("(recent:[\"a.example\"],settings:(size:100))");
        assert_eq!(saved.settings.size, 100);
        let saved = load("(recent:[\"a.example\"],settings:(ttl:0))");
        assert_eq!(saved.settings, Settings::default());
        assert_eq!(saved.recent, ["a.example"]);
    }

    /// The suggestions from left to right.
    fn suggestions(harness: &Harness<'static, App>) -> Vec<String> {
        let suggestions = harness.state().suggestions.iter();
        suggestions.map(|s| s.hosts.clone()).collect()
    }

    #[test]
    fn recent_hosts_can_be_removed() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().saved.recent = vec!["a.example".into(), "b.example".into()];
        harness.run_steps(60);
        let example = "1.1.1.1 8.8.8.8";
        let common = "1.1.1.1";
        assert_eq!(
            suggestions(&harness),
            [example, "a.example", "b.example", common]
        );
        // What is always there has no cross.
        harness.get_by_label(example).hover();
        harness.run_steps(60);
        assert!(harness.query_by_label_contains("Remove").is_none());
        let before = harness.get_by_label("a.example").rect();
        harness.get_by_label("a.example").hover();
        harness.run_steps(60);
        assert_eq!(harness.get_by_label("a.example").rect(), before);
        shot(&mut harness, "recent-cross");
        harness.get_by_label("Remove a.example").click();
        harness.run_steps(60);
        assert_eq!(
            suggestions(&harness),
            [example, "b.example", common, "8.8.8.8"]
        );
        assert!(harness.state().session.is_none());

        // The same with the keyboard, which goes on with the next one.
        harness.state_mut().saved.recent.push("c.example".into());
        harness.run_steps(60);
        harness.get_by_label("b.example").focus();
        harness.run_steps(60);
        harness.get_by_label("Remove b.example");
        shot(&mut harness, "recent-focus");
        for _ in 0..2 {
            harness.key_press(Key::Delete);
            harness.run_steps(60);
        }
        assert!(harness.state().saved.recent.is_empty());
        assert_eq!(suggestions(&harness), [example, common, "8.8.8.8"]);
        // And does nothing to those that stay.
        harness.key_press(Key::Delete);
        harness.run_steps(60);
        assert_eq!(suggestions(&harness).len(), 3);
        assert!(harness.get_by_label(common).is_focused());
    }

    #[test]
    fn the_examples_have_the_ip_version_that_is_set() {
        let mut harness = harness([420.0, 660.0], ThemePreference::Dark, 0);
        harness.state_mut().saved.settings.ip = IpVersion::V6;
        harness.run_steps(60);
        let example = "2606:4700:4700::1111 2001:4860:4860::8888";
        assert_eq!(suggestions(&harness)[0], example);
        shot(&mut harness, "start-ipv6");
    }

    fn press(harness: &mut Harness<'static, App>, modifiers: Modifiers, key: Key) {
        harness.key_press_modifiers(modifiers, key);
        harness.run_steps(60);
    }

    fn type_text(harness: &mut Harness<'static, App>, text: &str) {
        harness.event(egui::Event::Text(text.to_owned()));
        harness.run_steps(60);
    }

    #[test]
    fn dialogs_fit_any_window() {
        let dark = ThemePreference::Dark;
        let light = ThemePreference::Light;
        for (size, theme, samples, name) in [
            ([1120.0, 720.0], light, 200, "light"),
            ([1120.0, 720.0], dark, 200, "dark"),
            ([420.0, 660.0], light, 0, "smallest-light"),
            ([420.0, 660.0], dark, 0, "smallest-dark"),
            // As with a larger zoom.
            ([420.0, 400.0], dark, 0, "low"),
        ] {
            let mut harness = harness(size, theme, samples);
            harness.get_by_label("Settings").click();
            harness.run_steps(60);
            harness.get_by_label("Interval");
            shot(&mut harness, &format!("settings-{name}"));
            harness.get_by_label("About").click();
            harness.run_steps(60);
            harness.get_by_label("Apps by Lani");
            shot(&mut harness, &format!("about-{name}"));
            for label in ["Third-party licenses", "Claude", "Orbit Culture"] {
                let rect = harness.get_by_label(label).rect();
                assert!(rect.left() >= 20.0 && rect.right() <= size[0] - 20.0);
            }
        }
    }

    #[test]
    fn settings_are_changed_with_the_keyboard() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 30);
        press(&mut harness, Modifiers::COMMAND, Key::Comma);
        // The first field is ready to be typed over.
        type_text(&mut harness, "0");
        press(&mut harness, Modifiers::NONE, Key::Enter);
        harness.get_by_label("Must be a number from 0.001 to 86400");
        shot(&mut harness, "settings-wrong");
        assert!(harness.state().dialogs.is_open());
        assert_eq!(harness.state().saved.settings, Settings::default());
        // It got the focus back.
        assert!(harness.get_by_label("Interval").is_focused());
        type_text(&mut harness, "0,5");
        let error = harness.query_by_label_contains("Must be");
        assert!(error.is_none());
        press(&mut harness, Modifiers::NONE, Key::Tab);
        type_text(&mut harness, "2");
        press(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(!harness.state().dialogs.is_open());
        assert!(harness.query_by_label("Interval").is_none());
        let settings = &harness.state().saved.settings;
        assert_eq!(settings.interval.as_millis(), 500);
        assert_eq!(settings.timeout.as_millis(), 2000);
        // The pings that are under way go on as they are.
        let session = harness.state().session.as_ref().unwrap();
        assert!(session.is_active() && session.interval.as_secs() == 1);
    }

    #[test]
    fn settings_can_be_restored_and_cancelled() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 30);
        let changed = Settings {
            ttl: 5,
            routers: false,
            ..Settings::default()
        };
        harness.state_mut().saved.settings = changed.clone();
        let mut click = |label: &str| {
            // The log behind it has a button to save as well.
            harness.get_all_by_label(label).last().unwrap().click();
            harness.run_steps(60);
            harness.state().saved.settings.clone()
        };
        click("Settings");
        click("IPv6");
        assert_eq!(click("Restore defaults"), changed);
        assert_eq!(click("Cancel"), changed);
        click("Settings");
        click("Restore defaults");
        assert_eq!(click("Save"), Settings::default());
        click("Settings");
        click("IPv6");
        click("Do not look for routers");
        let saved = click("Save");
        assert!(saved.ip == IpVersion::V6 && !saved.routers);

        // Clicking beside it closes it, but not if that would lose something.
        let beside = pos2(100.0, 400.0);
        click("Settings");
        let mut choose = |label: &str| {
            harness.get_by_label(label).click();
            harness.run_steps(60);
            harness.hover_at(beside);
            harness.run_steps(1);
            harness.drag_at(beside);
            harness.run_steps(1);
            harness.drop_at(beside);
            harness.run_steps(60);
            harness.state().dialogs.is_open()
        };
        assert!(choose("IPv4"));
        assert!(!choose("IPv6"));
        // The graph behind it was not clicked.
        assert!(harness.state().graph.pinned().is_none());
    }

    #[test]
    fn a_dialog_keeps_the_keyboard_to_itself() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 30);
        harness.get_by_label("Settings").focus();
        press(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.get_by_label("Interval").is_focused());
        let dialog = egui::LayerId::new(egui::Order::Foreground, Id::unique("dialog"));
        let mut seen = std::collections::HashSet::new();
        for _ in 0..30 {
            harness.key_press(Key::Tab);
            harness.run_steps(3);
            let focused = harness.ctx.memory(|m| m.focused());
            let Some(id) = focused else { continue };
            let response = harness.ctx.read_response(id).unwrap();
            assert_eq!(response.layer_id, dialog, "{:?}", response.rect);
            seen.insert(id);
        }
        // Five fields, three choices, the shortcut, the folder and four buttons.
        assert_eq!(seen.len(), 5 + 3 + 2 + 1 + 2 + 1 + 4);

        // To the other page and back.
        harness.get_by_label("About").focus();
        press(&mut harness, Modifiers::NONE, Key::Enter);
        assert!(harness.get_by_label("Back to settings").is_focused());
        press(&mut harness, Modifiers::NONE, Key::Space);
        assert!(harness.get_by_label("About").is_focused());
        press(&mut harness, Modifiers::NONE, Key::Enter);
        press(&mut harness, Modifiers::NONE, Key::Escape);
        harness.get_by_label("Interval");
        press(&mut harness, Modifiers::NONE, Key::Escape);
        assert!(!harness.state().dialogs.is_open());
        // Escape was for the dialog, and the focus is where it was.
        let session = harness.state().session.as_ref().unwrap();
        assert!(session.is_active());
        assert!(harness.get_by_label("Settings").is_focused());
    }

    #[test]
    fn the_links_lead_to_the_right_pages() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.get_by_label("Settings").click();
        harness.run_steps(60);
        harness.get_by_label("About").click();
        harness.run_steps(60);
        harness.get_by_label(concat!("Version ", env!("CARGO_PKG_VERSION")));
        for (label, url) in [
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
            ("GNU AGPL 3.0", "https://www.gnu.org/licenses/agpl-3.0.html"),
            ("Claude", "https://claude.ai"),
            ("Orbit Culture", "https://www.orbitculture.com"),
        ] {
            harness.get_by_label(label).click();
            let mut opened = Vec::new();
            for _ in 0..5 {
                harness.step();
                for command in &harness.output().platform_output.commands {
                    if let egui::OutputCommand::OpenUrl(open) = command {
                        opened.push(open.url.clone());
                    }
                }
            }
            assert_eq!(opened, [url], "{label}");
        }
        harness.get_by_label("Orbit Culture").hover();
        harness.run_steps(60);
        shot(&mut harness, "about-link");
    }

    #[test]
    fn dialogs_respect_reduced_motion() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        let system = harness.state().system.clone();
        system.reduced_motion.store(1, Ordering::Relaxed);
        harness.run_steps(2);
        let ctx = harness.ctx.clone();
        let app = harness.state_mut();
        app.open_settings(&ctx);
        // One frame to measure it.
        harness.run_steps(2);
        let place = harness.get_by_label("Cancel").rect();
        harness.run_steps(30);
        assert_eq!(harness.get_by_label("Cancel").rect(), place);
        harness.key_press(Key::Escape);
        harness.run_steps(2);
        assert!(harness.query_by_label("Cancel").is_none());
    }

    /// With a longer interval the pings are as far apart on the screen, and get
    /// the same marks.
    #[test]
    fn long_intervals_get_a_longer_view() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        let config = lagtective_core::Config {
            interval: std::time::Duration::from_secs(10),
            ..lagtective_core::Config::default()
        };
        let app = harness.state_mut();
        app.graph.make_room(config.interval);
        let session = Session::recorded_with(config, "example.com", &latencies(200));
        app.host.clone_from(&session.host);
        app.session = Some(session);
        harness.run_steps(90);
        let (from, to) = harness.state().graph.in_view();
        assert!((to - from - 600.0).abs() < 1.0, "{from} {to}");
        shot(&mut harness, "interval-long");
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
            shot(&mut harness, name);
            open_log_tab(&mut harness);
            harness.get_by_label("Copy");
            shot(&mut harness, &format!("{name}-log"));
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
        assert!(harness.query_by_label("Cancel").is_none());
        harness.get_by_label("Start");
        harness.get_by_label_contains("To example.com: ");
        let session = harness.state().session.as_ref().unwrap();
        assert!(session.verdict.as_ref().unwrap().moments > 7000);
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
    fn jitter_has_a_word_and_a_colour() {
        use lagtective_core::Target;
        for (ms, word, theme, name) in [
            (1.0, "steady", ThemePreference::Light, "jitter-steady-light"),
            (
                18.0,
                "fairly steady",
                ThemePreference::Dark,
                "jitter-fairly-dark",
            ),
            (
                45.0,
                "uneven",
                ThemePreference::Light,
                "jitter-uneven-light",
            ),
            (45.0, "uneven", ThemePreference::Dark, "jitter-uneven-dark"),
        ] {
            let results = |base: f32| -> Vec<_> {
                let up = |i| if i % 2 == 0 { 0.0 } else { ms };
                (0..320).map(|i| Some(base + up(i))).collect()
            };
            let host = |ip: &str| Target::new(ip, ip.parse().unwrap());
            let hop = Target::hop(1, "192.168.1.1".parse().unwrap());
            let all = [
                (host("1.1.1.1"), results(8.0)),
                (host("8.8.8.8"), results(13.0)),
                (hop, vec![Some(1.0); 320]),
            ];
            let mut harness = harness([1120.0, 720.0], theme, 0);
            harness.state_mut().session = Some(Session::recorded_all(&all));
            harness.run_steps(60);
            let session = harness.state().session.as_ref().unwrap();
            let text = session.verdict.as_ref().unwrap().jitter_text().unwrap();
            assert!(text.ends_with(&format!("ms, {word}")), "{text}");
            shot(&mut harness, name);
        }
    }

    #[test]
    fn a_finding_leads_to_its_moments() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().session = Some(way());
        harness.run_steps(60);
        let pinned = |h: &Harness<'static, App>| {
            let app = h.state();
            let session = app.session.as_ref().unwrap();
            session.index_at(app.graph.pinned().unwrap()).unwrap()
        };
        // The worst one first, which is the outage, and then the spike.
        harness
            .get_by_label("Hop 1 to hop 2: 1 loss, 1 spike")
            .click();
        harness.run_steps(60);
        assert_eq!(pinned(&harness), 45);
        harness
            .get_by_label("Hop 1 to hop 2: 1 loss, 1 spike")
            .click();
        harness.run_steps(60);
        assert_eq!(pinned(&harness), 39);
        shot(&mut harness, "verdict-finding");
        // The same half stays in front for the next session.
        open_log_tab(&mut harness);
        harness.state_mut().show_log(way());
        harness.run_steps(60);
        assert!(harness.state().panel.tab == Tab::Log);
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
    fn the_background_button_is_left_of_the_others() {
        let light = ThemePreference::Light;
        for (width, name) in [
            (1120.0, "background-wide"),
            (700.0, "background-medium"),
            (420.0, "background-smallest"),
        ] {
            let mut harness = harness([width, 720.0], light, 0);
            assert!(harness.query_by_label("Run in background").is_none());
            harness.state_mut().host = "1.1.1.1 8.8.8.8".into();
            harness.state_mut().session = Some(way());
            harness.run_steps(90);
            let place = |label: &str| harness.query_by_label(label).map(|node| node.rect());
            let (stop, button) = (place("Stop").unwrap(), place("Run in background").unwrap());
            assert!((stop.center().y - button.center().y).abs() < 1.0);
            assert!(button.left() - stop.right() >= 12.0);
            // Or at the edge, if it is the only one.
            let (next, gap) = place("Open log").map_or((width, MARGIN), |r| (r.left(), 8.0));
            assert!(
                (next - button.right() - gap).abs() < 1.0,
                "{button:?} {next}"
            );
            shot(&mut harness, name);
            // There is nothing to go on with.
            harness.state_mut().session.as_mut().unwrap().stop();
            harness.run_steps(90);
            assert!(harness.query_by_label("Run in background").is_none());
            shot(&mut harness, &format!("{name}-stopped"));
        }
    }

    #[test]
    fn lag_can_be_marked() {
        for (theme, name) in [
            (ThemePreference::Light, "mark-light"),
            (ThemePreference::Dark, "mark-dark"),
        ] {
            let mut harness = harness([1120.0, 720.0], theme, 0);
            let mut session = way();
            session.mark_at(39.0);
            session.mark_at(74.5);
            harness.state_mut().session = Some(session);
            harness.run_steps(90);
            let marks = |h: &Harness<'static, App>| h.state().session.as_ref().unwrap().marks.len();
            // The shortcut works in the window by itself.
            press(&mut harness, Modifiers::CTRL, Key::F8);
            assert_eq!(marks(&harness), 3);
            assert!(
                story(&harness).starts_with("Lag marked "),
                "{}",
                story(&harness)
            );
            shot(&mut harness, &format!("{name}-new"));
            // Go back to the others.
            press(&mut harness, Modifiers::NONE, Key::Escape);
            for expected in [74.5, 39.0] {
                let marks = harness.state().session.as_ref().unwrap().marks.clone();
                let at = |app: &App| app.pointed_mark.map(|i| marks[i].at);
                for _ in 0..12 {
                    press(&mut harness, Modifiers::SHIFT, Key::ArrowLeft);
                    if at(harness.state()).is_some_and(|at| (at - expected).abs() < 0.01) {
                        break;
                    }
                }
                let at = at(harness.state()).unwrap();
                assert!((at - expected).abs() < 0.01, "{at}");
                let story = story(&harness);
                assert!(
                    story.contains("earlier") || story.contains("moment"),
                    "{story}"
                );
            }
            shot(&mut harness, name);
        }
    }

    #[test]
    fn marks_are_in_the_log_too() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().session = Some(way());
        harness.run_steps(60);
        open_log_tab(&mut harness);
        harness.get_by_label("Mark lag").click();
        harness.run_steps(60);
        let row = harness.get_by_label_contains(", lag marked").rect();
        harness.get_by_label_contains("Lag marked at");
        harness.hover_at(row.center());
        harness.run_steps(60);
        assert_eq!(harness.state().pointed_mark, Some(0));
        harness.get_by_label_contains(", lag marked").click();
        harness.run_steps(60);
        harness.hover_at(pos2(10.0, 10.0));
        harness.run_steps(60);
        assert_eq!(harness.state().pointed_mark, Some(0));
        assert!(harness.state().graph.is_away());
        shot(&mut harness, "mark-log");
        let text = harness.state().session.as_ref().unwrap().as_text();
        assert_eq!(text.matches("Lag marked. ").count(), 1, "{text}");
    }

    #[test]
    fn recordings_are_on_the_start_screen() {
        use lagtective_core::{Config, Entry, LogFile, ProbeResult, Recorder, Target};
        let name = format!("lagtective-library-{}", std::process::id());
        let dir = std::env::temp_dir().join(name);
        std::fs::create_dir_all(&dir).unwrap();
        let now = jiff::Timestamp::now();
        let hosts = [
            "1.1.1.1 8.8.8.8",
            "example.com",
            "game.example.com",
            "1.1.1.1",
        ];
        for (i, hosts) in hosts.into_iter().cycle().take(9).enumerate() {
            let start = now - jiff::SignedDuration::from_mins(300 + 700 * i as i64);
            let file = LogFile::create(&dir.join(format!("{i}.csv"))).unwrap();
            for host in hosts.split(' ') {
                let target = Target::new(host, "1.1.1.1".parse().unwrap());
                let (_, mut first) = Recorder::start(&target, &Config::default());
                if let Entry::Start(first) = &mut first {
                    first.time = start;
                }
                let mut entries = vec![first];
                for k in 0..20 {
                    let time = start + jiff::SignedDuration::from_secs(k * 40 * (i as i64 + 1));
                    let result = match k {
                        5..9 => ProbeResult::Lost { certain: true },
                        _ => ProbeResult::Reply {
                            from: target.address,
                            rtt: std::time::Duration::from_millis(9),
                            ttl: None,
                            late: false,
                        },
                    };
                    let seq = k as u64 + 1;
                    entries.push(Entry::Probe(lagtective_core::Probe { seq, time, result }));
                    if k == 9 && i % 2 == 0 {
                        entries.push(Entry::Mark { time });
                    }
                }
                file.write(&target, &entries);
            }
            file.close().unwrap();
        }
        for (size, theme, name) in [
            ([1120.0, 720.0], ThemePreference::Light, "library-light"),
            ([1120.0, 720.0], ThemePreference::Dark, "library-dark"),
            ([420.0, 660.0], ThemePreference::Light, "library-smallest"),
        ] {
            let mut harness = harness(size, theme, 0);
            harness.state_mut().library = Library::new(Some(dir.clone()));
            harness.state_mut().library.set(recordings::list(&dir, now));
            harness.run_steps(90);
            harness.get_by_label("Show in folder");
            shot(&mut harness, name);
        }
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 0);
        harness.state_mut().library = Library::new(Some(dir.clone()));
        harness.state_mut().library.set(recordings::list(&dir, now));
        harness.run_steps(90);
        harness.get_all_by_label("Keep").next().unwrap().click();
        harness.run_steps(60);
        assert!(dir.join("kept/0.csv").exists());
        harness
            .get_all_by_label_contains("1.1.1.1 8.8.8.8, ")
            .next()
            .unwrap()
            .click();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        while harness.state().session.is_none() && std::time::Instant::now() < deadline {
            harness.run_steps(1);
        }
        harness.run_steps(90);
        assert_eq!(harness.state().session.as_ref().unwrap().samples.len(), 20);
        shot(&mut harness, "library-opened");
        // And back.
        harness.get_by_label("Back to start").click();
        harness.run_steps(120);
        assert!(harness.state().session.is_none());
        harness.get_by_label("Show in folder");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn the_shortcut_can_be_changed() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Light, 30);
        press(&mut harness, Modifiers::COMMAND, Key::Comma);
        harness
            .get_by_label("Change the shortcut, now Ctrl+F8")
            .click();
        harness.run_steps(60);
        harness.get_by_label("Press the new keys, or Esc");
        shot(&mut harness, "settings-keys");
        press(&mut harness, Modifiers::NONE, Key::L);
        harness.get_by_label("Letters and digits need Ctrl or Alt");
        press(&mut harness, Modifiers::ALT, Key::L);
        harness
            .get_by_label("Change the shortcut, now Alt+L")
            .click();
        harness.run_steps(60);
        // Esc ends only this.
        press(&mut harness, Modifiers::NONE, Key::Escape);
        assert!(harness.state().dialogs.is_open());
        press(&mut harness, Modifiers::NONE, Key::Enter);
        harness.run_steps(60);
        assert_eq!(harness.state().saved.settings.shortcut.label(), "Alt+L");
        press(&mut harness, Modifiers::CTRL, Key::F8);
        press(&mut harness, Modifiers::ALT, Key::L);
        assert_eq!(harness.state().session.as_ref().unwrap().marks.len(), 1);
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
        open_log_tab(&mut harness);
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
        open_log_tab(&mut harness);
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
    fn recordings_can_go_to_another_folder() {
        for (theme, name) in [
            (ThemePreference::Light, "light"),
            (ThemePreference::Dark, "dark"),
        ] {
            let mut harness = harness([420.0, 760.0], theme, 0);
            let folder = std::path::Path::new("/home/someone/Documents/Network/At home")
                .join("Lagtective recordings");
            harness.state_mut().saved.settings.folder = Some(folder.clone());
            harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
            harness.run_steps(60);
            shot(&mut harness, &format!("settings-folder-{name}"));
            harness.get_by_label("Save").click();
            harness.run_steps(30);
            assert_eq!(harness.state().saved.settings.folder, Some(folder));
            harness.key_press_modifiers(Modifiers::COMMAND, Key::Comma);
            harness.run_steps(60);
            harness.get_by_label("Use the app’s own folder").click();
            harness.run_steps(30);
            assert!(harness.query_by_label("Use the app’s own folder").is_none());
            harness.key_press(Key::Escape);
            harness.run_steps(30);
            // Not without Save.
            assert!(harness.state().saved.settings.folder.is_some());
        }
    }

    #[test]
    fn the_record_button_tells_what_is_on_disk() {
        let dir = std::env::temp_dir().join(format!("lagtective-gui-{}-icon", std::process::id()));
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 40);
        open_log_tab(&mut harness);
        let session = harness.state_mut().session.as_mut().unwrap();
        session.set_folder(Some(&dir));
        harness.run_steps(5);
        assert!(harness.query_by_label("Show in folder").is_none());
        // Writing happens on another thread.
        let click = |harness: &mut Harness<'static, App>, label: &str, then: &str| {
            harness.get_by_label(label).click();
            for _ in 0..500 {
                harness.run_steps(1);
                if harness.query_by_label(then).is_some() {
                    break;
                }
                thread::sleep(std::time::Duration::from_millis(10));
            }
            harness.run_steps(60);
            harness.get_by_label(then);
        };
        let hover = |harness: &mut Harness<'static, App>, label: &str| {
            harness.hover_at(harness.get_by_label(label).rect().center());
            harness.run_steps(60);
        };
        hover(&mut harness, "Record");
        shot(&mut harness, "record-hint");
        click(&mut harness, "Record", "Stop recording");
        harness.state().session.as_ref().unwrap().write_more();
        for frame in 0..5 {
            harness.run_steps(if frame == 0 { 1 } else { 5 });
            shot(&mut harness, &format!("writing-{frame}"));
        }
        hover(&mut harness, "Stop recording");
        shot(&mut harness, "recording-hint");
        hover(&mut harness, "Show in folder");
        shot(&mut harness, "folder-hint");
        click(&mut harness, "Stop recording", "Record");
        // What is there stays there.
        harness.get_by_label("Show in folder");
        harness.key_press(Key::Escape);
        let session = harness.state().session.as_ref().unwrap();
        session.write_more();
        session.end_log();
        harness.run_steps(90);
        click(&mut harness, "Record", "Recorded");
        shot(&mut harness, "recorded");
        harness.get_by_label("Copy").click();
        harness.run_steps(30);
        harness.get_by_label("Copied");
        shot(&mut harness, "copied");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn graph_and_log_point_at_the_same_ping() {
        let mut harness = harness([1120.0, 720.0], ThemePreference::Dark, 200);
        open_log_tab(&mut harness);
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
