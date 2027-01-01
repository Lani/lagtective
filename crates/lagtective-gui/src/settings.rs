//! What can be set, and the dialog for it.

use std::time::Duration;

use eframe::egui::{
    self, Align2, Event, Id, Key, Pos2, Rect, Role, Sense, Ui, WidgetInfo, epaint::text::LayoutJob,
    pos2, text::TextWrapping, vec2,
};
use lagtective_core::{Config, Family, parse_count, parse_seconds, parse_size, parse_ttl};
use serde::{Deserialize, Serialize};

use crate::dialog::{Go, buttons, heading};
use crate::keys::{Shortcut, State};
use crate::motion::Motion;
use crate::recordings::DAYS;
use crate::theme::{self, Palette};
use crate::widgets::{Field, Kind, Segment, Segmented, TextButton, label};

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum IpVersion {
    #[default]
    Any,
    V4,
    V6,
}

/// Used from the next start on, and remembered. The same as the options of the
/// command line.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub interval: Duration,
    pub timeout: Duration,
    /// Payload bytes.
    pub size: usize,
    pub ttl: u8,
    pub ip: IpVersion,
    /// Stop after this many pings.
    pub count: Option<u64>,
    /// Look for the routers on the way, and ping them as well.
    pub routers: bool,
    /// Marks lag, in any program, while pinging.
    pub shortcut: Shortcut,
    /// Record by itself what is pinged.
    pub record: bool,
}

impl Default for Settings {
    fn default() -> Self {
        let config = Config::default();
        Self {
            interval: config.interval,
            timeout: config.timeout,
            size: config.payload_size,
            ttl: config.ttl,
            ip: IpVersion::Any,
            count: config.count,
            routers: true,
            shortcut: Shortcut::default(),
            record: true,
        }
    }
}

impl Settings {
    pub fn config(&self) -> Config {
        Config {
            count: self.count,
            interval: self.interval,
            timeout: self.timeout,
            payload_size: self.size,
            ttl: self.ttl,
            ..Config::default()
        }
    }

    pub fn family(&self) -> Family {
        match self.ip {
            IpVersion::Any => Family::Any,
            IpVersion::V4 => Family::V4,
            IpVersion::V6 => Family::V6,
        }
    }

    /// Itself if everything is within the limits. The file they are saved in
    /// can be edited.
    pub fn checked(self) -> Self {
        let checked = Draft::of(&self).read().unwrap_or_default();
        let shortcut = match checked.shortcut.problem() {
            Some(_) => Shortcut::default(),
            None => checked.shortcut,
        };
        Self {
            shortcut,
            ..checked
        }
    }
}

/// The settings while they are edited: numbers are still text.
#[derive(Clone, PartialEq)]
struct Draft {
    /// In the order of [`FIELDS`].
    texts: [String; 5],
    ip: IpVersion,
    routers: bool,
    shortcut: Shortcut,
    record: bool,
}

const INTERVAL: usize = 0;
const TIMEOUT: usize = 1;
const SIZE: usize = 2;
const TTL: usize = 3;
const COUNT: usize = 4;

/// Name, explanation and unit.
const FIELDS: [(&str, &str, &str); 5] = [
    ("Interval", "Time between two pings", "s"),
    ("Timeout", "How long a reply may take", "s"),
    ("Packet size", "Data in each ping", "bytes"),
    ("Hop limit (TTL)", "Routers a ping may pass", "hops"),
    ("Stop after", "Leave empty for no end", "pings"),
];

impl Draft {
    fn of(settings: &Settings) -> Self {
        let seconds = |time: Duration| time.as_secs_f64().to_string();
        Self {
            texts: [
                seconds(settings.interval),
                seconds(settings.timeout),
                settings.size.to_string(),
                settings.ttl.to_string(),
                settings.count.map_or(String::new(), |n| n.to_string()),
            ],
            ip: settings.ip,
            routers: settings.routers,
            shortcut: settings.shortcut,
            record: settings.record,
        }
    }

