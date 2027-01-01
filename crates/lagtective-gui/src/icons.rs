//! Every icon, drawn here so that they share one style: 1.5 pt lines with round
//! ends, and rounded corners.

use std::f32::consts::{FRAC_PI_4, TAU};

use eframe::egui::{
    self, Color32, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2, epaint::PathShape, pos2,
    vec2,
};

use crate::motion::{Motion, Spring, lerp, smoothstep};
use crate::session::Recording;

const WIDTH: f32 = 1.5;
/// Radius of the corners of a box.
const CORNER: f32 = 2.0;

/// A point of an outline, relative to the middle of the icon, and how much to
/// round the corner there.
type Point = (f32, f32, f32);

/// A line with round ends.
pub fn path(painter: &Painter, points: &[Pos2], stroke: Stroke) {
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return;
    };
    painter.line(points.to_vec(), stroke);
    for end in [first, last] {
        painter.circle_filled(*end, stroke.width / 2.0, stroke.color);
    }
}

/// The points of an outline around `c`, with its corners rounded.
fn rounded(c: Pos2, outline: &[Point], closed: bool) -> Vec<Pos2> {
    let count = outline.len();
    let at = |i: usize| c + vec2(outline[i % count].0, outline[i % count].1);
    let mut points = Vec::new();
    for (i, &(_, _, radius)) in outline.iter().enumerate() {
        let corner = at(i);
        let end = !closed && (i == 0 || i == count - 1);
        if end || radius <= 0.0 {
            points.push(corner);
            continue;
        }
        // Two corners that share a side get half of it each.
        let toward = |other: usize| {
            let side = at(other) - corner;
            let shared = closed || (1..count - 1).contains(&(other % count));
            let room = side.length() * if shared { 0.5 } else { 1.0 };
            corner + side.normalized() * radius.min(room)
        };
        let (from, to) = (toward(i + count - 1), toward(i + 1));
        for step in 0..=6 {
            let t = step as f32 / 6.0;
            points.push(from.lerp(corner, t).lerp(corner.lerp(to, t), t));
        }
    }
    points.dedup_by(|a, b| a.distance_sq(*b) < 0.01);
    points
}

/// Draw an open outline, or the given part of it from 0 to 1.
fn line(painter: &Painter, c: Pos2, outline: &[Point], part: f32, stroke: Stroke) {
    let points = rounded(c, outline, false);
    let total: f32 = points.windows(2).map(|p| p[0].distance(p[1])).sum();
    let mut left = total * part.clamp(0.0, 1.0);
    if left <= 0.0 {
        return;
    }
    let mut visible = vec![points[0]];
    for pair in points.windows(2) {
        let length = pair[0].distance(pair[1]);
        if left < length {
            visible.push(pair[0].lerp(pair[1], left / length));
            break;
        }
        visible.push(pair[1]);
        left -= length;
    }
    path(painter, &visible, stroke);
}

/// The theme that follows the system: a screen.
pub fn system(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let screen = Rect::from_center_size(c - vec2(0.0, 1.5), vec2(14.0, 9.5));
    painter.rect_stroke(screen, CORNER, stroke, StrokeKind::Middle);
    path(painter, &[c + vec2(-3.5, 6.5), c + vec2(3.5, 6.5)], stroke);
}

/// The light theme: a sun.
pub fn light(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    painter.circle_stroke(c, 3.25, stroke);
    for i in 0..8 {
        let direction = Vec2::angled(i as f32 * FRAC_PI_4);
        path(
            painter,
            &[c + direction * 5.75, c + direction * 7.25],
            stroke,
        );
    }
}

