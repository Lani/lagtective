//! The drawings in `assets/brand`, which are shared with the website. They are
//! read from the files there and drawn as shapes, so they are sharp at any size
//! and follow the theme.

use std::sync::LazyLock;

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Stroke, pos2, vec2};

use crate::icons;
use crate::theme::{self, Palette};
use crate::widgets::text_on_baseline;

/// The sign of the horns, drawn in a box of this size around its middle.
const HORNS_BOX: f32 = 16.0;

struct Shape {
    points: Vec<Pos2>,
    triangles: Vec<[usize; 3]>,
}

static HORNS: LazyLock<Vec<Shape>> = LazyLock::new(|| {
    let shapes = outlines(include_str!("../assets/brand/horns.svg")).into_iter();
    let shape = |points: Vec<Pos2>| Shape {
        triangles: triangulate(&points),
        points,
    };
    shapes.map(shape).collect()
});

/// The handwritten l. The words are in the font of the app.
static MARK: LazyLock<Vec<Pos2>> = LazyLock::new(|| {
    let svg = include_str!("../assets/brand/apps-by-lani-mono.svg");
    outlines(svg).swap_remove(0)
});

/// Paint the horns in a box of `size` around `c`.
pub fn horns(painter: &Painter, c: Pos2, size: f32, color: Color32) {
    let scale = size / HORNS_BOX;
    let pixel = 1.0 / painter.pixels_per_point();
    for shape in HORNS.iter() {
        let points = shape.points.iter().map(|p| c + p.to_vec2() * scale);
        painter.add(fill(&points.collect::<Vec<_>>(), shape, pixel, color));
    }
}

/// Paint the logo "Apps by Lani" and return its place. `height` is that of the
/// drawing, which has some room above and below.
pub fn logo(painter: &Painter, left_top: Pos2, height: f32, palette: &Palette) -> Rect {
    // The numbers are those of the drawing.
    let scale = height / 24.0;
    let at = |x: f32, y: f32| left_top + vec2(x, y) * scale;
    let mark: Vec<_> = MARK.iter().map(|p| at(p.x, p.y)).collect();
    icons::path(painter, &mark, Stroke::new(2.0 * scale, palette.ink));
    let mut end = left_top;
    for (x, text, name, color) in [
        (21.0, "Apps by", false, palette.muted),
        (102.771, "Lani", true, palette.ink),
    ] {
        let font = theme::logo(20.95 * scale, name);
        end = text_on_baseline(painter, at(x, 18.0), text, font, color).max;
    }
    Rect::from_min_max(left_top, pos2(end.x, left_top.y + height))
}

/// Every outline in the paths of a drawing. Only knows what ours use: absolute
/// lines and curves, with a space between all numbers.
fn outlines(svg: &str) -> Vec<Vec<Pos2>> {
    let mut outlines: Vec<Vec<Pos2>> = Vec::new();
    for path in svg.split(" d=\"").skip(1) {
        let path = path.split('"').next().unwrap_or("");
        let starts = path.match_indices(|c: char| c.is_ascii_alphabetic());
        for (start, command) in starts {
            let rest = &path[start + 1..];
            let end = rest.find(|c: char| c.is_ascii_alphabetic());
            let numbers = rest[..end.unwrap_or(rest.len())].split_whitespace();
            let numbers: Vec<f32> = numbers.filter_map(|n| n.parse().ok()).collect();
            let p: Vec<_> = numbers
                .as_chunks()
                .0
                .iter()
                .map(|[x, y]| pos2(*x, *y))
                .collect();
            if command == "M" {
                outlines.push(Vec::new());
            }
            let Some(outline) = outlines.last_mut() else {
                continue;
            };
            let from = outline.last().copied().unwrap_or_default();
            let mut curve = |steps: usize, at: &dyn Fn(f32) -> Pos2| {
                outline.extend((1..=steps).map(|i| at(i as f32 / steps as f32)));
            };
            match (command, &p[..]) {
                ("M" | "L", [to]) => curve(1, &|_| *to),
                ("Q", [a, to]) => curve(6, &|t| from.lerp(*a, t).lerp(a.lerp(*to, t), t)),
                ("C", [a, b, to]) => curve(16, &|t| {
                    let (p, q, r) = (from.lerp(*a, t), a.lerp(*b, t), b.lerp(*to, t));
                    p.lerp(q, t).lerp(q.lerp(r, t), t)
                }),
                _ => {}
            }
        }
    }
    for outline in &mut outlines {
        outline.dedup_by(|a, b| a.distance(*b) < 0.01);
        if outline.len() > 1 && outline[0].distance(outline[outline.len() - 1]) < 0.01 {
            outline.pop();
        }
    }
    outlines
}