    fn count(&self) -> Result<Option<u64>, String> {
        let text = &self.texts[COUNT];
        if text.trim().is_empty() {
            return Ok(None);
        }
        parse_count(text).map(Some)
    }

    /// What is wrong with a number, if anything.
    fn problem(&self, field: usize) -> Option<String> {
        let text = &self.texts[field];
        match field {
            INTERVAL | TIMEOUT => parse_seconds(text).err(),
            SIZE => parse_size(text).err(),
            TTL => parse_ttl(text).err(),
            _ => self.count().err(),
        }
    }

    fn read(&self) -> Result<Settings, String> {
        Ok(Settings {
            interval: parse_seconds(&self.texts[INTERVAL])?,
            timeout: parse_seconds(&self.texts[TIMEOUT])?,
            size: parse_size(&self.texts[SIZE])?,
            ttl: parse_ttl(&self.texts[TTL])?,
            ip: self.ip,
            count: self.count()?,
            routers: self.routers,
            shortcut: self.shortcut,
            record: self.record,
        })
    }
}

/// The dialog. Nothing is changed until it is saved.
pub struct Page {
    saved: Draft,
    draft: Draft,
    /// Saving was tried, so say what is wrong at once.
    tried: bool,
    /// Back from the other page by keyboard, so go on from its button.
    pub take_focus: bool,
    about: TextButton,
    fields: [Field; 5],
    ip: Segmented,
    routers: Segmented,
    record: Segmented,
    shortcut: TextButton,
    /// Waiting for the keys of a new shortcut, and what was wrong with the last
    /// ones.
    capturing: Option<Option<&'static str>>,
    defaults: TextButton,
    cancel: TextButton,
    save: TextButton,
}

impl Page {
    pub fn new(settings: &Settings) -> Self {
        let draft = Draft::of(settings);
        Self {
            saved: draft.clone(),
            draft,
            tried: false,
            take_focus: false,
            about: TextButton::default(),
            fields: Default::default(),
            ip: Segmented::default(),
            routers: Segmented::default(),
            record: Segmented::default(),
            shortcut: TextButton::default(),
            capturing: None,
            defaults: TextButton::default(),
            cancel: TextButton::default(),
            save: TextButton::new(Kind::Main),
        }
    }

    pub fn field_id(field: usize) -> Id {
        Id::unique(("setting", field))
    }

    /// Whether the next keys are for a new shortcut.
    pub fn is_capturing(&self) -> bool {
        self.capturing.is_some()
    }

    /// Before anything else gets the keys.
    pub fn capture(&mut self, ctx: &egui::Context) {
        if self.capturing.is_none() {
            return;
        }
        let pressed = ctx.input_mut(|input| {
            let pressed = Shortcut::pressed(input);
            // Tab, Enter and Esc would do something else as well.
            input
                .events
                .retain(|event| !matches!(event, Event::Key { .. } | Event::Text(_)));
            pressed
        });
        let Some(pressed) = pressed else { return };
        self.capturing = match pressed.problem() {
            _ if pressed.key == Key::Escape => None,
            Some(problem) => Some(Some(problem)),
            None => {
                self.draft.shortcut = pressed;
                None
            }
        };
    }

    pub fn is_changed(&self) -> bool {
        self.draft != self.saved
    }