/// The dark theme: a moon.
pub fn dark(painter: &Painter, c: Pos2, color: Color32) {
    // Two circles overlap; the moon is what the second leaves of the first. The
    // angles are where they cross.
    let arc = |center: Pos2, radius: f32, from: f32, to: f32| {
        let points: Vec<_> = (0..=24)
            .map(|i| {
                let angle = lerp(from, to, i as f32 / 24.0).to_radians();
                center + Vec2::angled(angle) * radius
            })
            .collect();
        path(painter, &points, Stroke::new(WIDTH, color));
    };
    let c = c + vec2(-0.5, 0.5);
    arc(c, 6.5, 4.3, 265.7);
    arc(c + vec2(3.6, -3.6), 5.0, 54.8, 215.2);
}

/// Open a saved log: a folder.
pub fn folder(painter: &Painter, c: Pos2, color: Color32) {
    let outline = [
        (-7.0, -6.0, CORNER),
        (-2.0, -6.0, 1.0),
        (0.25, -3.5, 1.0),
        (7.0, -3.5, CORNER),
        (7.0, 6.0, CORNER),
        (-7.0, 6.0, CORNER),
    ];
    let points = rounded(c, &outline, true);
    painter.add(Shape::closed_line(points, Stroke::new(WIDTH, color)));
}

/// Show a file where it is: a folder with an arrow out of it.
pub fn show_in_folder(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let outline = [
        (-0.5, 6.0, 0.0),
        (-7.0, 6.0, CORNER),
        (-7.0, -6.0, CORNER),
        (-2.0, -6.0, 1.0),
        (0.25, -3.5, 1.0),
        (7.0, -3.5, CORNER),
        (7.0, -1.25, 0.0),
    ];
    line(painter, c, &outline, 1.0, stroke);
    let shaft = [(2.5, 6.25, 0.0), (7.0, 1.75, 0.0)];
    line(painter, c, &shaft, 1.0, stroke);
    let head = [(3.5, 1.75, 0.0), (7.0, 1.75, 1.0), (7.0, 5.25, 0.0)];
    line(painter, c, &head, 1.0, stroke);
}

/// The settings: a gear.
pub fn gear(painter: &Painter, c: Pos2, color: Color32) {
    const TEETH: usize = 8;
    let stroke = Stroke::new(WIDTH, color);
    let step = TAU / TEETH as f32;
    // Each tooth is narrower at its end. The corners are those of a drawing
    // with the angle in parts of a tooth.
    let outline: Vec<Point> = (0..TEETH)
        .flat_map(|tooth| {
            [(-0.29, 5.4), (-0.19, 7.25), (0.19, 7.25), (0.29, 5.4)].map(|(part, radius)| {
                let at = Vec2::angled((tooth as f32 + part) * step) * radius;
                (at.x, at.y, 0.75)
            })
        })
        .collect();
    let points = rounded(c, &outline, true);
    painter.add(Shape::closed_line(points, stroke));
    painter.circle_stroke(c, 2.25, stroke);
}

/// Remove this one: a small cross.
pub fn cross(painter: &Painter, c: Pos2, color: Color32) {
    const R: f32 = 3.0;
    let stroke = Stroke::new(WIDTH, color);
    path(painter, &[c + vec2(-R, -R), c + vec2(R, R)], stroke);
    path(painter, &[c + vec2(-R, R), c + vec2(R, -R)], stroke);
}

/// A moment of lag: a flag. `c` is the middle of it.
pub fn flag(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    line(
        painter,
        c,
        &[(-4.0, -6.5, 0.0), (-4.0, 6.5, 0.0)],
        1.0,
        stroke,
    );
    let cloth = [
        (-4.0, -6.0, 0.0),
        (5.5, -6.0, 1.0),
        (3.0, -2.5, 0.5),
        (5.5, 1.0, 1.0),
        (-4.0, 1.0, 0.0),
    ];
    line(painter, c, &cloth, 1.0, stroke);
}

