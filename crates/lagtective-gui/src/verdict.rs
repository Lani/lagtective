//! What all pings together say: where the trouble is, and how sure that is.

use std::time::Duration;

use eframe::egui::{
    self, Align2, Color32, Rect, Role, ScrollArea, Sense, Ui, UiBuilder, WidgetInfo, pos2, vec2,
};
use jiff::Timestamp;
use lagtective_core::{Finding, Verdict};

use crate::session::{Phase, Session};
use crate::theme::{self, Palette};
use crate::widgets::focus_ring;

const ROW: f32 = 32.0;
/// From this width on, the rows are beside the text.
const WIDE: f32 = 560.0;
/// Room for the text, so that the rows stay in place when it changes.
const TEXT: f32 = 96.0;
/// In a panel lower than this, the rows follow the text right away instead, so
/// that they can be seen to go on below.
const LOW: f32 = 320.0;

#[derive(Default)]
pub struct View {
    /// The row that was clicked last, and which of its moments was gone to.
    last: Option<(String, usize)>,
}

/// One line: a name and what is known about it.
struct Row {
    name: String,
    value: String,
    color: Color32,
    strong: bool,
    /// A dot before the value, in a colour that says how good it is.
    dot: Option<Color32>,
    hint: &'static str,
    /// Moments to go to, the worst first.
    moments: Vec<Timestamp>,
}

impl View {
    /// Returns the moment that was asked for with a click.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        rect: Rect,
        session: &Session,
        palette: &Palette,
    ) -> Option<Timestamp> {
        let Some(verdict) = session.verdict.as_deref() else {
            let text = if session.is_active() {
                "What the pings say shows up here"
            } else {
                "No pings to tell anything from"
            };
            let (center, font) = (rect.center() - vec2(0.0, 20.0), theme::text(14.0));
            ui.painter()
                .text(center, Align2::CENTER_CENTER, text, font, palette.muted);
            return None;
        };
        let inner = rect.shrink2(vec2(20.0, 0.0));
        let wide = inner.width() >= WIDE;
        let mut asked = None;
        let mut child = ui.new_child(UiBuilder::new().max_rect(rect));
        let area = ScrollArea::vertical().id_salt("verdict").auto_shrink(false);
        area.show(&mut child, |ui| {
            let top = ui.max_rect().top();
            let width = if wide {
                (inner.width() - 32.0) / 2.0
            } else {
                inner.width()
            };
            let text = Rect::from_min_size(pos2(inner.left(), top + 2.0), vec2(width, TEXT));
            let used = draw_text(ui, text, session, verdict, palette);
            let (left, mut y) = if wide {
                (text.right() + 32.0, top)
            } else {
                (
                    inner.left(),
                    top + used.max(if rect.height() < LOW { 0.0 } else { TEXT }),
                )
            };
            let groups = [
                places(session, verdict, palette),
                checks(session, verdict, palette),
            ];
            for (i, rows) in groups.iter().enumerate() {
                if i > 0 && !groups[0].is_empty() {
                    let line = egui::Stroke::new(1.0, palette.hairline);
                    ui.painter().hline(left..=left + width, y + 6.0, line);
                    y += 12.0;
                }
                for row in rows {
                    let place = Rect::from_min_size(pos2(left, y), vec2(width, ROW));
                    if self.draw_row(ui, place, row, palette) {
                        asked = Some(self.next(row));
                    }
                    y += ROW;
                }
            }
            ui.set_height(y - top + 4.0);
        });
        asked
    }

    /// The worst moment first, and then one after the other.
    fn next(&mut self, row: &Row) -> Timestamp {
        let index = match &self.last {
            Some((name, index)) if *name == row.name => (index + 1) % row.moments.len(),
            _ => 0,
        };
        self.last = Some((row.name.clone(), index));
        row.moments[index]
    }

    fn draw_row(&self, ui: &Ui, rect: Rect, row: &Row, palette: &Palette) -> bool {
        let leads = !row.moments.is_empty();
        let sense = if leads {
            Sense::click()
        } else {
            Sense::hover()
        };
        let id = ui.scope_id().with(("verdict", &row.name));
        let mut response = ui.interact(rect.expand2(vec2(10.0, 0.0)), id, sense);
        if leads {
            response = response.on_hover_cursor(egui::CursorIcon::PointingHand);
            if response.hovered() || response.has_focus() {
                ui.painter().rect_filled(response.rect, 10.0, palette.tonal);
            }
            let label = format!("{}: {}", row.name, row.value);
            response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
            focus_ring(ui, &response, palette);
        }
        let painter = ui.painter();
        let middle = rect.center().y;
        let font = theme::text(13.5);
        let at = pos2(rect.left(), middle);
        painter.text(at, Align2::LEFT_CENTER, &row.name, font, palette.ink);
        let mut right = rect.right();
        if leads {
            let stroke = egui::Stroke::new(1.5, palette.muted);
            let tip = pos2(right, middle);
            let (up, down) = (tip + vec2(-4.0, -4.0), tip + vec2(-4.0, 4.0));
            crate::icons::path(painter, &[up, tip, down], stroke);
            right -= 12.0;
        }
        let font = if row.strong {
            theme::strong(13.5)
        } else {
            theme::text(13.5)
        };
        let at = pos2(right, middle);
        let value = painter.text(at, Align2::RIGHT_CENTER, &row.value, font, row.color);
        if let Some(color) = row.dot {
            painter.circle_filled(pos2(value.left() - 10.0, middle), 4.0, color);
        }
        let clicked = response.clicked();
        if !row.hint.is_empty() {
            response.on_hover_text(row.hint);
        }
        clicked
    }
}

