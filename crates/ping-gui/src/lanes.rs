//! One lane for each router and host, below the graph and on the same time
//! axis, so that it shows how far along the way the pings still got.

use eframe::egui::{
    self, Color32, CursorIcon, FontId, Mesh, Painter, Pos2, Rect, Role, Sense, Stroke, StrokeKind,
    Ui, WidgetInfo, epaint::text::LayoutJob, pos2, text::TextWrapping, vec2,
};

use crate::graph::{View, draw_mark};
use crate::motion::{Motion, SMOOTH, Spring, lerp};
use crate::session::{Sample, Session, Track, format_ms};
use crate::theme::{self, Palette};
use crate::widgets::{Touch, focus_ring};

const ROW: f32 = 22.0;
/// The line of text above the lanes.
const CAPTION: f32 = 26.0;
const BELOW: f32 = 10.0;
/// The window margin, where the names and the text start.
const MARGIN: f32 = 20.0;
/// Between the names and the lanes.
const GAP: f32 = 12.0;
const MAX_NAME: f32 = 96.0;

/// The graph needs this much height for itself.
const MIN_GRAPH: f32 = 100.0;

const LINE: f32 = 4.0;
const BLOCK: f32 = 12.0;

#[derive(Default)]
pub struct Lanes {
    /// How far the lanes have opened, from 0 to 1.
    open: Option<Spring>,
    rows: Vec<Row>,
    /// The track of the lane that was clicked.
    pub picked: Option<usize>,
}

struct Row {
    touch: Touch,
    /// How far the lane has grown towards the newest sample.
    head: Spring,
    count: usize,
}

/// How much room the lanes take.
pub struct Room {
    pub height: f32,
    /// Where the graph has to start for the names to fit, at least.
    pub left: f32,
    open: f32,
    /// False if only the text fits.
    rows: bool,
}

impl Lanes {
    /// Show them at once, without opening them.
    pub fn open_now(&mut self) {
        self.open = Some(Spring::new(1.0));
    }

    /// `height` is what the graph and the lanes have together.
    pub fn room(&mut self, ui: &Ui, session: &Session, height: f32, motion: &Motion) -> Room {
        let count = session.tracks.len();
        let full = CAPTION + ROW * count as f32 + BELOW;
        let rows = height - full >= MIN_GRAPH;
        let wanted = f64::from(u8::from(count > 1));
        let open = self.open.get_or_insert(Spring::new(0.0));
        let open = open.toward(wanted, motion, SMOOTH);
        let name = |track: &Track| {
            let font = theme::strong(12.5);
            let name = ui
                .painter()
                .layout_no_wrap(track.label(), font, Color32::WHITE);
            name.size().x.min(MAX_NAME)
        };
        let widest = session.tracks.iter().map(name).fold(0.0, f32::max);
        Room {
            height: open * if rows { full } else { CAPTION },
            left: if rows {
                open * (MARGIN + widest + GAP)
            } else {
                0.0
            },
            open,
            rows,
        }
    }

    /// `cursor` is the time that is pointed at.
    #[expect(clippy::too_many_arguments)]
    pub fn show(
        &mut self,
        ui: &Ui,
        rect: Rect,
        room: &Room,
        view: View,
        session: &Session,
        cursor: Option<f64>,
        palette: &Palette,
        motion: &Motion,
    ) {
        if room.open < 0.01 || session.tracks.len() < 2 {
            return;
        }
        let mut painter = ui.painter_at(rect);
        painter.multiply_opacity(room.open);
        let lanes = session.lanes();
        let beside_names = Rect::from_min_max(pos2(view.plot.left(), rect.top()), rect.max);
        let beside_names = painter.with_clip_rect(beside_names);
        self.rows.resize_with(session.tracks.len(), || Row {
            touch: Touch::default(),
            head: Spring::new(1.0),
            count: usize::MAX,
        });

        let mut ignored = None;
        if room.rows {
            let top = rect.top() + CAPTION;
            if let Some(time) = cursor {
                let bottom = top + ROW * lanes.len() as f32;
                let line = Stroke::new(1.0, palette.muted.gamma_multiply(0.7));
                painter.vline(view.x(time), rect.top() + CAPTION..=bottom, line);
            }
            for (place, &index) in lanes.iter().enumerate() {
                let row = Rect::from_min_size(
                    pos2(rect.left(), top + ROW * place as f32),
                    vec2(rect.width(), ROW),
                );
                let track = &session.tracks[index];
                // Pings on their way to these pass this router.
                let behind = match track.hop {
                    Some(_) => &lanes[place + 1..],
                    None => &[],
                };
                let passed = |from, to| {
                    let mut behind = behind.iter().map(|i| &session.tracks[*i]);
                    behind.any(|track| track.answered(from, to))
                };
                let pointed = self.name(ui, &painter, row, view, session, index, palette, motion);
                let state = &mut self.rows[index];
                if state.count < track.samples.len() {
                    state.head.restart(0.0);
                }
                state.count = track.samples.len();
                let head = state.head.toward(1.0, motion, 0.3);
                draw_lane(
                    &beside_names,
                    view,
                    row.center().y,
                    &track.samples,
                    head,
                    passed,
                    palette,
                );
                if pointed && let Some(time) = cursor {
                    let half = track.interval.as_secs_f64() / 2.0;
                    let i = track.samples.partition_point(|s| s.sent < time - half);
                    let lost = |s: &&Sample| {
                        s.sent <= time + half && s.result.as_ref().is_err_and(|m| m.is_lost())
                    };
                    if let Some(sample) = track.samples.get(i).filter(lost)
                        && passed(sample.sent, sample.sent)
                    {
                        ignored = Some(track.label());
                    }
                }
            }
        }

        let (text, color) = match ignored {
            Some(name) => {
                let text = format!("{name} didn’t answer, but pings got past it");
                (text, palette.ink)
            }
            None => caption(session, view, cursor, palette),
        };
        let galley = one_line(
            &painter,
            text,
            theme::text(13.0),
            color,
            rect.width() - 40.0,
        );
        let middle = rect.top() + CAPTION / 2.0 - 3.0;
        let at = pos2(rect.left() + MARGIN, middle - galley.size().y / 2.0);
        painter.galley(at, galley, color);
    }