/// Game mode: a gamepad.
pub fn gamepad(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let outline = [
        (-4.5, -4.5, 3.0),
        (4.5, -4.5, 3.0),
        (8.25, 5.5, 2.5),
        (4.75, 5.5, 1.5),
        (2.75, 2.5, 1.0),
        (-2.75, 2.5, 1.0),
        (-4.75, 5.5, 1.5),
        (-8.25, 5.5, 2.5),
    ];
    let points = rounded(c, &outline, true);
    painter.add(Shape::closed_line(points, stroke));
    path(
        painter,
        &[c + vec2(-4.5, -1.0), c + vec2(-1.5, -1.0)],
        stroke,
    );
    path(
        painter,
        &[c + vec2(-3.0, -2.5), c + vec2(-3.0, 0.5)],
        stroke,
    );
    painter.circle_filled(c + vec2(3.0, -1.0), 1.1, color);
}

/// Keep this one: a bookmark, filled as far as `kept`.
pub fn keep(painter: &Painter, c: Pos2, color: Color32, kept: f32) {
    let outline = [
        (-4.5, -6.5, CORNER),
        (4.5, -6.5, CORNER),
        (4.5, 6.5, 1.0),
        (0.0, 3.0, 1.0),
        (-4.5, 6.5, 1.0),
    ];
    // Not one shape, as only convex ones can be filled.
    for side in [-1.0, 1.0] {
        let half = [
            c + vec2(0.0, -6.5),
            c + vec2(3.5 * side, -6.5),
            c + vec2(4.5 * side, -5.5),
            c + vec2(4.5 * side, 6.0),
            c + vec2(0.0, 2.75),
        ];
        painter.add(Shape::convex_polygon(
            half.to_vec(),
            color.gamma_multiply(kept),
            Stroke::NONE,
        ));
    }
    let points = rounded(c, &outline, true);
    painter.add(Shape::closed_line(points, Stroke::new(WIDTH, color)));
}

/// Back to the start screen: a house.
pub fn home(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let roof = [(-7.5, 0.0, 0.0), (0.0, -6.75, 1.0), (7.5, 0.0, 0.0)];
    line(painter, c, &roof, 1.0, stroke);
    let walls = [
        (-5.0, -2.0, 0.0),
        (-5.0, 6.5, CORNER),
        (5.0, 6.5, CORNER),
        (5.0, -2.0, 0.0),
    ];
    line(painter, c, &walls, 1.0, stroke);
}

/// Two sheets, which turn into a tick once copied.
pub fn copy(painter: &Painter, c: Pos2, color: Color32, done: f32) {
    let sheets = (1.0 - done * 2.0).clamp(0.0, 1.0);
    if sheets > 0.0 {
        let stroke = Stroke::new(WIDTH, color.gamma_multiply(sheets));
        let front = Rect::from_min_max(c + vec2(-2.0, -2.0), c + vec2(6.5, 6.5));
        painter.rect_stroke(front, CORNER, stroke, StrokeKind::Middle);
        // The sheet behind is as large, and stops short of the one in front.
        let back = [
            (-4.5, 2.0, 0.0),
            (-6.5, 2.0, CORNER),
            (-6.5, -6.5, CORNER),
            (2.0, -6.5, CORNER),
            (2.0, -4.5, 0.0),
        ];
        line(painter, c, &back, 1.0, stroke);
    }
    let tick = [(-5.5, 0.5, 0.0), (-1.5, 4.5, 1.0), (6.0, -3.5, 0.0)];
    let stroke = Stroke::new(WIDTH, color);
    line(painter, c, &tick, done * 2.0 - 1.0, stroke);
}

/// An arrow that points up to a bar: back to the top.
pub fn top(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let bar = [(-5.0, -6.0, 0.0), (5.0, -6.0, 0.0)];
    line(painter, c, &bar, 1.0, stroke);
    let shaft = [(0.0, 6.0, 0.0), (0.0, -2.0, 0.0)];
    line(painter, c, &shaft, 1.0, stroke);
    let head = [(-4.0, 1.5, 0.0), (0.0, -2.5, 1.5), (4.0, 1.5, 0.0)];
    line(painter, c, &head, 1.0, stroke);
}

