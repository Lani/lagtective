//! The list of pings, newest first.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align2, Painter, Rect, Role, ScrollArea, Sense, Stroke, Ui, UiBuilder, WidgetInfo, pos2,
    vec2,
};

use crate::graph::draw_mark;
use crate::icons::{self, RecordIcon};
use crate::motion::{Motion, SNAPPY, Spring, smoothstep};
use crate::panel::HEADER;
use crate::recordings;
use crate::session::{Phase, Recording, Session, format_ms};
use crate::theme::{self, Palette};
use crate::widgets::{IconButton, Surface};

const ROW: f32 = 32.0;

pub struct Log {
    /// How far the rows are still above their place, in rows, after new ones
    /// came in at the top.
    shift: Spring,
    offset: f32,
    /// While the pointer is on the graph the log follows it.
    follow: Option<Follow>,
    copy: IconButton,
    copied: Option<Instant>,
    tick: Spring,
    record: IconButton,
    record_icon: RecordIcon,
    folder: IconButton,
    /// The last that was heard about the file.
    recording: (Recording, Option<PathBuf>, u64),
    top: IconButton,
    top_shown: Spring,
    /// On the way back to the newest ping.
    glide: Option<Spring>,
    /// The way back was just clicked.
    to_newest: bool,
    /// How many marks there were.
    marks: Option<usize>,
    /// The mark that is pointed at, and whether it was clicked.
    pub over_mark: Option<(usize, bool)>,
}

struct Follow {
    offset: Spring,
    /// Where to return to afterwards.
    home: f32,
}

impl Default for Log {
    fn default() -> Self {
        Self {
            shift: Spring::new(0.0),
            offset: 0.0,
            follow: None,
            copy: IconButton::default(),
            copied: None,
            tick: Spring::new(0.0),
            record: IconButton::default(),
            record_icon: RecordIcon::default(),
            folder: IconButton::default(),
            recording: Default::default(),
            top: IconButton::default(),
            top_shown: Spring::new(0.0),
            glide: None,
            to_newest: false,
            marks: None,
            over_mark: None,
        }
    }
}

impl Log {
    /// Whether the way back to the newest ping was clicked. Reported once.
    pub fn went_to_newest(&mut self) -> bool {
        std::mem::take(&mut self.to_newest)
    }

    /// For the pings of another target, but with the same file.
    pub fn restart(&mut self) {
        self.offset = 0.0;
        self.follow = None;
        self.glide = Some(Spring::new(0.0));
        self.shift.jump(0.0);
    }

    /// `highlight` is the sample pointed at in the graph, or the mark. Returns the one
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
        self.header(ui, rect, session, palette, motion);

        let list = Rect::from_min_max(
            pos2(rect.left(), rect.top() + HEADER),
            pos2(rect.right(), rect.bottom() - 10.0),
        );
        // The marks are among the pings, in the order of time. These are their
        // places, from the oldest row on.
        let marks: Vec<usize> = (session.marks.iter().enumerate())
            .map(|(i, mark)| i + session.samples.partition_point(|s| s.sent <= mark.at))
            .collect();
        let known = self.marks.replace(marks.len()).unwrap_or(marks.len());
        let arrived = arrived + marks.len().saturating_sub(known);
        let samples = session.samples.len();
        let count = samples + marks.len();
        let max_offset = (count as f32 * ROW - list.height()).max(0.0);
        let row_of = |sample: usize| {
            let sent = session.samples[sample].sent;
            let before = session.marks.partition_point(|mark| mark.at < sent);
            count - 1 - (sample + before)
        };
        let row_of_mark = |mark: usize| count - 1 - marks[mark];
        // Which row the graph is about.
        let highlight = highlight_mark
            .filter(|mark| *mark < marks.len())
            .map(row_of_mark)
            .or(highlight.filter(|i| *i < samples).map(row_of));