    /// The name in front of a lane. All of the lane can be clicked to show
    /// that target. Returns whether the pointer is on it.
    #[expect(clippy::too_many_arguments)]
    fn name(
        &mut self,
        ui: &Ui,
        painter: &Painter,
        row: Rect,
        view: View,
        session: &Session,
        index: usize,
        palette: &Palette,
        motion: &Motion,
    ) -> bool {
        let track = &session.tracks[index];
        let selected = session.shown() == index;
        let id = ui.scope_id().with(("lane", index));
        let mut response = ui.interact(row, id, Sense::click());
        response
            .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, selected, track.label()));
        let (hover, _) = self.rows[index].touch.step(&response, motion);
        if response.clicked() {
            self.picked = Some(index);
        }

        let end = view.plot.left() - GAP;
        let color = if selected {
            palette.ink
        } else {
            palette.muted.lerp_to_gamma(palette.ink, hover)
        };
        let font = if selected {
            theme::strong(12.5)
        } else {
            theme::text(12.5)
        };
        let width = end - row.left() - MARGIN;
        let name = one_line(painter, track.label(), font, color, width.max(0.0));
        let size = name.size();
        let at = pos2(end - size.x, row.center().y - size.y / 2.0);
        let pill = Rect::from_min_size(at, size).expand2(vec2(8.0, 2.0));
        if selected {
            painter.rect_filled(pill, pill.height() / 2.0, palette.tonal);
        }
        painter.galley(at, name, color);

        let on_name = |p: Pos2| p.x < view.plot.left();
        if response.hover_pos().is_some_and(on_name) {
            response = response.on_hover_cursor(CursorIcon::PointingHand);
            let mut hint = track.title();
            if track.stats.sent > 0 {
                hint += &format!(" · {:.1} % lost", track.stats.loss_percent());
            }
            if let Some(avg) = track.stats.avg() {
                let avg = format_ms(avg.as_secs_f32() * 1000.0);
                hint += &format!(" · {avg} ms on average");
            }
            response = response.on_hover_text(hint);
        }
        let hovered = response.hovered();
        focus_ring(ui, &response.with_new_rect(pill), palette);
        hovered
    }
}

