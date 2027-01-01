//! The recordings, as a list on the start screen.

use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread;

use eframe::egui::{
    self, Align2, CursorIcon, Rect, Role, ScrollArea, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use jiff::{Timestamp, ZonedDateTime, tz::TimeZone};

use crate::icons;
use crate::motion::{Motion, SNAPPY, Spring};
use crate::recordings::{self, Recording};
use crate::theme::{self, Palette};
use crate::widgets::{IconButton, Surface, TextButton, Touch, focus_ring, text_within};

const ROW: f32 = 50.0;
const HEADER: f32 = 44.0;

/// What was done with it.
pub enum Did {
    Open(PathBuf),
    Fail(String),
}

pub struct Library {
    /// Where the recordings are. Without it nothing is recorded or listed.
    dir: Option<PathBuf>,
    rows: Vec<Row>,
    listing: Option<Receiver<Vec<Recording>>>,
    folder: TextButton,
    /// From 0 to 1, once there is something in it.
    shown: Spring,
}

struct Row {
    recording: Recording,
    touch: Touch,
    keep: IconButton,
    kept: Spring,
}

impl Row {
    fn new(recording: Recording) -> Self {
        Self {
            touch: Touch::default(),
            keep: IconButton::default(),
            kept: Spring::new(f64::from(u8::from(recording.kept))),
            recording,
        }
    }
}

impl Library {
    pub fn new(dir: Option<PathBuf>) -> Self {
        Self {
            dir,
            rows: Vec::new(),
            listing: None,
            folder: TextButton::default(),
            shown: Spring::new(0.0),
        }
    }

    pub fn dir(&self) -> Option<&Path> {
        self.dir.as_deref()
    }

    /// Look what there is, on another thread, and remove what is too old.
    pub fn refresh(&mut self, ctx: &egui::Context) {
        let Some(dir) = self.dir.clone() else { return };
        let (tx, rx) = channel();
        self.listing = Some(rx);
        let ctx = ctx.clone();
        thread::spawn(move || {
            _ = tx.send(recordings::list(&dir, Timestamp::now()));
            ctx.request_repaint();
        });
    }

    /// How far it has come up, from 0 to 1.
    pub fn step(&mut self, motion: &Motion) -> f32 {
        if let Some(Ok(found)) = self.listing.as_ref().map(Receiver::try_recv) {
            self.listing = None;
            self.set(found);
        }
        let there = f64::from(u8::from(!self.rows.is_empty()));
        self.shown.toward(there, motion, SNAPPY)
    }

    pub fn set(&mut self, found: Vec<Recording>) {
        self.rows = found.into_iter().map(Row::new).collect();
    }

    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<Did> {
        let shown = self.shown.pos.clamp(0.0, 1.0) as f32;
        if self.rows.is_empty() || area.height() < HEADER + ROW {
            return None;
        }
        let mut ui = ui.new_child(UiBuilder::new().max_rect(area).id_salt("library"));
        ui.multiply_opacity(shown);
        let line = area.with_max_y(area.top() + 32.0);
        ui.painter().text(
            line.left_center() + vec2(14.0, 0.0),
            Align2::LEFT_CENTER,
            "Recordings",
            theme::strong(15.0),
            palette.ink,
        );
        let label = "Show in folder";
        let width = TextButton::width(&ui, label);
        let place = line.with_min_x(line.right() - width);
        let folder = self
            .folder
            .show(&ui, place, "folder", label, 1.0, palette, motion);
        if let Some(dir) = self.dir.as_deref().filter(|_| folder.clicked()) {
            recordings::show_folder(dir);
        }

        let now = Timestamp::now().to_zoned_datetime(TimeZone::system());
        let list = area.with_min_y(area.top() + HEADER);
        let mut inside = ui.new_child(UiBuilder::new().max_rect(list));
        let mut did = None;
        ScrollArea::vertical()
            .id_salt("recordings")
            .auto_shrink(false)
            .show_viewport(&mut inside, |ui, viewport| {
                ui.set_height(self.rows.len() as f32 * ROW);
                let top = ui.max_rect().top();
                // One more on each side, for the Tab key.
                let first = ((viewport.top() / ROW) as usize).saturating_sub(1);
                let last = (viewport.bottom() / ROW).ceil() as usize + 1;
                let rows = self.rows.iter_mut().enumerate();
                for (i, row) in rows.take(last).skip(first) {
                    let at = pos2(list.left(), top + i as f32 * ROW);
                    let rect = Rect::from_min_size(at, vec2(list.width(), ROW - 4.0));
                    ui.push_id(i, |ui| {
                        did = row.show(ui, rect, &now, palette, motion).or(did.take());
                    });
                }
            });
        did
    }
}

impl Row {
    fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        now: &ZonedDateTime,
        palette: &Palette,
        motion: &Motion,
    ) -> Option<Did> {
        let about = &self.recording.about;
        let when = when(about.start, now);
        let length = length(about.end.duration_since(about.start).as_secs());
        let title = format!("{when} · {length}");
        let count = |n: usize, one: &str| match n {
            0 => None,
            1 => Some(format!("1 {one}")),
            n => Some(format!("{n} {one}s")),
        };
        let events = [count(about.marks, "mark"), count(about.outages, "outage")];
        let events: Vec<_> = events.into_iter().flatten().collect();
        let events = events.join(" · ");

        let response = ui
            .interact(rect, ui.scope_id().with("recording"), Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        let label = format!("{title}, {}, {events}", about.hosts);
        let label = label.trim_end_matches(", ").to_owned();
        response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
        if response.gained_focus() {
            response.scroll_to_me(None);
        }
        let mut did = response
            .clicked()
            .then(|| Did::Open(self.recording.path.clone()));

        let (hover, press) = self.touch.step(&response, motion);
        let fill = palette
            .tonal
            .lerp_to_gamma(palette.muted, 0.1 * press)
            .gamma_multiply(hover);
        let painter = ui.painter();
        painter.rect_filled(rect.shrink(press), 14.0, fill);
        let middle = rect.center().y;
        let keep = Rect::from_center_size(
            pos2(rect.right() - 24.0, middle),
            vec2(IconButton::SIZE, IconButton::SIZE),
        );
        let events = painter.text(
            pos2(keep.left() - 8.0, middle),
            Align2::RIGHT_CENTER,
            events,
            theme::text(13.0),
            palette.muted,
        );
        let left = rect.left() + 14.0;
        let room = events.left() - 12.0 - left;
        let lines = [
            (&title, theme::strong(14.0), palette.ink, middle - 19.0),
            (&about.hosts, theme::text(12.5), palette.muted, middle + 1.0),
        ];
        for (text, font, color, y) in lines {
            text_within(painter, pos2(left, y), text, font, color, room);
        }

        let kept = self.recording.kept;
        let shown = f64::from(u8::from(kept));
        let shown = self.kept.toward(shown, motion, SNAPPY);
        let gone = self.recording.removed_on();
        let gone = gone.to_zoned_datetime(TimeZone::system());
        // Today at the earliest, as it is removed at the next start.
        let gone = day(&gone.max(now.clone()), now);
        let (name, hint) = if kept {
            (
                "Kept",
                "Kept. Click to have it removed when it is 30 days old".to_owned(),
            )
        } else {
            (
                "Keep",
                format!("Keep it. Otherwise it is removed on {gone}"),
            )
        };
        let toggled = self
            .keep
            .show(
                ui,
                keep,
                name,
                Surface::Hover,
                1.0,
                palette,
                motion,
                |painter, c, color| icons::keep(painter, c, color, shown),
            )
            .on_hover_text(hint)
            .clicked();
        if toggled && let Err(e) = self.recording.keep(!kept) {
            did = Some(Did::Fail(format!("Couldn’t change the recording: {e}.")));
        }
        if response.has_focus() {
            focus_ring(ui, &response, palette);
        }
        did
    }
}

/// "Today, 21:14"
fn when(time: Timestamp, now: &ZonedDateTime) -> String {
    let time = time.to_zoned_datetime(now.time_zone().clone());
    let day = match now.date() {
        today if time.date() == today => "Today".to_owned(),
        today if today.yesterday().is_ok_and(|day| time.date() == day) => "Yesterday".to_owned(),
        _ => day(&time, now),
    };
    format!("{day}, {}", time.strftime("%H:%M"))
}

/// "25 December", with the year if that is not obvious.
fn day(time: &ZonedDateTime, now: &ZonedDateTime) -> String {
    let away = time.duration_since(now).abs().as_hours();
    let format = if away < 24 * 300 {
        "%-d %B"
    } else {
        "%-d %B %Y"
    };
    time.strftime(format).to_string()
}

fn length(seconds: i64) -> String {
    match (seconds / 3600, seconds / 60 % 60, seconds) {
        (0, 0, s) => format!("{s} s"),
        (0, m, _) => format!("{m} min"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn times_are_short() {
        let now: ZonedDateTime = "2027-01-01T12:00+01:00[Europe/Stockholm]".parse().unwrap();
        for (time, text) in [
            ("2027-01-01T08:05Z", "Today, 09:05"),
            // It is a day later there than in UTC.
            ("2026-12-31T23:30Z", "Today, 00:30"),
            ("2026-12-31T20:14Z", "Yesterday, 21:14"),
            ("2026-12-25T20:14Z", "25 December, 21:14"),
            ("2025-12-25T20:14Z", "25 December 2025, 21:14"),
        ] {
            assert_eq!(when(time.parse().unwrap(), &now), text);
        }
        let lengths = [40, 60, 2880, 3600, 6500].map(length);
        assert_eq!(lengths, ["40 s", "1 min", "48 min", "1 h", "1 h 48 min"]);
    }
}