    /// Returns where to go next, and the height it takes.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        state: &State,
        palette: &Palette,
        motion: &Motion,
    ) -> (Option<Go>, f32) {
        const ROW: f32 = 52.0;
        let mut go = None;
        let title = heading(ui, area, "Settings", palette);
        let width = TextButton::width(ui, "About");
        let place = Rect::from_min_max(pos2(area.right() - width, title.top()), title.max);
        let about = self
            .about
            .show(ui, place, "about", "About", 1.0, palette, motion)
            .on_hover_text("Version, links and licenses");
        if about.clicked() {
            go = Some(Go::About);
        }
        if std::mem::take(&mut self.take_focus) {
            about.request_focus();
        }
        let mut y = title.bottom() + 4.0;
        let note = "Changes to the pings apply the next time you start.";
        let at = pos2(area.left(), y);
        let font = theme::text(13.0);
        label(ui, "note", at, Align2::LEFT_TOP, note, font, palette.muted);
        y += 30.0;

        let mut enter = false;
        let mut row = |ui: &Ui, name: &str, hint: &str, wrong: bool, width: f32| {
            let row = Rect::from_min_size(pos2(area.left(), y), vec2(area.width(), ROW));
            y += ROW;
            let middle = row.center().y;
            ui.painter().text(
                pos2(row.left(), middle - 2.0),
                Align2::LEFT_BOTTOM,
                name,
                theme::strong(14.0),
                palette.ink,
            );
            let color = if wrong { palette.lost } else { palette.muted };
            let at = pos2(row.left(), middle);
            let font = theme::text(12.5);
            // What does not fit is told by pointing at it.
            let room = row.width() - width - 10.0;
            hint_within(ui, name, at, hint, font, color, room);
            let size = vec2(width, 36.0);
            Rect::from_min_size(pos2(row.right() - width, middle - size.y / 2.0), size)
        };

        for (i, (name, hint, unit)) in FIELDS.into_iter().enumerate() {
            let id = Self::field_id(i);
            let typing = ui.memory(|m| m.has_focus(id)) && !self.tried;
            let problem = self.draft.problem(i).filter(|_| !typing);
            let hint = problem.as_ref().map_or(hint.to_owned(), |p| capital(p));
            let place = row(ui, name, &hint, problem.is_some(), 124.0);
            let text = &mut self.draft.texts[i];
            let wrong = problem.is_some();
            let response =
                self.fields[i].show(ui, place, id, name, unit, text, wrong, palette, motion);
            enter |= response.lost_focus() && ui.input(|input| input.key_pressed(Key::Enter));
        }

        const VERSIONS: [IpVersion; 3] = [IpVersion::Any, IpVersion::V4, IpVersion::V6];
        let place = row(ui, "IP version", "For hosts with both", false, 174.0);
        let segments = [
            Segment::Named("Any", "Any IP version"),
            Segment::Text("IPv4"),
            Segment::Text("IPv6"),
        ];
        let chosen = VERSIONS.iter().position(|ip| *ip == self.draft.ip);
        let picked = self
            .ip
            .show(ui, place, "ip", &segments, chosen, palette, motion);
        if let Some(i) = picked {
            self.draft.ip = VERSIONS[i];
        }

        let hint = "Shows where lag comes from";
        let place = row(ui, "Look for routers", hint, false, 124.0);
        let segments = [
            Segment::Named("On", "Look for routers"),
            Segment::Named("Off", "Do not look for routers"),
        ];
        let chosen = Some(usize::from(!self.draft.routers));
        let picked = self
            .routers
            .show(ui, place, "routers", &segments, chosen, palette, motion);
        if let Some(i) = picked {
            self.draft.routers = i == 0;
        }

        let keys = self.draft.shortcut.label();
        let width = TextButton::width(ui, &keys).max(124.0);
        let changed = self.draft.shortcut != self.saved.shortcut;
        let (hint, wrong) = match (&self.capturing, state) {
            (Some(Some(problem)), _) => ((*problem).to_owned(), true),
            (Some(None), _) => ("Press the new keys, or Esc".to_owned(), false),
            (None, State::Failed(problem)) if !changed => (problem.clone(), true),
            (None, State::Works(Some(keys))) if !changed => {
                (format!("Your desktop set it to {keys}"), false)
            }
            (None, State::Partly) if !changed => {
                ("Doesn’t work in every program here".to_owned(), false)
            }
            _ => ("Also works in other programs".to_owned(), false),
        };
        let place = row(ui, "Shortcut to mark lag", &hint, wrong, width);
        let text = if self.capturing.is_some() {
            "Press keys…"
        } else {
            &keys
        };
        let button = self
            .shortcut
            .show(ui, place, "shortcut", text, 1.0, palette, motion);
        let name = format!("Change the shortcut, now {keys}");
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &name));
        if button.clicked() {
            self.capturing = match self.capturing {
                Some(_) => None,
                None => Some(None),
            };
        } else if self.capturing.is_some()
            && !button.has_focus()
            && ui.input(|i| i.pointer.any_pressed())
        {
            self.capturing = None;
        }

        let hint = format!("Removed after {DAYS} days");
        let place = row(ui, "Keep recordings", &hint, false, 124.0);
        let segments = [
            Segment::Named("On", "Keep recordings"),
            Segment::Named("Off", "Do not keep recordings"),
        ];
        let chosen = Some(usize::from(!self.draft.record));
        let picked = self
            .record
            .show(ui, place, "record", &segments, chosen, palette, motion);
        if let Some(i) = picked {
            self.draft.record = i == 0;
        }

        let line = Rect::from_min_size(pos2(area.left(), y + 16.0), vec2(area.width(), 38.0));
        let width = TextButton::width(ui, "Restore defaults");
        let place = line.with_max_x(line.left() + width);
        let label = "Restore defaults";
        if self
            .defaults
            .show(ui, place, "defaults", label, 1.0, palette, motion)
            .clicked()
        {
            self.draft = Draft::of(&Settings::default());
            self.tried = false;
        }
        let [cancel, save] = buttons(ui, line, ["Cancel", "Save"]);
        if self
            .cancel
            .show(ui, cancel, "cancel", "Cancel", 1.0, palette, motion)
            .clicked()
        {
            go = Some(Go::Back);
        }
        let clicked = self
            .save
            .show(ui, save, "save", "Save", 1.0, palette, motion)
            .clicked();
        // Enter also saves if nothing has the focus.
        enter |= ui.memory(|m| m.focused().is_none()) && ui.input(|i| i.key_pressed(Key::Enter));
        if clicked || enter {
            match self.draft.read() {
                Ok(settings) => go = Some(Go::Save(settings)),
                Err(_) => {
                    self.tried = true;
                    let wrong = (0..FIELDS.len()).find(|i| self.draft.problem(*i).is_some());
                    if let Some(field) = wrong {
                        ui.memory_mut(|m| m.request_focus(Self::field_id(field)));
                    }
                }
            }
        }
        (go, line.bottom() - area.top())
    }
}

