//! A row of bars for each stretch of the way, below the graph and on the same
//! time axis. A bar is the delay that this stretch added, so the row that
//! stands out is where the delay came from.

use std::sync::Arc;

use eframe::egui::{
    Align2, Color32, CornerRadius, CursorIcon, FontId, Galley, Painter, Rect, Role, Sense, Stroke,
    StrokeKind, Ui, WidgetInfo, epaint::text::LayoutJob, pos2, text::TextWrapping, vec2,
};

use crate::graph::{View, draw_mark};
use crate::motion::{Motion, SMOOTH, Spring};
use crate::session::{Sample, Session, format_ms};
use crate::theme::{self, Palette};
use crate::widgets::{Touch, focus_ring};

/// Height of a row, depending on the room there is.
const ROW: (f32, f32) = (24.0, 38.0);
const BELOW: f32 = 12.0;
/// The graph needs this much height for itself.
const MIN_GRAPH: f32 = 100.0;
/// The window margin, where the names start and the values end.
const MARGIN: f32 = 20.0;
/// Between the names and the bars.
const GAP: f32 = 12.0;
const MAX_NAME: f32 = 124.0;
/// Room for the values, with the margin.
const VALUES: f32 = 84.0;
/// Below this width the names are short.
const NARROW: f32 = 560.0;

/// The bars are at least this many points wide, and stand for more than one
/// ping if need be.
const MIN_BAR: f64 = 3.0;
const MAX_BAR: f32 = 14.0;
/// Full height is at least this much, so that normal variation stays small.
const LEAST_MS: f32 = 20.0;
const BLOCK: f32 = 14.0;

pub struct Bars {
    /// How far the rows have opened, from 0 to 1.
    open: Option<Spring>,
    rows: Vec<Row>,
    /// Delay at full height, in ms.
    top: Spring,
    /// The track whose name was clicked.
    pub picked: Option<usize>,
}

impl Default for Bars {
    fn default() -> Self {
        Self {
            open: None,
            rows: Vec::new(),
            top: Spring::new(f64::from(LEAST_MS)),
            picked: None,
        }
    }
}

struct Row {
    touch: Touch,
    /// How far the newest bar has grown.
    head: Spring,
    count: usize,
}

/// How much room the rows take.
pub struct Room {
    pub height: f32,
    /// What the names and the values need beside the graph.
    pub left: f32,
    pub right: f32,
    /// How far the rows have opened, from 0 to 1.
    pub open: f32,
    row: f32,
    narrow: bool,
}

/// What a bar shows, from the least to the most important.
#[derive(Clone, Copy, PartialEq, PartialOrd)]
enum Mark {
    NotSent,
    /// A router that did not answer while pings got past it.
    Ignored,
    Usual(f32),
    Unusual(f32),
    Lost,
}

impl Mark {
    fn of(sample: &Sample) -> Self {
        match (&sample.result, sample.insight.stretch) {
            (Err(missing), _) if !missing.is_lost() => Self::NotSent,
            (Err(_), _) if sample.insight.passed => Self::Ignored,
            (Err(_), _) => Self::Lost,
            (Ok(_), Some(stretch)) if stretch.unusual => Self::Unusual(stretch.added),
            (Ok(_), stretch) => Self::Usual(stretch.map_or(0.0, |s| s.added)),
        }
    }

    /// Whether several in a row are drawn as one.
    fn joins(self) -> bool {
        matches!(self, Self::NotSent | Self::Ignored | Self::Lost)
    }
}

impl Bars {
    /// Show them at once, without opening them.
    pub fn open_now(&mut self) {
        self.open = Some(Spring::new(1.0));
    }

