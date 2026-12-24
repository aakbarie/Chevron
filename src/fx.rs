//! The two moving pieces: a ring that dials when a folder opens, and a light that sweeps during work.

use std::f32::consts::{FRAC_PI_2, TAU};

use eframe::egui::{Color32, Mesh, Painter, Pos2, Rect, Shape, Stroke, pos2, vec2};

use crate::theme::Look;

const TICKS: usize = 39;
/// An address has seven symbols. The two marks at the bottom stay quiet, the top one lights last.
pub const LOCKS: usize = 7;
const LOCK_ORDER: [usize; LOCKS] = [1, 2, 3, 6, 7, 8, 0];

const LOCK_TIME: f32 = 0.1;
const OPEN_TIME: f32 = 0.35;
const HOLD_TIME: f32 = 0.25;
const FADE_TIME: f32 = 0.25;

#[derive(Default)]
pub struct Ring {
    /// How many marks are lit. A fraction means the next one is lighting up.
    pub lit: f32,
    /// Rotation of the ticks, in radians.
    pub turn: f32,
    /// How far open it is, from 0 to 1.
    pub open: f32,
}

/// The sequence at a moment in time: the ring, and how visible the whole overlay is.
/// `None` once it is over.
pub fn dial(elapsed: f32) -> Option<(Ring, f32)> {
    let opening = LOCK_TIME * LOCKS as f32;
    let fading = opening + OPEN_TIME + HOLD_TIME;
    if elapsed >= fading + FADE_TIME {
        return None;
    }
    let lit = (elapsed / LOCK_TIME).clamp(0.0, LOCKS as f32);
    let ring = Ring { lit, turn: turn(lit), open: smooth(((elapsed - opening) / OPEN_TIME).clamp(0.0, 1.0)) };
    let opacity = 1.0 - smooth(((elapsed - fading) / FADE_TIME).clamp(0.0, 1.0));
    Some((ring, opacity))
}

/// One unhurried turn over the whole sequence.
pub fn turn(lit: f32) -> f32 {
    smooth(lit / LOCKS as f32) * TAU * 0.3
}

fn smooth(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

pub fn ring(p: &Painter, centre: Pos2, radius: f32, look: &Look, ring: &Ring) {
    let at = |angle: f32, distance: f32| centre + vec2(angle.cos(), angle.sin()) * distance * radius;

    if ring.open > 0.0 {
        // Light welling up inside: strongest at the middle, gone at the edge.
        const EDGES: u32 = 72;
        let mut disc = Mesh::default();
        disc.colored_vertex(centre, look.accent.gamma_multiply(0.42 * ring.open));
        for (step, strength) in [(0.55, 0.2), (0.86, 0.0)] {
            for i in 0..EDGES {
                let a = i as f32 / EDGES as f32 * TAU;
                disc.colored_vertex(at(a, step * (0.6 + 0.4 * ring.open)), look.accent.gamma_multiply(strength * ring.open));
            }
        }
        for i in 0..EDGES {
            let (a, b) = (i + 1, (i + 1) % EDGES + 1);
            disc.add_triangle(0, a, b);
            disc.add_triangle(a, a + EDGES, b);
            disc.add_triangle(b, a + EDGES, b + EDGES);
        }
        p.add(Shape::mesh(disc));
    }

    let fine = (radius * 0.007).clamp(1.0, 2.0);
    for i in 0..TICKS {
        let angle = i as f32 / TICKS as f32 * TAU + ring.turn - FRAC_PI_2;
        let long = i % 3 == 0;
        let colour = if long { look.soft } else { look.faint };
        p.line_segment([at(angle, if long { 0.86 } else { 0.895 }), at(angle, 0.94)], Stroke::new(fine, colour));
    }
    for i in 0..9 {
        let light = LOCK_ORDER.iter().position(|c| *c == i).map_or(0.0, |n| (ring.lit - n as f32).clamp(0.0, 1.0));
        let angle = i as f32 * TAU / 9.0 - FRAC_PI_2;
        let mark = [(1.075, -0.034), (1.075, 0.034), (1.0, 0.0)];
        let points = mark.iter().map(|(out, side)| at(angle + side, *out)).collect();
        p.add(Shape::convex_polygon(points, look.faint.lerp_to_gamma(look.spark, light), Stroke::NONE));
    }
}

/// A soft red light gliding from side to side along a thin strip.
/// `level` fades the whole thing. Without `time` it glows evenly instead of moving.
pub fn sweep(p: &Painter, strip: Rect, look: &Look, time: Option<f32>, level: f32) {
    const STEPS: u32 = 64;
    const WIDTH: f32 = 0.16;
    let head = time.map(|t| 0.5 - 0.5 * (t * 2.4).cos());
    let mut mesh = Mesh::default();
    for i in 0..=STEPS {
        let x = i as f32 / STEPS as f32;
        let glow = head.map_or(0.35, |h| (-((x - h) / WIDTH).powi(2)).exp());
        let colour: Color32 = look.working.gamma_multiply(glow * level);
        let x = strip.left() + x * strip.width();
        mesh.colored_vertex(pos2(x, strip.top()), colour);
        mesh.colored_vertex(pos2(x, strip.bottom()), colour);
        if i > 0 {
            let n = i * 2;
            mesh.add_triangle(n - 2, n - 1, n);
            mesh.add_triangle(n - 1, n + 1, n);
        }
    }
    p.add(Shape::mesh(mesh));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialling_lights_every_mark_opens_and_ends() {
        let (start, visible) = dial(0.0).unwrap();
        assert_eq!((start.lit, start.open, visible), (0.0, 0.0, 1.0));
        let (open, _) = dial(LOCK_TIME * LOCKS as f32 + OPEN_TIME).unwrap();
        assert!(open.lit == LOCKS as f32 && open.open > 0.99);
        assert!(dial(1.6).is_none(), "opening a folder should not keep anyone waiting");
    }

    #[test]
    fn the_ring_never_jumps() {
        let mut last = turn(0.0);
        for i in 1..=700 {
            let next = turn(i as f32 / 100.0);
            assert!((next - last).abs() < 0.05, "jump at {i}");
            last = next;
        }
    }
}