/// Positive if `c` is to the right of the way from `a` to `b`, on a screen.
fn turn(a: Pos2, b: Pos2, c: Pos2) -> f32 {
    let (ab, ac) = (b - a, c - a);
    ab.x * ac.y - ab.y * ac.x
}

/// Twice the area, positive if the outline is clockwise on a screen.
fn area(points: &[Pos2]) -> f32 {
    let next = points.iter().cycle().skip(1);
    let sides = points.iter().zip(next);
    sides.map(|(a, b)| a.x * b.y - b.x * a.y).sum()
}

/// Cut an outline, which may be concave, into triangles: one corner after the
/// other that sticks out and has nothing else in it.
fn triangulate(points: &[Pos2]) -> Vec<[usize; 3]> {
    let side = area(points).signum();
    let mut left: Vec<usize> = (0..points.len()).collect();
    let mut triangles = Vec::new();
    while left.len() > 2 {
        let count = left.len();
        let corner = |i: usize| {
            [
                left[(i + count - 1) % count],
                left[i],
                left[(i + 1) % count],
            ]
        };
        let is_ear = |i: &usize| {
            let ear = corner(*i);
            let [a, b, c] = ear.map(|p| points[p]);
            let inside = |p: Pos2| {
                let sides = [turn(a, b, p), turn(b, c, p), turn(c, a, p)];
                sides.iter().all(|s| s * side >= 0.0)
            };
            let mut others = left.iter().filter(|p| !ear.contains(p));
            turn(a, b, c) * side > 0.0 && !others.any(|p| inside(points[*p]))
        };
        // Only rounding can leave none. Then any will do.
        let ear = (0..count).find(is_ear).unwrap_or(0);
        triangles.push(corner(ear));
        left.remove(ear);
    }
    triangles
}

/// The shape with its edge softened over one pixel, as egui does with others.
fn fill(points: &[Pos2], shape: &Shape, pixel: f32, color: Color32) -> Mesh {
    let count = points.len();
    let side = area(points).signum();
    let mut mesh = Mesh::default();
    for (i, point) in points.iter().enumerate() {
        let (before, after) = (points[(i + count - 1) % count], points[(i + 1) % count]);
        let out = |from: Pos2, to: Pos2| (to - from).normalized().rot90() * side;
        let (a, b) = (out(before, *point), out(*point, after));
        let middle = (a + b).normalized();
        // Further at a corner, so that the sides move by the same. Not without
        // end, though.
        let middle = middle / middle.dot(a).max(0.5);
        mesh.colored_vertex(*point - middle * (pixel / 2.0), color);
        mesh.colored_vertex(*point + middle * (pixel / 2.0), Color32::TRANSPARENT);
        let (this, next) = (2 * i as u32, 2 * ((i + 1) % count) as u32);
        mesh.add_triangle(this, this + 1, next);
        mesh.add_triangle(this + 1, next, next + 1);
    }
    for [a, b, c] in &shape.triangles {
        mesh.add_triangle(2 * *a as u32, 2 * *b as u32, 2 * *c as u32);
    }
    mesh
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_horns_are_filled_exactly() {
        assert_eq!(HORNS.len(), 3);
        for shape in HORNS.iter() {
            assert_eq!(shape.triangles.len(), shape.points.len() - 2);
            let whole = area(&shape.points);
            let parts = shape.triangles.iter();
            let parts: Vec<_> = parts.map(|t| area(&t.map(|i| shape.points[i]))).collect();
            assert!(parts.iter().all(|part| part * whole > 0.0), "{parts:?}");
            let sum: f32 = parts.iter().sum();
            assert!((sum - whole).abs() < whole.abs() * 1e-3, "{sum} {whole}");
        }
    }

    #[test]
    fn the_edge_is_softened_outwards() {
        let square = [(0.0, 0.0), (4.0, 0.0), (4.0, 4.0), (0.0, 4.0)];
        for reverse in [false, true] {
            let mut points = square.map(|(x, y)| pos2(x, y)).to_vec();
            if reverse {
                points.reverse();
            }
            let triangles = triangulate(&points);
            let shape = Shape { points, triangles };
            let mesh = fill(&shape.points, &shape, 1.0, Color32::WHITE);
            let bounds = mesh.calc_bounds();
            assert!((bounds.width() - 5.0).abs() < 1e-3, "{bounds:?}");
            let solid = mesh.vertices.iter().filter(|v| v.color == Color32::WHITE);
            assert!(solid.into_iter().all(|v| (0.4..3.6).contains(&v.pos.x)));
        }
    }

    #[test]
    fn the_logo_starts_with_its_mark() {
        let bounds = Rect::from_points(&MARK);
        assert!((bounds.width() - 13.4).abs() < 0.1, "{bounds:?}");
    }
}