/// The headline and what it is based on. Returns the height.
fn draw_text(ui: &Ui, rect: Rect, session: &Session, verdict: &Verdict, palette: &Palette) -> f32 {
    let running = session.is_active();
    let painter = ui.painter();
    let (headline, reason) = (verdict.headline(running), verdict.reason(running));
    let (font, width) = (theme::strong(17.0), rect.width());
    let title = painter.layout(headline.clone(), font, palette.ink, width);
    let text = painter.layout(reason.clone(), theme::text(13.5), palette.muted, width);
    let below = rect.min + vec2(0.0, title.size().y + 6.0);
    let used = below.y - rect.top() + text.size().y + 12.0;
    let id = ui.scope_id().with("verdict text");
    let label = format!("{headline}. {reason}");
    let response = ui.interact(rect, id, Sense::hover());
    response.widget_info(|| WidgetInfo::labeled(Role::Label, true, &label));
    painter.galley(rect.min, title, palette.ink);
    painter.galley(below, text, palette.muted);
    used
}

fn places(session: &Session, verdict: &Verdict, palette: &Palette) -> Vec<Row> {
    const GO: &str = "Show the worst one in the graph. Click again for the others";
    let row = |name: String, finding: &Finding| Row {
        name,
        value: finding.text(),
        color: if finding.losses > 0 {
            palette.lost
        } else if finding.count() > 0 {
            palette.slow_text
        } else {
            palette.muted
        },
        strong: finding.count() > 0,
        dot: None,
        hint: if finding.worst.is_some() { GO } else { "" },
        moments: moments(finding),
    };
    let mut rows = Vec::new();
    for (name, finding) in verdict.rows() {
        let mut row = row(name, finding);
        // With nothing to confirm it, it is no more than a hint.
        if finding.host.is_some() {
            row.color = palette.muted;
            row.strong = false;
        }
        if verdict.is_learning() {
            row.value = "Not yet".to_owned();
        }
        rows.push(row);
    }
    if session.looks_for_routers() {
        rows.insert(0, row("Routers".to_owned(), &verdict.unplaced));
        rows[0].value = "Looking for them…".to_owned();
        rows[0].color = palette.muted;
        rows[0].strong = false;
        rows[0].moments.clear();
    }
    rows
}

fn moments(finding: &Finding) -> Vec<Timestamp> {
    let starts = finding.times.iter().map(|(start, _)| *start);
    let others = starts.filter(|start| Some(*start) != finding.worst);
    finding.worst.into_iter().chain(others).collect()
}

fn checks(session: &Session, verdict: &Verdict, palette: &Palette) -> Vec<Row> {
    let running = session.is_active();
    let opened = matches!(session.phase, Phase::Opened(_));
    let needs = |time: Option<Duration>| match time {
        Some(time) if running => needs(time),
        _ => "Too few pings".to_owned(),
    };
    let check = |name: &str, known: Option<String>, otherwise: String, hint| Row {
        name: name.to_owned(),
        color: match known {
            Some(_) => palette.ink,
            None => palette.muted,
        },
        value: known.unwrap_or(otherwise),
        strong: false,
        dot: None,
        hint,
        moments: Vec::new(),
    };
    let mut lost = check(
        "Lost pings",
        verdict.loss_text(),
        needs(verdict.loss_needs()),
        "Moments in which no host answered. It takes about 300 pings without a loss \
         to rule out that 1 in 100 gets lost",
    );
    if verdict.lost > 0 {
        lost.color = palette.lost;
    }
    let mut jitter = check(
        "Jitter",
        verdict.jitter_text(),
        needs(verdict.jitter_needs()),
        "How much the latency changes from one ping to the next, on average. Below 10 ms \
         is steady. From 30 ms on, calls can suffer, and maybe games",
    );
    jitter.dot = verdict.steadiness().map(|s| palette.rating(s));
    let link = verdict.link.map(|link| link.to_string());
    let unknown = if opened { "Not recorded" } else { "Unknown" };
    vec![
        lost,
        jitter,
        check(
            "Connection",
            link,
            unknown.to_owned(),
            "How this computer is connected to the network",
        ),
    ]
}

/// "Needs 4 more min". Rounded, as a number that counts down draws the eye.
fn needs(time: Duration) -> String {
    match time.as_secs_f64() {
        s if s > 90.0 => format!("Needs {:.0} more min", (s / 60.0).ceil()),
        s => format!("Needs {:.0} more s", (s / 10.0).ceil().max(1.0) * 10.0),
    }
}
