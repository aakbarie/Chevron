//! The cloud in the middle of the ring: how an agent in the window is seen to think and to talk.

use eframe::egui::{Color32, ColorImage, Id, Pos2, Rect, Shape, Stroke, TextureHandle, TextureOptions, Ui, pos2, vec2};

use crate::theme::Look;

/// Points along each side of the picture. The screen smooths what is between them.
const SIDE: usize = 72;
/// The least time that a piece of an answer is seen to take, in seconds.
const BREATH: f32 = 0.18;
/// How many letters it says in a second. Some agents hand over their whole answer at once.
const PACE: f32 = 500.0;
/// It never goes on much longer than the words do.
const LONGEST: f32 = 1.0;
/// Agents pause between words. Only after this long they do something else.
const PAUSE: f32 = 1.2;

/// What there is to know about the agent at this moment.
#[derive(Clone, Copy, Default)]
pub struct Talk {
    pub task: Option<u64>,
    /// The length of everything it has said.
    pub letters: usize,
    pub works: bool,
    /// It waits for the user, so the mark on the ring lights up.
    pub waits: bool,
}

#[derive(Clone, Default)]
struct Cloud {
    talk: Talk,
    /// For how many seconds it still has something to say.
    unsaid: f32,
    /// How long ago the last words came.
    silent: f32,
    /// How much it flickers, how awake it is and how bright the mark is, each from 0 to 1.
    voice: f32,
    life: f32,
    mark: f32,
    /// Its own time, which stands still while it rests.
    clock: f32,
    picture: Option<TextureHandle>,
    drawn: Option<(f32, f32, f32, Color32)>,
}

/// Go from one value towards another, without a jump and without overshooting.
fn ease(value: &mut f32, target: f32, step: f32, seconds: f32) {
    *value += (target - *value) * (1.0 - (-step / seconds).exp());
    if (target - *value).abs() < 0.004 {
        *value = target;
    }
}

impl Cloud {
    /// Let some time pass. Returns whether there is more to come.
    fn pass(&mut self, talk: Talk, step: f32, moves: bool) -> bool {
        if self.talk.task == talk.task {
            let more = talk.letters.saturating_sub(self.talk.letters);
            self.silent += step;
            if more > 0 {
                self.unsaid = (self.unsaid + BREATH + more as f32 / PACE).min(LONGEST);
                self.silent = 0.0;
            }
        } else {
            // What another agent said earlier is no news.
            (self.unsaid, self.silent) = (0.0, PAUSE);
        }
        self.talk = talk;
        let speaks = self.unsaid > 0.0;
        self.unsaid = (self.unsaid - step).max(0.0);
        let on = |yes: bool| if yes { 1.0 } else { 0.0 };
        ease(&mut self.voice, on(speaks), step, if speaks { 0.08 } else { 0.3 });
        ease(&mut self.life, on(talk.works || speaks), step, 0.5);
        ease(&mut self.mark, on(talk.waits), step, 0.2);
        if moves {
            self.clock += step * (0.5 * self.life + 0.9 * self.voice);
        }
        speaks || self.voice > 0.0 || self.life > 0.0 && (moves || self.life < 1.0) || self.mark != on(talk.waits)
    }

    fn writes(&self) -> bool {
        self.talk.works && self.silent < PAUSE
    }
}

/// Draw the ring with the cloud in it. Returns whether the agent is writing at this moment.
pub fn show(ui: &Ui, centre: Pos2, radius: f32, look: &Look, ground: Color32, talk: Talk, moves: bool) -> bool {
    let id = Id::unique("cloud");
    // It begins at a moment when it is nice and round.
    let mut cloud = ui.data(|d| d.get_temp(id)).unwrap_or(Cloud { clock: 8.1, ..Cloud::default() });
    if cloud.pass(talk, ui.input(|i| i.stable_dt).min(0.1), moves) {
        ui.ctx().request_repaint();
    }
    // Without animations it shows that somebody talks, and nothing flickers.
    let voice = if moves { cloud.voice } else { 0.0 };
    let now = (cloud.clock, cloud.life, voice, ground);
    if cloud.drawn != Some(now) || cloud.picture.is_none() {
        let picture = picture(look, cloud.clock, cloud.life, voice);
        match &mut cloud.picture {
            Some(old) => old.set(picture, TextureOptions::LINEAR),
            None => cloud.picture = Some(ui.ctx().load_texture("cloud", picture, TextureOptions::LINEAR)),
        }
        cloud.drawn = Some(now);
    }
    let p = ui.painter();
    if let Some(picture) = &cloud.picture {
        let drift = vec2((cloud.clock * 0.9).sin(), (cloud.clock * 0.7).cos()) * radius * 0.04;
        let place = Rect::from_center_size(centre + drift, vec2(2.0, 2.0) * radius * (1.0 + 0.05 * voice));
        p.image(picture.id(), place, Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0)), Color32::WHITE);
    }
    // The ring of the icon, with its mark on top.
    p.circle_stroke(centre, radius, Stroke::new((radius * 0.05).max(1.2), look.faint));
    let at = |x: f32, y: f32| centre + vec2(x, y) * radius;
    let mark = vec![at(-0.27, -1.3), at(0.27, -1.3), at(0.0, -0.86)];
    let gap = Stroke::new((radius * 0.1).max(2.0), ground);
    p.add(Shape::convex_polygon(mark, look.faint.lerp_to_gamma(look.spark, cloud.mark), gap));
    let writes = cloud.writes();
    ui.data_mut(|d| d.insert_temp(id, cloud));
    writes
}