    /// `height` is what the graph and the rows have together.
    pub fn room(
        &mut self,
        ui: &Ui,
        session: &Session,
        width: f32,
        height: f32,
        motion: &Motion,
    ) -> Room {
        let count = session.tracks.len();
        // The graph gets at least as much as all rows.
        let row = (height * 0.5 / count as f32).min(ROW.1);
        let row = row.min((height - MIN_GRAPH - BELOW) / count as f32);
        let wanted = f64::from(u8::from(count > 1 && row >= ROW.0));
        let open = self.open.get_or_insert(Spring::new(0.0));
        let open = open.toward(wanted, motion, SMOOTH);
        let row = row.max(ROW.0);
        let narrow = width < NARROW;
        let names = (0..count).map(|index| {
            let name = name(session, index, narrow);
            let font = theme::strong(12.5);
            let galley = ui.painter().layout_no_wrap(name, font, Color32::WHITE);
            galley.size().x.min(MAX_NAME)
        });
        let widest = names.fold(0.0, f32::max);
        Room {
            height: open * (row * count as f32 + BELOW),
            left: open * (MARGIN + widest + GAP),
            right: open * VALUES,
            open,
            row,
            narrow,
        }
    }

    /// `moment` is the time that is pointed at.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        room: &Room,
        view: View,
        session: &Session,
        moment: Option<f64>,
        palette: &Palette,
        motion: &Motion,
    ) {
        if room.open < 0.01 || session.tracks.len() < 2 {
            return;
        }
        let mut painter = ui.painter_at(rect);
        painter.multiply_opacity(room.open);
        // Between the names and the values.
        let inside = Rect::from_x_y_ranges(view.plot.x_range(), rect.y_range());
        let inside = painter.with_clip_rect(inside);
        self.rows.resize_with(session.tracks.len(), || Row {
            touch: Touch::default(),
            head: Spring::new(1.0),
            count: usize::MAX,
        });

        let marks: Vec<_> = session
            .tracks
            .iter()
            .map(|track| marks(&track.samples, track.interval.as_secs_f64(), view))
            .collect();
        let highest = marks.iter().flatten().map(|(_, _, mark)| match mark {
            Mark::Usual(ms) | Mark::Unusual(ms) => *ms,
            _ => 0.0,
        });
        self.top.target = f64::from(highest.fold(LEAST_MS, f32::max));
        let top = self.top.step(motion, SMOOTH);

        for (place, index) in session.near_to_far().into_iter().enumerate() {
            let row = Rect::from_min_size(
                pos2(rect.left(), rect.top() + room.row * place as f32),
                vec2(rect.width(), room.row),
            );
            let track = &session.tracks[index];
            let sample = match moment {
                Some(time) => track.at(time),
                None => current(session, index),
            };
            let mark = sample.map(Mark::of);
            let stands_out =
                moment.is_some() && matches!(mark, Some(Mark::Unusual(_) | Mark::Lost));
            self.name(
                ui, &painter, row, room, view, session, index, stands_out, palette, motion,
            );

            let state = &mut self.rows[index];
            if state.count < track.samples.len() {
                state.head.restart(0.0);
            }
            state.count = track.samples.len();
            let head = state.head.toward(1.0, motion, 0.3);
            let newest = track.samples.last().map(|s| s.sent);
            let ground = Stroke::new(1.0, palette.hairline);
            let line = view.plot.left()..=view.plot.right();
            painter.hline(line, row.bottom() - 4.0, ground);
            draw_row(
                &inside,
                view,
                row,
                &marks[index],
                (newest, head),
                top,
                palette,
            );

            let first = place == 0;
            let (text, color) = match mark {
                None => ("–".to_owned(), palette.muted),
                Some(Mark::NotSent) => ("Not sent".to_owned(), palette.muted),
                Some(Mark::Ignored) => ("No answer".to_owned(), palette.muted),
                Some(Mark::Lost) => ("Lost".to_owned(), palette.lost),
                Some(Mark::Usual(ms) | Mark::Unusual(ms)) => {
                    let sign = if first { "" } else { "+" };
                    let color = match mark {
                        Some(Mark::Unusual(_)) => palette.slow_text,
                        _ => palette.muted,
                    };
                    let ms = if ms < 0.05 {
                        "0".to_owned()
                    } else {
                        format_ms(ms)
                    };
                    (format!("{sign}{ms} ms"), color)
                }
            };
            let font = if color == palette.muted {
                theme::text(12.5)
            } else {
                theme::strong(12.5)
            };
            let at = pos2(rect.right() - MARGIN, row.bottom() - 13.0);
            painter.text(at, Align2::RIGHT_CENTER, text, font, color);
        }
    }

    /// The name in front of a row. Clicking it shows that target in the graph.
    #[expect(clippy::too_many_arguments)]
    fn name(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        row: Rect,
        room: &Room,
        view: View,
        session: &Session,
        index: usize,
        stands_out: bool,
        palette: &Palette,
        motion: &Motion,
    ) {
        let track = &session.tracks[index];
        let selected = session.shown() == index;
        let id = ui.scope_id().with(("row", index));
        let area = row.with_max_x(view.plot.left() - GAP / 2.0);
        let mut response = ui
            .interact(area, id, Sense::click())
            .on_hover_cursor(CursorIcon::PointingHand);
        response
            .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, track.label()));
        let (hover, _) = self.rows[index].touch.step(&response, motion);
        if response.clicked() {
            self.picked = Some(index);
        }

        let end = view.plot.left() - GAP;
        let color = if selected || stands_out {
            palette.ink
        } else {
            palette.muted.lerp_to_gamma(palette.ink, hover)
        };
        let font = if selected {
            theme::strong(12.5)
        } else {
            theme::text(12.5)
        };
        let width = (end - row.left() - MARGIN).max(0.0);
        let name = one_line(
            painter,
            name(session, index, room.narrow),
            font,
            color,
            width,
        );
        let size = name.size();
        let at = pos2(end - size.x, row.bottom() - 13.0 - size.y / 2.0);
        let pill = Rect::from_min_size(at, size).expand2(vec2(8.0, 2.0));
        if selected {
            painter.rect_filled(pill, pill.height() / 2.0, palette.tonal);
        }
        painter.galley(at, name, color);

        if response.hovered() {
            let mut hint = track.title();
            if track.stats.sent > 0 {
                hint += &format!(" · {:.1} % lost", track.stats.loss_percent());
            }
            if let Some(avg) = track.stats.avg() {
                let avg = format_ms(avg.as_secs_f32() * 1000.0);
                hint += &format!(" · {avg} ms on average in all");
            }
            if !selected {
                hint += "\nClick to show it in the graph";
            }
            response = response.on_hover_text(hint);
        }
        focus_ring(ui, &response.with_new_rect(pill), palette);
    }
}