fn one_line(
    painter: &Painter,
    text: String,
    font: FontId,
    color: Color32,
    width: f32,
) -> std::sync::Arc<egui::Galley> {
    let mut job = LayoutJob::simple_singleline(text, font, color);
    job.wrap = TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

/// What is known about the outage that is pointed at, or else the last one in
/// view.
fn caption(
    session: &Session,
    view: View,
    cursor: Option<f64>,
    palette: &Palette,
) -> (String, Color32) {
    let describe = |start: f64, text: &str| {
        let time = session.clock(start).strftime("%H:%M:%S");
        (format!("{time} · {text}"), palette.ink)
    };
    let margin = session.interval.as_secs_f64() / 2.0;
    if let Some(time) = cursor {
        let mut faults = session.faults();
        let found = faults.find(|(a, b, _)| (a - margin..=b + margin).contains(&time));
        if let Some((start, end, fault)) = found {
            return describe(start, &fault.text(end - start));
        }
    }
    // It takes a few seconds to be sure that no late reply will come.
    if let Some((from, to)) = session.recent_outage()
        && !session
            .faults()
            .any(|(start, end, fault)| fault.shared && start <= to && end >= from)
    {
        return describe(from, "Outage, finding out where…");
    }
    let (from, to) = (view.time(view.plot.left()), view.end);
    let mut in_view = session.faults().rev();
    if let Some((start, end, fault)) = in_view.find(|(a, b, _)| *a <= to && *b >= from) {
        return describe(start, &fault.text(end - start));
    }
    let text = match session.faults().next() {
        None => "No outages",
        Some(_) => "No outages in view",
    };
    (text.to_owned(), palette.muted)
}

/// A thin line in the colour of the latency, with a block for each loss. The
/// block is hollow if `passed` tells that the pings got past this router.
fn draw_lane(
    painter: &Painter,
    view: View,
    y: f32,
    samples: &[Sample],
    head: f32,
    passed: impl Fn(f64, f64) -> bool,
    palette: &Palette,
) {
    let from = samples.partition_point(|s| s.sent < view.time(view.plot.left() - 20.0));
    let to = samples.partition_point(|s| s.sent <= view.time(painter.clip_rect().right()));
    let range = from.saturating_sub(1)..(to + 1).min(samples.len());
    let half = (view.scale as f32 * 0.5).clamp(1.0, 8.0);
    let x_of = |i: usize| {
        let x = view.x(samples[i].sent);
        if i + 1 == samples.len() && i > 0 && !samples[i].after_gap {
            lerp(view.x(samples[i - 1].sent), x, head)
        } else {
            x
        }
    };
    // Slices have fixed bounds, or the colours would flicker while it moves.
    let slice = (1.5 / view.scale).max(1e-9).log2().ceil().exp2();

    let mut i = range.start;
    while i < range.end {
        let first = i;
        let kind = |s: &Sample| s.result.as_ref().err().map(|missing| missing.is_lost());
        let this = kind(&samples[first]);
        while i < range.end && kind(&samples[i]) == this && (i == first || !samples[i].after_gap) {
            i += 1;
        }
        let (left, right) = (x_of(first), x_of(i - 1));
        match this {
            None => {
                let mut points: Vec<(f32, f32)> = Vec::new();
                let mut last_slice = f64::NAN;
                for (k, sample) in (first..i).zip(&samples[first..i]) {
                    let ms = sample.result.as_ref().copied().unwrap_or(0.0);
                    let slice = (sample.sent / slice).floor();
                    match points.last_mut() {
                        // The slowest of each slice, so that none gets lost.
                        Some(point) if slice == last_slice => {
                            *point = (x_of(k), point.1.max(ms));
                        }
                        _ => points.push((x_of(k), ms)),
                    }
                    last_slice = slice;
                }
                draw_line(painter, view, y, &points, palette);
            }
            Some(true) => {
                let block = Rect::from_x_y_ranges(
                    left - half..=right + half,
                    y - BLOCK / 2.0..=y + BLOCK / 2.0,
                );
                let color = palette.lost.gamma_multiply(view.edge(block.right()));
                let radius = 3.0f32.min(block.width() / 2.0);
                if passed(samples[first].sent, samples[i - 1].sent) {
                    let stroke = Stroke::new(1.5f32.min(block.width() / 2.0), color);
                    painter.rect_stroke(block, radius, stroke, StrokeKind::Inside);
                } else {
                    painter.rect_filled(block, radius, color);
                    if block.width() >= 11.0 {
                        let cross = Stroke::new(1.5, palette.ground);
                        draw_mark(painter, block.center(), 2.5, true, cross);
                    }
                }
            }
            Some(false) => {
                let color = palette.muted.gamma_multiply(view.edge(right));
                painter.hline(left - half..=right + half, y, Stroke::new(1.5, color));
            }
        }
    }
}

fn draw_line(painter: &Painter, view: View, y: f32, points: &[(f32, f32)], palette: &Palette) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    let color = |x: f32, ms: f32| palette.latency(ms).gamma_multiply(view.edge(x));
    let mut mesh = Mesh::default();
    for (i, &(x, ms)) in points.iter().enumerate() {
        let color = color(x, ms);
        mesh.colored_vertex(pos2(x, y - LINE / 2.0), color);
        mesh.colored_vertex(pos2(x, y + LINE / 2.0), color);
        if i > 0 {
            let k = 2 * i as u32;
            mesh.add_triangle(k - 2, k - 1, k);
            mesh.add_triangle(k - 1, k, k + 1);
        }
    }
    painter.add(mesh);
    for (x, ms) in [*first, *last] {
        painter.circle_filled(pos2(x, y), LINE / 2.0, color(x, ms));
    }
}