        // New rows push the list down, unless the user is reading further on.
        let mut forced = None;
        if arrived > 0 {
            let added = arrived as f32 * ROW;
            if let Some(glide) = &mut self.glide {
                glide.pos += f64::from(added);
            } else if let Some(follow) = &mut self.follow {
                if follow.home > 1.0 {
                    follow.home += added;
                }
                follow.offset.pos += f64::from(added);
            } else if self.offset > 1.0 {
                forced = Some(self.offset + added);
            } else {
                self.shift.pos += arrived.min(3) as f64;
            }
        }
        let shift = self.shift.toward(0.0, motion, 0.3);

        let using_list = ui.rect_contains_pointer(list);
        // Scrolling or pressing takes over from the way back to the top.
        if using_list && ui.input(|i| i.smooth_scroll_delta().y != 0.0 || i.pointer.any_pressed()) {
            self.glide = None;
        }
        if using_list {
            self.follow = None;
        } else if let Some(row) = highlight {
            let offset = f64::from(self.offset);
            let home = if self.glide.take().is_some() {
                0.0
            } else {
                self.offset
            };
            let follow = self.follow.get_or_insert(Follow {
                offset: Spring::new(offset),
                home,
            });
            let middle = row as f32 * ROW - (list.height() - ROW) / 2.0;
            follow.offset.target = f64::from(middle.clamp(0.0, max_offset));
        } else if let Some(follow) = &mut self.follow {
            follow.offset.target = f64::from(follow.home.min(max_offset));
        }
        if let Some(follow) = &mut self.follow {
            forced = Some(follow.offset.step(motion, SNAPPY));
            if highlight.is_none() && follow.offset.pos == follow.offset.target {
                self.follow = None;
            }
        }
        if let Some(glide) = &mut self.glide {
            forced = Some(glide.step(motion, SNAPPY));
            if glide.pos == glide.target {
                self.glide = None;
            }
        }

        // Offer the way back whenever the list is not at the top, whatever
        // moved it. On the way there it is as good as there.
        let at = match self.glide {
            Some(_) => 0.0,
            None => forced.unwrap_or(self.offset),
        };
        let away = f64::from(u8::from(at > ROW / 2.0));
        let top_shown = self.top_shown.toward(away, motion, SNAPPY);
        let top_button = Rect::from_center_size(
            pos2(
                list.center().x,
                list.bottom() - 24.0 + (1.0 - top_shown) * 10.0,
            ),
            vec2(IconButton::SIZE + 4.0, IconButton::SIZE + 4.0),
        );
        let on_button = top_shown > 0.01 && ui.rect_contains_pointer(top_button);

        let slowest = session
            .stats
            .max()
            .map_or(1.0, |d| d.as_secs_f32() * 1000.0);
        let mut hovered = None;
        self.over_mark = None;
        let over_mark = &mut self.over_mark;
        let mut list_ui = ui.new_child(UiBuilder::new().max_rect(list));
        let mut area = ScrollArea::vertical().id_salt("log").auto_shrink(false);
        if let Some(offset) = forced {
            area = area.vertical_scroll_offset(offset);
        }
        let output = area.show_viewport(&mut list_ui, |ui, viewport| {
            ui.set_height(count as f32 * ROW);
            let origin = ui.max_rect().top();
            let first = (viewport.top() / ROW) as usize;
            let last = ((viewport.bottom() / ROW).ceil() as usize + 3).min(count);
            for row in first..last {
                let place = count - 1 - row;
                let (index, is_mark) = match marks.binary_search(&place) {
                    Ok(mark) => (mark, true),
                    Err(before) => (place - before, false),
                };
                let y = origin + (row as f32 - shift) * ROW;
                let row_rect =
                    Rect::from_min_size(pos2(list.left() + 8.0, y), vec2(list.width() - 16.0, ROW));
                let response = {
                    let id = ui.scope_id().with((is_mark, index));
                    let sense = if is_mark {
                        Sense::CLICK
                    } else {
                        Sense::hover()
                    };
                    ui.interact(row_rect, id, sense)
                };
                let pointed = response.hovered() && !on_button;
                if pointed && is_mark {
                    *over_mark = Some((index, response.clicked()));
                } else if pointed {
                    hovered = Some(index);
                }
                let lit = pointed || highlight == Some(row);
                // Rows appear from below the header rather than popping up.
                let opacity = smoothstep(list.top() - ROW * 0.8, list.top(), y);
                if is_mark {
                    draw_mark_row(
                        ui, &response, session, index, row_rect, lit, opacity, palette,
                    );
                    continue;
                }
                draw_row(
                    ui, &response, session, index, row_rect, lit, opacity, slowest, palette,
                );
            }
        });
        self.offset = output.state.clamped_offset().y;