/// A label that is cut off at `room`.
fn hint_within(
    ui: &Ui,
    key: &str,
    at: Pos2,
    text: &str,
    font: egui::FontId,
    color: egui::Color32,
    room: f32,
) {
    let mut job = LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = TextWrapping::truncate_at_width(room);
    let galley = ui.painter().layout_job(job);
    let id = ui.scope_id().with(("hint", key));
    let place = Rect::from_min_size(at, galley.size());
    let response = ui.interact(place, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, text));
    if galley.elided {
        response.on_hover_text(text);
    }
    ui.painter().galley(at, galley, color);
}

/// With a capital at the start, for a line of its own.
fn capital(text: &str) -> String {
    let mut chars = text.chars();
    let first = chars.next().map(|c| c.to_ascii_uppercase());
    first.into_iter().chain(chars).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_editing() {
        let settings = Settings {
            interval: Duration::from_millis(250),
            timeout: Duration::from_secs(3),
            size: 1000,
            ttl: 128,
            ip: IpVersion::V6,
            count: Some(20),
            routers: false,
            shortcut: Shortcut {
                alt: true,
                ..Shortcut::default()
            },
            record: false,
        };
        for settings in [settings, Settings::default()] {
            assert_eq!(settings.clone().checked(), settings);
        }
    }

    /// For example an interval of 0 would send without a pause.
    #[test]
    fn settings_outside_the_limits_are_not_used() {
        let settings = Settings {
            interval: Duration::ZERO,
            ..Settings::default()
        };
        assert_eq!(settings.checked(), Settings::default());
    }
}