/// Go to a spike before this one, or after it: an arrowhead and a spike.
pub fn spike(painter: &Painter, c: Pos2, color: Color32, forward: bool) {
    let stroke = Stroke::new(WIDTH, color);
    let side = if forward { -1.0 } else { 1.0 };
    let head = [
        (-4.25 * side, -3.5, 0.0),
        (-7.5 * side, 0.0, 1.0),
        (-4.25 * side, 3.5, 0.0),
    ];
    line(painter, c, &head, 1.0, stroke);
    let spike = [
        (-1.5 * side, 4.5, 0.0),
        (0.75 * side, 4.5, 1.5),
        (3.0 * side, -6.0, 1.5),
        (5.25 * side, 4.5, 1.5),
        (7.5 * side, 4.5, 0.0),
    ];
    line(painter, c, &spike, 1.0, stroke);
}

/// Back to live: the dot at the end of the graph with its echo. `echo` runs
/// from 0 to 1 after each reply, and spreads through the waves.
pub fn live(painter: &Painter, c: Pos2, color: Color32, echo: f32) {
    painter.circle_filled(c, 2.0, color);
    let waves = [
        (4.75, smoothstep(0.0, 0.5, echo)),
        (7.75, smoothstep(0.3, 1.0, echo)),
    ];
    for (radius, shown) in waves {
        let stroke = Stroke::new(WIDTH, color.gamma_multiply(lerp(0.35, 1.0, shown)));
        for side in [0.0, 180.0] {
            let arc: Vec<_> = (0..=12)
                .map(|i| {
                    let angle: f32 = side + lerp(-46.0, 46.0, i as f32 / 12.0);
                    c + Vec2::angled(angle.to_radians()) * radius
                })
                .collect();
            path(painter, &arc, stroke);
        }
    }
}

/// Back to the end of something that is over: an arrow to a bar.
pub fn end(painter: &Painter, c: Pos2, color: Color32) {
    let stroke = Stroke::new(WIDTH, color);
    let bar = [(6.0, -5.0, 0.0), (6.0, 5.0, 0.0)];
    line(painter, c, &bar, 1.0, stroke);
    let shaft = [(-6.0, 0.0, 0.0), (2.0, 0.0, 0.0)];
    line(painter, c, &shaft, 1.0, stroke);
    let head = [(-1.5, -4.0, 0.0), (2.5, 0.0, 1.5), (-1.5, 4.0, 0.0)];
    line(painter, c, &head, 1.0, stroke);
}

/// The triangle of Start at 0, the square of Stop at 1, and anything between.
pub fn run(painter: &Painter, c: Pos2, color: Color32, running: f32) {
    const ROUND: f32 = 1.75;
    let t = running;
    // The corners before rounding, inset by the radius. A triangle is a square
    // with its two right corners pulled together.
    let half = lerp(6.5, 5.5, t) - ROUND;
    let left = c.x - lerp(4.5, 5.5, t) + ROUND;
    let right = c.x + lerp(7.0, 5.5, t) - ROUND;
    let corners = [
        pos2(left, c.y - half),
        pos2(right, c.y - half * t),
        pos2(right, c.y + half * t),
        pos2(left, c.y + half),
    ];
    // Which way each side faces. The right one has no length in the triangle.
    let facing = |i: usize| {
        let side = corners[(i + 1) % 4] - corners[i];
        if side.length() < 1e-3 {
            0.0
        } else {
            vec2(side.y, -side.x).angle()
        }
    };
    let mut points = Vec::new();
    for (i, corner) in corners.into_iter().enumerate() {
        let from = facing((i + 3) % 4);
        let turn = (facing(i) - from).rem_euclid(TAU);
        for step in 0..=6 {
            let angle = from + turn * step as f32 / 6.0;
            points.push(corner + Vec2::angled(angle) * ROUND);
        }
    }
    points.dedup_by(|a, b| a.distance_sq(*b) < 0.01);
    painter.add(Shape::Path(PathShape::convex_polygon(
        points,
        color,
        egui::epaint::PathStroke::NONE,
    )));
}

