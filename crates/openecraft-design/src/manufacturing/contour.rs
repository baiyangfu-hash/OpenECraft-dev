//! The path of a round tool along the inside of a cutout: straight runs and the arcs of its corners, for turned
//! cutouts and those with rounded corners.

use crate::geom::{p, P};
use crate::model::manufacturing::ContourMove;
use crate::production::Opening;

type Point = [f64; 2];

/// Shorter than this is no move, mm.
const SMALL: f64 = 1e-3;

/// A move of the path: its end, the centre of its arc and whether that runs clockwise.
type Move = (Point, Option<Point>, bool);

/// The path of the centre of a tool of radius `tool` along the inside of an outline. `corners` run
/// counter-clockwise (y up) and are rounded with `radius`; the path runs the same way round, from behind the first
/// corner on and back to there. A corner sharper than the tool keeps the radius of the tool, and the tool rolls round
/// a corner that points inwards (which is not rounded).
fn inside(corners: &[Point], radius: f64, tool: f64) -> Vec<Move> {
    let n = corners.len();
    let unit = |a: Point, b: Point| {
        let d = [b[0] - a[0], b[1] - a[1]];
        let l = d[0].hypot(d[1]).max(1e-9);
        [d[0] / l, d[1] / l]
    };
    let rest = (radius - tool).max(0.0);
    // The way into each corner, its centre, the way out and whether it points inwards.
    let turns: Vec<([Point; 3], bool)> = (0..n)
        .map(|i| {
            let (from, at, to) = (corners[(i + n - 1) % n], corners[i], corners[(i + 1) % n]);
            let (come, go) = (unit(from, at), unit(at, to));
            let left = |d: Point, r: f64, c: Point| [c[0] - d[1] * r, c[1] + d[0] * r];
            let turn = come[0] * go[1] - come[1] * go[0];
            if turn < -1e-9 {
                return ([left(come, tool, at), at, left(go, tool, at)], true);
            }
            let half = [go[0] - come[0], go[1] - come[1]];
            // |half| is twice the cosine of half the corner's angle, the cross product the sine of all of it.
            let long = half[0].hypot(half[1]);
            if long < 1e-6 {
                // Straight on.
                let q = left(go, tool, at);
                return ([q, q, q], false);
            }
            let far = radius.max(tool) / (turn / long).max(1e-9) / long;
            let centre = [at[0] + half[0] * far, at[1] + half[1] * far];
            ([left(come, -rest, centre), centre, left(go, -rest, centre)], false)
        })
        .collect();
    let mut path: Vec<Move> = vec![(turns[0].0[2], None, false)];
    let mut go = |to: Point, centre: Option<Point>, clockwise: bool| {
        let last = path[path.len() - 1].0;
        if (to[0] - last[0]).hypot(to[1] - last[1]) > SMALL {
            path.push((to, centre, clockwise));
        }
    };
    for i in 1..=n {
        let ([come, centre, out], inwards) = turns[i % n];
        go(come, None, false);
        go(out, Some(centre), inwards);
    }
    path
}

/// Whether a tool of radius `tool` on `path` stays within a free outline: it does not where the outline is narrower
/// than the tool or has a bend it does not get into.
fn stays_inside(corners: &[P], path: &[ContourMove], tool: f32) -> bool {
    let n = corners.len();
    let clear = |q: P| (0..n).all(|i| crate::geom::dist_to_segment(q, corners[i], corners[(i + 1) % n]) > tool - 0.01);
    hits(path, 0.5).into_iter().all(|q| clear(q) && crate::geom::inside_polygon(corners, q))
}

/// The path of a round tool of diameter `d` along the inside of an opening with corners, in the coordinates of its
/// sheet; none where the tool does not get along a free outline.
pub fn path(o: &Opening, d: f32) -> Option<Vec<ContourMove>> {
    let (hw, hh) = (f64::from(o.w) / 2.0, f64::from(o.h) / 2.0);
    let (s, c) = f64::from(o.angle).to_radians().sin_cos();
    // Turned counter-clockwise, then from y up to y down.
    let place = |[x, y]: Point| p((f64::from(o.center.x) + c * x - s * y) as f32, (f64::from(o.center.y) - s * x - c * y) as f32);
    let radius = f64::from(o.radius).clamp(0.0, hw.min(hh));
    let corners = o.corners();
    let path: Vec<ContourMove> = inside(&corners, radius, f64::from(d) / 2.0).into_iter().map(|(to, centre, clockwise)| ContourMove { to: place(to), centre: centre.map(place), clockwise }).collect();
    let free = o.shape == crate::production::CutoutShape::Free;
    let outline: Vec<P> = if free { corners.into_iter().map(place).collect() } else { Vec::new() };
    (!free || path.len() > 2 && stays_inside(&outline, &path, d / 2.0)).then_some(path)
}

/// The angle of the arc from `from` along `m`, counter-clockwise seen with y up (clockwise: negative).
fn sweep(from: P, m: &ContourMove, centre: P) -> f32 {
    let angle = |q: P| (centre.y - q.y).atan2(q.x - centre.x);
    let turn = angle(m.to) - angle(from);
    if m.clockwise { -(-turn).rem_euclid(std::f32::consts::TAU) } else { turn.rem_euclid(std::f32::consts::TAU) }
}

/// The length of a path, mm.
pub fn length(path: &[ContourMove]) -> f32 {
    path.windows(2)
        .map(|w| match w[1].centre {
            Some(c) => c.dist(w[1].to) * sweep(w[0].to, &w[1], c).abs(),
            None => w[0].to.dist(w[1].to),
        })
        .sum()
}

/// Hits of a punch along a path, at most `pitch` apart.
pub fn hits(path: &[ContourMove], pitch: f32) -> Vec<P> {
    let mut v = Vec::new();
    for w in path.windows(2) {
        let (from, to) = (w[0].to, w[1].to);
        let n = (length(w) / pitch).ceil().max(1.0) as usize;
        for k in 0..n {
            let f = k as f32 / n as f32;
            v.push(match w[1].centre {
                Some(c) => {
                    let (s, cos) = (sweep(from, &w[1], c) * f).sin_cos();
                    let d = from - c;
                    // Counter-clockwise with y down.
                    p(c.x + d.x * cos + d.y * s, c.y + d.y * cos - d.x * s)
                }
                None => p(from.x + (to.x - from.x) * f, from.y + (to.y - from.y) * f),
            });
        }
    }
    if v.is_empty() {
        v.extend(path.first().map(|m| m.to));
    }
    v
}

#[cfg(test)]
mod tests;