        if top_shown > 0.01 {
            let label = "Back to newest";
            if self
                .top
                .show(
                    ui,
                    top_button,
                    label,
                    Surface::Floating,
                    top_shown,
                    palette,
                    motion,
                    icons::top,
                )
                .on_hover_text(label)
                .clicked()
            {
                self.follow = None;
                // From far down, only glide the last stretch.
                let mut glide = Spring::new(f64::from(self.offset.min(3.0 * list.height())));
                glide.target = 0.0;
                self.glide = Some(glide);
                self.to_newest = true;
                ui.request_repaint();
            }
        }

        if count == 0 {
            ui.painter().text(
                list.center() - vec2(0.0, HEADER / 2.0),
                Align2::CENTER_CENTER,
                "Each ping shows up here",
                theme::text(14.0),
                palette.muted,
            );
        }
        hovered
    }

    fn header(
        &mut self,
        ui: &Ui,
        rect: Rect,
        session: &Session,
        palette: &Palette,
        motion: &Motion,
    ) {
        if let Some(recording) = session.recording() {
            self.recording = recording;
        }
        let middle = rect.top() + 30.0;
        if session.samples.is_empty() {
            return;
        }
        let copied = self.copied.is_some_and(|at| {
            let left = Duration::from_millis(1500).saturating_sub(at.elapsed());
            if !left.is_zero() {
                ui.request_repaint_after(left);
            }
            !left.is_zero()
        });
        let label = if copied { "Copied" } else { "Copy" };
        let hint = if copied {
            "Copied"
        } else {
            "Copy the whole log as text"
        };
        let tick = self
            .tick
            .toward(f64::from(u8::from(copied)), motion, SNAPPY);
        let size = vec2(IconButton::SIZE, IconButton::SIZE);
        let right = rect.right() - 14.0 - size.x / 2.0;
        let button = Rect::from_center_size(pos2(right, middle), size);
        let response = self
            .copy
            .show(
                ui,
                button,
                label,
                Surface::Hover,
                1.0,
                palette,
                motion,
                |painter, c, color| icons::copy(painter, c, color, tick),
            )
            .on_hover_text(hint);
        if response.clicked() {
            ui.copy_text(session.as_text());
            self.copied = Some(Instant::now());
            ui.request_repaint();
        }

        let (state, path, written) = &self.recording;
        let state = *state;
        let step = vec2(-size.x - 4.0, 0.0);
        let mut button = button.translate(step);
        // What was opened is a file already.
        if !matches!(session.phase, Phase::Opened(_)) {
            let place = path.as_ref().map(|path| path.display().to_string());
            let place = place.unwrap_or_default();
            let (label, hint) = match state {
                Recording::On => (
                    "Stop recording",
                    format!("Recording to {place}\nClick to stop. Pinging goes on"),
                ),
                Recording::Done => ("Recorded", format!("Recorded in {place}")),
                Recording::Off if path.is_some() => (
                    "Record",
                    "Go on recording, with the pings since it stopped".to_owned(),
                ),
                Recording::Off => (
                    "Record",
                    "Record the pings in a file, from the first one on".to_owned(),
                ),
            };
            let progress = self.record_icon.step(state, *written, motion);
            let icon = &self.record_icon;
            let response = if state == Recording::Done {
                // Nothing is left to do, so it only tells.
                icon.draw(
                    ui.painter(),
                    button.center(),
                    palette.muted,
                    state,
                    progress,
                );
                let id = ui.scope_id().with("recorded");
                let response = ui.interact(button, id, Sense::hover());
                response.widget_info(|| WidgetInfo::labeled(Role::Label, true, label));
                response
            } else {
                let draw = |painter: &Painter, c, color| {
                    icon.draw(painter, c, color, state, progress);
                };
                let on = Surface::Hover;
                self.record
                    .show(ui, button, label, on, 1.0, palette, motion, draw)
            };
            if response.on_hover_text(hint).clicked() {
                session.set_recording(state == Recording::Off, ui.ctx());
            }
            button = button.translate(step);
        }
        let Some(path) = path else { return };
        let (label, on, draw) = ("Show in folder", Surface::Hover, icons::show_in_folder);
        if self
            .folder
            .show(ui, button, label, on, 1.0, palette, motion, draw)
            .on_hover_text("Show the file in its folder")
            .clicked()
        {
            recordings::show_file(path);
        }
    }
}