/// The icon for recording: an arrow into a tray while it is off, a page that gets
/// a new line for each write, and a tick on it once it is complete.
pub struct RecordIcon {
    written: u64,
    /// How far the newest line has come.
    writing: Spring,
    tick: Spring,
}

impl Default for RecordIcon {
    fn default() -> Self {
        Self {
            written: 0,
            writing: Spring::new(1.0),
            tick: Spring::new(0.0),
        }
    }
}

impl RecordIcon {
    /// Advance one frame. `written` counts the writes to the file, so nothing
    /// moves unless something was in fact written.
    pub fn step(&mut self, state: Recording, written: u64, motion: &Motion) -> (f32, f32) {
        if written != self.written {
            self.written = written;
            self.writing.restart(0.0);
        }
        let done = f64::from(u8::from(state == Recording::Done));
        (
            self.writing.toward(1.0, motion, 0.5),
            self.tick.toward(done, motion, 0.45),
        )
    }

    pub fn draw(
        &self,
        painter: &Painter,
        c: Pos2,
        color: Color32,
        state: Recording,
        (writing, tick): (f32, f32),
    ) {
        let stroke = Stroke::new(WIDTH, color);
        if state == Recording::Off {
            let shaft = [(0.0, -6.5, 0.0), (0.0, 1.5, 0.0)];
            line(painter, c, &shaft, 1.0, stroke);
            let head = [(-3.5, -2.0, 0.0), (0.0, 1.5, 1.5), (3.5, -2.0, 0.0)];
            line(painter, c, &head, 1.0, stroke);
            let tray = [
                (-6.5, 2.5, 0.0),
                (-6.5, 6.5, 3.0),
                (6.5, 6.5, 3.0),
                (6.5, 2.5, 0.0),
            ];
            line(painter, c, &tray, 1.0, stroke);
            return;
        }

        // A page with its top right corner folded down.
        let page = [
            (1.0, -7.5, 0.0),
            (6.0, -2.5, 0.0),
            (6.0, 7.5, 3.0),
            (-6.0, 7.5, 3.0),
            (-6.0, -7.5, 3.0),
        ];
        let outline = rounded(c, &page, true);
        painter.add(Shape::closed_line(outline, stroke));
        let fold = [(1.0, -7.5, 0.0), (1.0, -2.5, 2.0), (6.0, -2.5, 0.0)];
        line(painter, c, &fold, 1.0, stroke);
        if state == Recording::Done {
            let mark = [(-3.0, 2.0, 0.0), (-0.75, 4.25, 1.0), (3.25, 0.0, 0.0)];
            line(painter, c, &mark, tick, stroke);
            return;
        }

        // Three lines of text. A write moves them up and adds one below.
        const GAP: f32 = 2.75;
        let shift = smoothstep(0.0, 0.5, writing);
        let text = |id: u64, row: f32, length: f32, opacity: f32| {
            let y = -0.75 + GAP * row;
            let full = [6.0, 3.5, 4.75][(id % 3) as usize];
            let stroke = Stroke::new(1.25, color.gamma_multiply(opacity));
            let ends = [(-3.0, y, 0.0), (-3.0 + full, y, 0.0)];
            line(painter, c, &ends, length, stroke);
        };
        // Ids only pick the length, so wrapping around below zero is fine.
        let newest = self.written.wrapping_add(3);
        text(newest - 3, -shift, 1.0, 1.0 - shift);
        text(newest - 2, 1.0 - shift, 1.0, 1.0);
        text(newest - 1, 2.0 - shift, 1.0, 1.0);
        text(newest, 2.0, smoothstep(0.3, 1.0, writing), 1.0);
    }
}