/// The sample that belongs to the newest one of the target in the graph, so that
/// the values add up to the large number. Until there is one, the last before it.
fn current(session: &Session, index: usize) -> Option<&Sample> {
    let track = &session.tracks[index];
    let time = session.samples.last()?.sent;
    track.at(time).or_else(|| {
        let before = track.samples.partition_point(|s| s.sent < time);
        track.samples.get(before.checked_sub(1)?)
    })
}

/// The stretch that ends at this target.
fn name(session: &Session, index: usize, short: bool) -> String {
    let track = &session.tracks[index];
    let routers = session.tracks.iter().filter_map(|t| t.hop);
    if short {
        return track.label();
    }
    match (track.hop, routers.clone().max()) {
        (Some(hop), _) => match routers.filter(|h| *h < hop).max() {
            Some(before) => format!("Hop {before} to hop {hop}"),
            None => format!("To hop {hop}"),
        },
        (None, Some(_)) => format!("On to {}", track.label()),
        (None, None) => track.label(),
    }
}

fn one_line(
    painter: &Painter,
    text: String,
    font: FontId,
    color: Color32,
    width: f32,
) -> Arc<Galley> {
    let mut job = LayoutJob::simple_singleline(text, font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// What to draw for the samples in view, each with the time it begins and ends.
/// If there are many, a mark is the most important of a slice of time.
fn marks(samples: &[Sample], interval: f64, view: View) -> Vec<(f64, f64, Mark)> {
    let from = samples.partition_point(|s| s.sent < view.time(view.plot.left()) - interval);
    let to = samples.partition_point(|s| s.sent <= view.end + interval);
    let dense = interval * view.scale < MIN_BAR;
    // Slices have fixed bounds, or the bars would flicker while they move.
    let slice = (MIN_BAR / view.scale).max(1e-9).log2().ceil().exp2();
    let mut marks: Vec<(f64, f64, Mark)> = Vec::new();
    for sample in &samples[from..to] {
        let mark = Mark::of(sample);
        if !dense {
            let half = interval / 2.0;
            marks.push((sample.sent - half, sample.sent + half, mark));
            continue;
        }
        let start = (sample.sent / slice).floor() * slice;
        match marks.last_mut() {
            Some(last) if last.0 == start => {
                if mark > last.2 {
                    last.2 = mark;
                }
            }
            _ => marks.push((start, start + slice, mark)),
        }
    }
    marks
}

fn draw_row(
    painter: &Painter,
    view: View,
    row: Rect,
    marks: &[(f64, f64, Mark)],
    (newest, head): (Option<f64>, f32),
    top: f32,
    palette: &Palette,
) {
    let base = row.bottom() - 4.0;
    let room = row.height() - 8.0;
    let mut i = 0;
    while i < marks.len() {
        let (start, mut end, mark) = marks[i];
        i += 1;
        if mark.joins() {
            while let Some((next, until, other)) = marks.get(i)
                && *other == mark
                && *next - end < (until - next) * 0.5
            {
                end = *until;
                i += 1;
            }
        }
        let grown = if newest.is_some_and(|t| (start..end).contains(&t)) && i == marks.len() {
            head
        } else {
            1.0
        };
        let (left, right) = (view.x(start), view.x(end));
        let edge = view.edge(right);
        let block = Rect::from_x_y_ranges(left + 0.5..=right - 0.5, base - BLOCK..=base);
        let radius = 3.0f32.min(block.width() / 2.0);
        match mark {
            Mark::Usual(ms) | Mark::Unusual(ms) => {
                let unusual = matches!(mark, Mark::Unusual(_));
                let least = if unusual { 5.0 } else { 2.0 };
                let height = (ms / top).min(1.0) * room;
                let height = height.max(least) * grown;
                let width = (right - left - 1.0).clamp(1.0, MAX_BAR);
                let middle = (left + right) / 2.0;
                let bar = Rect::from_x_y_ranges(
                    middle - width / 2.0..=middle + width / 2.0,
                    base - height..=base,
                );
                let color = if unusual {
                    palette.slow
                } else {
                    palette.latency(0.0).gamma_multiply(0.55)
                };
                let round = (width / 2.0).min(2.0) as u8;
                let radius = CornerRadius {
                    nw: round,
                    ne: round,
                    sw: 0,
                    se: 0,
                };
                painter.rect_filled(bar, radius, color.gamma_multiply(edge));
            }
            Mark::Lost => {
                let color = palette.lost.gamma_multiply(edge * grown.max(0.3));
                painter.rect_filled(block, radius, color);
                if block.width() >= 11.0 {
                    let cross = Stroke::new(1.5, palette.ground);
                    draw_mark(painter, block.center(), 2.5, true, cross);
                }
            }
            Mark::Ignored => {
                let width = 1.5f32.min(block.width() / 2.0);
                let stroke = Stroke::new(width, palette.muted.gamma_multiply(edge));
                painter.rect_stroke(block, radius, stroke, StrokeKind::Inside);
            }
            Mark::NotSent => {
                let line = Stroke::new(1.5, palette.muted.gamma_multiply(edge));
                painter.hline(block.x_range(), base - BLOCK / 2.0, line);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lagtective_core::Target;

    #[test]
    fn values_are_about_the_ping_in_the_large_number() {
        let host = Target::new("1.1.1.1", "1.1.1.1".parse().unwrap());
        let near = Target::hop(1, "192.168.1.1".parse().unwrap());
        let far = Target::hop(2, "203.0.113.1".parse().unwrap());
        // The first router is one ping ahead, and the second one behind.
        let session = Session::recorded_all(&[
            (host, vec![Some(7.0), Some(8.0), Some(9.0)]),
            (near, vec![Some(1.0), Some(2.0), Some(3.0), Some(27.0)]),
            (far, vec![Some(4.0), Some(5.0)]),
        ]);
        let shown = |index| current(&session, index).unwrap().result.clone().ok();
        assert_eq!([0, 1, 2].map(shown), [Some(9.0), Some(3.0), Some(5.0)]);
    }
}