// ---- The picture

/// A number from 0 to 1 that belongs to a place, and is always the same there.
fn grain(x: i32, y: i32, z: i32) -> f32 {
    let mut n = (x as u32).wrapping_mul(0x9e37_79b1) ^ (y as u32).wrapping_mul(0x85eb_ca77) ^ (z as u32).wrapping_mul(0xc2b2_ae3d);
    n = (n ^ (n >> 15)).wrapping_mul(0x2c1b_3c6d);
    n = (n ^ (n >> 12)).wrapping_mul(0x297a_2d39);
    ((n ^ (n >> 15)) & 0xffff) as f32 / 65535.0
}

fn smooth(from: f32, to: f32, value: f32) -> f32 {
    let t = ((value - from) / (to - from)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mix(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

/// Soft hills between the grains.
fn noise(x: f32, y: f32, z: f32) -> f32 {
    let (i, j, k) = (x.floor(), y.floor(), z.floor());
    let (u, v, w) = (smooth(0.0, 1.0, x - i), smooth(0.0, 1.0, y - j), smooth(0.0, 1.0, z - k));
    let (i, j, k) = (i as i32, j as i32, k as i32);
    let row = |j: i32, k: i32| mix(grain(i, j, k), grain(i + 1, j, k), u);
    mix(mix(row(j, k), row(j + 1, k), v), mix(row(j, k + 1), row(j + 1, k + 1), v), w)
}

/// Large hills with smaller ones on them, as clouds have.
fn hills(x: f32, y: f32, z: f32) -> f32 {
    let mut sum = 0.0;
    for (size, height) in [(1.0, 0.53), (2.1, 0.27), (4.3, 0.13), (8.9, 0.07)] {
        sum += height * noise(x * size, y * size, z * (0.7 + 0.3 * size));
    }
    sum
}

/// Lights that come and go inside the cloud, here at a point of it. Each stays below the brightness of a flash:
/// quick bright flashes hurt some people.
fn lights(x: f32, y: f32, clock: f32) -> f32 {
    (0..3).map(|n| {
        let time = clock * 3.4 + n as f32 / 3.0;
        let turn = time.floor() as i32;
        let place = |z: i32| (grain(turn, n, z) - 0.5) * 1.1;
        let far = (x - place(1)).powi(2) + (y - place(2)).powi(2);
        let glow = (std::f32::consts::PI * time.fract()).sin().max(0.0);
        (0.35 + 0.65 * grain(turn, n, 3)) * glow * (-far / 0.09).exp()
    }).sum::<f32>().min(1.0)
}

fn picture(look: &Look, clock: f32, life: f32, voice: f32) -> ColorImage {
    let dark = look.page.r() < 128;
    // At rest it has little colour, as nothing about it matters then.
    let sky = look.accent.lerp_to_gamma(Color32::WHITE, if dark { 0.0 } else { 0.2 });
    let body = look.soft.lerp_to_gamma(sky, 0.45 + 0.55 * life);
    let bright = look.accent.lerp_to_gamma(Color32::WHITE, if dark { 0.78 } else { 0.9 });
    let (turn_x, turn_y) = ((clock * 0.35).cos(), (clock * 0.35).sin());
    let pixels = (0..SIDE * SIDE).map(|i| {
        let across = |n: usize| (n as f32 + 0.5) / SIDE as f32 * 2.0 - 1.0;
        let (x, y) = (across(i % SIDE), across(i / SIDE));
        let far = (x * x + y * y).sqrt();
        if far >= 1.0 {
            return Color32::TRANSPARENT;
        }
        // It turns slowly while its hills rise and sink.
        let (u, v) = (x * turn_x - y * turn_y, x * turn_y + y * turn_x);
        let bend = noise(u * 1.3 + 7.0, v * 1.3, clock * 0.5) - 0.5;
        let hill = hills(u * 1.9 + bend + 20.0, v * 1.9 - bend + 20.0, clock * 0.6);
        // The rim follows the hills, so that it is a cloud and not a disc.
        let rim = 1.0 - smooth(0.46, 0.92, far + (0.5 - hill) * 0.5);
        let rim = rim * (1.0 - smooth(0.78, 0.98, far));
        let thick = smooth(0.28, 0.72, hill + 0.12 * (1.0 - far));
        let light = lights(x, y, clock) * voice;
        let cover = rim * (0.4 + 0.45 * thick) * (0.6 + 0.4 * life) + rim * light * 0.3;
        // Its heights catch the light, and more of it while it talks.
        let shine = 1.0 - (-(light * 1.5 + (0.3 + 0.5 * thick) * smooth(0.48, 0.75, hill))).exp();
        body.lerp_to_gamma(bright, shine).gamma_multiply(cover.min(1.0))
    });
    ColorImage::new([SIDE, SIDE], pixels.collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::{DARK, LIGHT};

    /// Let time pass in small steps, as the screen does.
    fn wait(cloud: &mut Cloud, talk: Talk, seconds: f32) -> bool {
        (0..(seconds * 60.0).round() as usize).fold(true, |_, _| cloud.pass(talk, 1.0 / 60.0, true))
    }

    #[test]
    fn it_flickers_with_the_words_and_rests_without_them() {
        let mut cloud = Cloud::default();
        let mut talk = Talk { task: Some(1), letters: 900, works: true, waits: false };
        wait(&mut cloud, talk, 2.0);
        assert!(cloud.voice == 0.0 && cloud.life > 0.95 && !cloud.writes(), "what it said earlier is no news");
        talk.letters += 12;
        wait(&mut cloud, talk, 0.15);
        assert!(cloud.voice > 0.7 && cloud.writes());
        wait(&mut cloud, talk, 1.6);
        assert!(cloud.voice < 0.02 && !cloud.writes(), "it thinks, and says nothing");
        // A whole answer at once is said for a moment, and not for minutes.
        (talk.letters, talk.works) = (9_000, false);
        wait(&mut cloud, talk, 0.8);
        assert!(cloud.voice > 0.9 && !cloud.writes());
        assert!(!wait(&mut cloud, talk, 5.0) && cloud.life == 0.0, "at rest nothing has to be drawn again");
        let clock = cloud.clock;
        wait(&mut cloud, talk, 3.0);
        assert_eq!(cloud.clock, clock);
    }

    #[test]
    fn it_stands_still_without_animations() {
        let mut cloud = Cloud::default();
        let mut talk = Talk { task: Some(1), letters: 0, works: true, waits: true };
        cloud.pass(talk, 0.1, false);
        talk.letters = 50;
        let more = (0..200).fold(true, |_, _| cloud.pass(talk, 0.05, false));
        assert_eq!((cloud.clock, cloud.mark, cloud.life, more), (0.0, 1.0, 1.0, false));
    }

    #[test]
    fn no_light_is_a_flash() {
        // Between two pictures the brightness of the whole cloud changes little, however much it says.
        for look in [&LIGHT, &DARK] {
            let bright = |clock: f32| {
                let sum = |c: &Color32| (c.r() as f32 + c.g() as f32 + c.b() as f32) / 3.0 + look.page.r() as f32 * (1.0 - c.a() as f32 / 255.0);
                picture(look, clock, 1.0, 1.0).pixels().iter().map(sum).sum::<f32>() / (SIDE * SIDE) as f32 / 255.0
            };
            let all: Vec<f32> = (0..90).map(|n| bright(n as f32 * 1.4 / 30.0)).collect();
            let range = all.iter().fold((1.0_f32, 0.0_f32), |(low, high), b| (low.min(*b), high.max(*b)));
            assert!(range.1 - range.0 < 0.1, "{range:?}");
            assert!(all.windows(2).any(|w| (w[0] - w[1]).abs() > 0.0005), "it does flicker");
        }
    }

    #[test]
    fn it_stays_inside_its_ring() {
        let picture = picture(&LIGHT, 3.0, 1.0, 1.0);
        let corner = |x: usize, y: usize| picture.pixels()[y * SIDE + x];
        assert!([(0, 0), (SIDE - 1, 0), (SIDE / 2, 0), (0, SIDE / 2)].iter().all(|(x, y)| corner(*x, *y).a() == 0));
        assert!(picture.pixels().iter().any(|c| c.a() > 120));
    }
}