#[expect(clippy::too_many_arguments)]
fn draw_row(
    ui: &Ui,
    response: &egui::Response,
    session: &Session,
    index: usize,
    rect: Rect,
    lit: bool,
    opacity: f32,
    slowest: f32,
    palette: &Palette,
) {
    let sample = &session.samples[index];
    let time = session.time_of(sample);
    let value = match &sample.result {
        Ok(ms) => format!("{} ms", format_ms(*ms)),
        Err(missing) => missing.label().to_owned(),
    };
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, format!("{time}, {value}")));

    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    if lit {
        painter.rect_filled(rect, 10.0, palette.tonal);
    }
    let middle = rect.center().y;
    let time_rect = painter.text(
        pos2(rect.left() + 12.0, middle),
        Align2::LEFT_CENTER,
        time,
        theme::text(13.0),
        palette.muted,
    );
    let (font, color) = match &sample.result {
        Ok(_) => (theme::strong(14.0), palette.ink),
        Err(missing) => (theme::strong(13.0), palette.missing(missing)),
    };
    let value_rect = painter.text(
        pos2(rect.right() - 12.0, middle),
        Align2::RIGHT_CENTER,
        value,
        font,
        color,
    );
    match &sample.result {
        Ok(ms) => {
            let ms = *ms;
            // A fixed column for the values keeps the bars comparable.
            let track = time_rect.right() + 16.0..=rect.right() - 12.0 - 66.0;
            let length = (track.end() - track.start()) * (ms / slowest).clamp(0.0, 1.0);
            let bar = Rect::from_min_size(
                pos2(*track.start(), middle - 2.0),
                vec2(length.max(4.0), 4.0),
            );
            if *track.end() > *track.start() + 8.0 {
                painter.rect_filled(bar, 2.0, palette.latency(ms));
            }
        }
        Err(missing) => {
            let center = pos2(value_rect.left() - 13.0, middle);
            let lost = missing.is_lost();
            draw_mark(&painter, center, 3.5, lost, Stroke::new(2.0, color));
        }
    }
}

/// A moment that was marked as lag.
#[expect(clippy::too_many_arguments)]
fn draw_mark_row(
    ui: &Ui,
    response: &egui::Response,
    session: &Session,
    index: usize,
    rect: Rect,
    lit: bool,
    opacity: f32,
    palette: &Palette,
) {
    let time = session.time_of_mark(&session.marks[index]);
    let label = format!("{time}, lag marked");
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    let mut painter = ui.painter().clone();
    painter.multiply_opacity(opacity);
    if lit {
        painter.rect_filled(rect, 10.0, palette.tonal);
    }
    let middle = rect.center().y;
    let left = pos2(rect.left() + 12.0, middle);
    let font = theme::text(13.0);
    painter.text(left, Align2::LEFT_CENTER, time, font, palette.muted);
    let right = pos2(rect.right() - 12.0, middle);
    let font = theme::strong(13.0);
    let text = painter.text(right, Align2::RIGHT_CENTER, "Lag marked", font, palette.ink);
    icons::flag(&painter, pos2(text.left() - 13.0, middle), palette.ink);
}
