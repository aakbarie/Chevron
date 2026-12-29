//! Draws maps, on a thread of its own, and finds out what layers have to do with each other.
//!
//! Longitude and latitude are put on a plane that touches the Earth in the middle of the first layer. Areas keep their
//! size there, and distances near the middle are right, which is not true of the maps that are common on the web.
//! Layers that reach around the Earth are shown on a map of the world (Equal Earth) instead.

use std::collections::HashMap;
use std::sync::Arc;
use std::sync::mpsc::{Sender, channel};
use std::thread;

use eframe::egui::{Color32, ColorImage};

use crate::maps::{Between, CLASSES, Kind, NONE, PartKind, Shapes, WORDS};

/// The radius of a globe with the same surface as the Earth, in metres.
const EARTH: f64 = 6_371_007.2;
/// Matching more points than this with areas would take too long.
const MOST_POINTS: usize = 20_000;

// ---- From the globe to a plane

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Projection {
    /// The numbers belong to some plane already.
    Plane,
    /// Equal areas around a point (Lambert).
    Around { lon: f64, lat: f64 },
    /// All of the Earth (Equal Earth), with this longitude in the middle.
    World { lon: f64 },
}

/// The numbers of the Equal Earth projection.
const A: [f64; 4] = [1.340264, -0.081106, 0.000893, 0.003796];

fn round(lon: f64) -> f64 {
    (lon + 180.0).rem_euclid(360.0) - 180.0
}

impl Projection {
    pub fn place(self, [lon, lat]: [f64; 2]) -> Option<[f64; 2]> {
        if self == Self::Plane {
            return Some([lon, lat]);
        }
        if !(-90.0..=90.0).contains(&lat) || lon.abs() > 540.0 {
            return None;
        }
        match self {
            Self::Plane => None,
            Self::Around { lon: middle, lat: height } => {
                let (turn, lat, height) = ((lon - middle).to_radians(), lat.to_radians(), height.to_radians());
                let near = 1.0 + height.sin() * lat.sin() + height.cos() * lat.cos() * turn.cos();
                // The other side of the Earth has no place on this map.
                if near < 0.06 {
                    return None;
                }
                let k = EARTH * (2.0 / near).sqrt();
                Some([k * lat.cos() * turn.sin(), k * (height.cos() * lat.sin() - height.sin() * lat.cos() * turn.cos())])
            }
            Self::World { lon: middle } => {
                let t = (3f64.sqrt() / 2.0 * lat.to_radians().sin()).asin();
                let (two, six) = (t * t, t.powi(6));
                let across = 2.0 * 3f64.sqrt() * round(lon - middle).to_radians() * t.cos() / (3.0 * (A[0] + 3.0 * A[1] * two + six * (7.0 * A[2] + 9.0 * A[3] * two)));
                Some([EARTH * across, EARTH * t * (A[0] + A[1] * two + six * (A[2] + A[3] * two))])
            }
        }
    }

    pub fn back(self, [x, y]: [f64; 2]) -> Option<[f64; 2]> {
        let (x, y) = (x / EARTH, y / EARTH);
        match self {
            Self::Plane => None,
            Self::Around { lon, lat } => {
                let far = x.hypot(y);
                if far > 1.95 {
                    return None;
                }
                if far < 1e-12 {
                    return Some([lon, lat]);
                }
                let (c, height) = (2.0 * (far / 2.0).asin(), lat.to_radians());
                let up = (c.cos() * height.sin() + y * c.sin() * height.cos() / far).clamp(-1.0, 1.0).asin();
                let turn = (x * c.sin()).atan2(far * height.cos() * c.cos() - y * height.sin() * c.sin());
                Some([round(lon + turn.to_degrees()), up.to_degrees()])
            }
            Self::World { lon } => {
                let mut t = y;
                for _ in 0..12 {
                    let (two, six) = (t * t, t.powi(6));
                    let off = t * (A[0] + A[1] * two + six * (A[2] + A[3] * two)) - y;
                    t -= off / (A[0] + 3.0 * A[1] * two + six * (7.0 * A[2] + 9.0 * A[3] * two));
                }
                let (two, six) = (t * t, t.powi(6));
                let across = 3.0 * x * (A[0] + 3.0 * A[1] * two + six * (7.0 * A[2] + 9.0 * A[3] * two)) / (2.0 * 3f64.sqrt() * t.cos());
                let up = 2.0 * t.sin() / 3f64.sqrt();
                (up.abs() <= 1.0 && across.abs() <= std::f64::consts::PI).then(|| [round(lon + across.to_degrees()), up.asin().to_degrees()])
            }
        }
    }

    /// The one that suits these places best.
    pub fn for_places(points: &[[f64; 2]]) -> Self {
        let Some(extent) = Extent::of(points) else { return Self::World { lon: 0.0 } };
        let lon = round(extent.west + extent.width / 2.0);
        if extent.width > 300.0 {
            Self::World { lon: 0.0 }
        } else if extent.width > 120.0 || extent.north - extent.south > 100.0 {
            Self::World { lon }
        } else {
            Self::Around { lon, lat: (extent.south + extent.north) / 2.0 }
        }
    }
}

/// The part of the Earth that some places are in. It can lie across the line where the longitude jumps.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Extent {
    pub west: f64,
    pub width: f64,
    pub south: f64,
    pub north: f64,
}

impl Extent {
    pub fn of(points: &[[f64; 2]]) -> Option<Self> {
        let good = || points.iter().filter(|p| p[1].abs() <= 90.0 && p[0].abs() <= 540.0);
        let mut there = [false; 360];
        let (mut south, mut north) = (f64::INFINITY, f64::NEG_INFINITY);
        for [lon, lat] in good() {
            there[(round(*lon) + 180.0).floor().clamp(0.0, 359.0) as usize] = true;
            (south, north) = (south.min(*lat), north.max(*lat));
        }
        let first = there.iter().position(|t| *t)?;
        // The widest gap is on the other side.
        let (mut gap, mut widest, mut start) = (0, 0, first);
        for i in first + 1..=first + 360 {
            if there[i % 360] {
                if gap > widest {
                    (widest, start) = (gap, i % 360);
                }
                gap = 0;
            } else {
                gap += 1;
            }
        }
        let from = start as f64 - 180.0;
        let (mut west, mut east) = (f64::INFINITY, f64::NEG_INFINITY);
        for [lon, _] in good() {
            let along = (lon - from).rem_euclid(360.0);
            (west, east) = (west.min(along), east.max(along));
        }
        Some(Self { west: round(from + west), width: east - west, south, north })
    }

    /// From one corner to the other, in kilometres.
    fn across(&self) -> f64 {
        kilometres([self.west, self.south], [self.west + self.width, self.north])
    }

    pub fn meets(&self, other: &Self) -> bool {
        let gap = (other.west - self.west).rem_euclid(360.0);
        (gap <= self.width || 360.0 - gap <= other.width) && self.south <= other.north && other.south <= self.north
    }

    fn middle(&self) -> [f64; 2] {
        [round(self.west + self.width / 2.0), (self.south + self.north) / 2.0]
    }

    /// The point of this one that is nearest to a place.
    fn nearest(&self, [lon, lat]: [f64; 2]) -> [f64; 2] {
        let along = (lon - self.west).rem_euclid(360.0);
        let lon = if along <= self.width { lon } else if along - self.width < 360.0 - along { self.west + self.width } else { self.west };
        [lon, lat.clamp(self.south, self.north)]
    }
}

fn kilometres([lon, lat]: [f64; 2], [lon2, lat2]: [f64; 2]) -> f64 {
    let (a, b, turn) = (lat.to_radians(), lat2.to_radians(), (lon2 - lon).to_radians());
    let h = ((b - a) / 2.0).sin().powi(2) + a.cos() * b.cos() * (turn / 2.0).sin().powi(2);
    2.0 * EARTH * h.sqrt().min(1.0).asin() / 1000.0
}

// ---- What to draw

/// The middle of the picture on the plane, and how much of the plane one point on the screen shows.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct View {
    pub middle: [f64; 2],
    pub scale: f64,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Aim {
    At(View),
    /// Everything that belongs together.
    All,
    /// One of the layers.
    Layer(u64),
}

/// The colours of one layer.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Colours {
    /// Without values to show. Areas that lie on others only have a border.
    pub plain: Color32,
    /// For lines and points without values. Those of a layer that has areas too lie on these.
    pub marks: Color32,
    pub filled: bool,
    pub border: Color32,
    pub classes: [Color32; CLASSES],
    pub words: [Color32; WORDS + 1],
    pub none: Color32,
    pub by_size: bool,
}

impl Colours {
    pub fn of(&self, class: u8) -> Color32 {
        match class {
            NONE => self.none,
            class if self.by_size => self.classes[usize::from(class).min(CLASSES - 1)],
            class => self.words[usize::from(class).min(WORDS)],
        }
    }
}

#[derive(Clone)]
pub struct Drawn {
    pub id: u64,
    pub edition: u64,
    /// Its numbers belong to a plane that nobody knows.
    pub plane: bool,
    pub kind: Kind,
    pub shapes: Arc<Shapes>,
    /// The class of each shape.
    pub shade: Option<Arc<Vec<u8>>>,
    pub colours: Colours,
}

impl PartialEq for Drawn {
    fn eq(&self, other: &Self) -> bool {
        let shade = |s: &Self| s.shade.as_ref().map(Arc::as_ptr);
        (self.id, self.edition, self.colours) == (other.id, other.edition, other.colours) && shade(self) == shade(other)
    }
}

#[derive(Clone, PartialEq)]
pub struct Order {
    /// The layers that are switched on.
    pub layers: Vec<Drawn>,
    /// All of them, for comparing them with each other. The first one decides where the map is.
    pub all: Vec<Drawn>,
    pub aim: Aim,
    pub aimed: u64,
    /// In points on the screen.
    pub size: [f32; 2],
    pub density: f32,
    pub page: Color32,
}

/// A layer on the plane of the picture.
#[derive(Clone)]
pub struct Placed {
    pub id: u64,
    pub edition: u64,
    pub shapes: Arc<Shapes>,
    pub points: Arc<Vec<[f64; 2]>>,
    /// Left, bottom, right and top of each shape. Those without a place on the map have nothing in between.
    pub boxes: Arc<Vec<[f64; 4]>>,
}

pub struct Done {
    pub image: ColorImage,
    pub aim: Aim,
    pub aimed: u64,
    pub view: View,
    pub size: [f32; 2],
    pub projection: Projection,
    /// Where the layers are and what they have to do with each other, if that is new.
    pub facts: Option<(Vec<Placed>, Vec<Between>)>,
}

const NOWHERE: [f64; 4] = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];

fn join(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])]
}

impl Placed {
    pub fn new(layer: &Drawn, projection: Projection) -> Self {
        let mut points: Vec<[f64; 2]> = layer.shapes.points.iter().map(|p| projection.place(*p).unwrap_or([f64::NAN; 2])).collect();
        let boxes = layer.shapes.shapes.iter().map(|shape| {
            let mut all = NOWHERE;
            for part in &layer.shapes.parts[shape.start as usize..shape.end as usize] {
                let points = &mut points[part.points.start as usize..part.points.end as usize];
                if points.iter().any(|p| p[0].is_nan()) {
                    return NOWHERE;
                }
                // The direction of a border says whether it is around an area or around a hole in it.
                let turns: f64 = points.iter().zip(points.iter().cycle().skip(1)).map(|(a, b)| a[0] * b[1] - b[0] * a[1]).sum();
                if part.kind == PartKind::Ring && turns < 0.0 || part.kind == PartKind::Hole && turns > 0.0 {
                    points.reverse();
                }
                all = points.iter().fold(all, |b, p| join(b, [p[0], p[1], p[0], p[1]]));
            }
            all
        }).collect();
        Self { id: layer.id, edition: layer.edition, shapes: layer.shapes.clone(), points: Arc::new(points), boxes: Arc::new(boxes) }
    }

    fn extent(&self) -> Option<[f64; 4]> {
        Some(self.boxes.iter().fold(NOWHERE, |a, b| join(a, *b))).filter(|b| b[0] <= b[2])
    }

    /// The parts of a shape with their points.
    pub fn parts(&self, shape: usize) -> impl Iterator<Item = (PartKind, &[[f64; 2]])> {
        let parts = self.shapes.shapes.get(shape).map_or(0..0, |s| s.start as usize..s.end as usize);
        self.shapes.parts[parts].iter().map(|p| (p.kind, &self.points[p.points.start as usize..p.points.end as usize]))
    }

    /// The shape at a point of the plane, or the nearest one that is no further away than `reach`. Only parts of this
    /// kind count.
    pub fn at(&self, [x, y]: [f64; 2], reach: f64, of: Kind) -> Option<usize> {
        let mut nearest = None;
        let mut least = reach;
        for (i, b) in self.boxes.iter().enumerate().rev() {
            if x < b[0] - reach || x > b[2] + reach || y < b[1] - reach || y > b[3] + reach {
                continue;
            }
            let mut inside = false;
            for (kind, points) in self.parts(i).filter(|(k, _)| k.kind() == of) {
                match kind {
                    PartKind::Dot => {
                        let far = (points[0][0] - x).hypot(points[0][1] - y);
                        if far <= least {
                            (nearest, least) = (Some(i), far);
                        }
                    }
                    PartKind::Line => {
                        for pair in points.windows(2) {
                            let far = to_line([x, y], pair[0], pair[1]);
                            if far <= least {
                                (nearest, least) = (Some(i), far);
                            }
                        }
                    }
                    PartKind::Ring | PartKind::Hole => inside ^= holds(points, [x, y]),
                }
            }
            if inside {
                return Some(i);
            }
        }
        nearest
    }
}

fn to_line([x, y]: [f64; 2], a: [f64; 2], b: [f64; 2]) -> f64 {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let along = (((x - a[0]) * dx + (y - a[1]) * dy) / (dx * dx + dy * dy).max(f64::MIN_POSITIVE)).clamp(0.0, 1.0);
    (a[0] + along * dx - x).hypot(a[1] + along * dy - y)
}

fn holds(ring: &[[f64; 2]], [x, y]: [f64; 2]) -> bool {
    let mut inside = false;
    for (a, b) in ring.iter().zip(ring.iter().cycle().skip(1)) {
        if (a[1] > y) != (b[1] > y) && x < (b[0] - a[0]) * (y - a[1]) / (b[1] - a[1]) + a[0] {
            inside = !inside;
        }
    }
    inside
}

// ---- What the layers have to do with each other

/// Compare each layer with those before it. Only those that are somewhere on Earth can be compared.
fn compare(all: &[Drawn]) -> Vec<Between> {
    let known: Vec<(&Drawn, Extent)> = all.iter().filter(|l| !l.plane).filter_map(|l| Some((l, Extent::of(&l.shapes.points)?))).collect();
    let mut out = Vec::new();
    for (i, (layer, extent)) in known.iter().enumerate() {
        let Some((other, around)) = known[..i].iter().find(|(_, e)| !e.meets(extent)) else { continue };
        let turned: Vec<[f64; 2]> = layer.shapes.points.iter().map(|p| [p[1], p[0]]).collect();
        let turned = turned.iter().all(|p| p[1].abs() <= 90.0) && Extent::of(&turned).is_some_and(|t| t.meets(around));
        let there = around.nearest(extent.middle());
        let gap = kilometres(extent.nearest(there), there);
        // Two neighbours lie side by side, and that is fine. Something is wrong if there is much more between them than their own size.
        let far = turned || gap > 3.0 * extent.across().max(around.across()).max(100.0);
        if far || layer.kind == Kind::Areas || other.kind == Kind::Areas {
            out.push(Between::Apart { one: layer.id, other: other.id, kilometres: gap, turned, far });
        }
    }
    let areas = known.iter().find(|(l, _)| l.kind == Kind::Areas);
    for (points, extent) in known.iter().filter(|(l, _)| l.kind == Kind::Points) {
        let Some((areas, around)) = areas.filter(|(_, around)| around.meets(extent)) else { continue };
        let on_earth = Placed { points: Arc::new(areas.shapes.points.clone()), ..Placed::new(areas, Projection::Plane) };
        let dots: Vec<[f64; 2]> = points.shapes.shapes.iter().filter(|s| !s.is_empty()).map(|s| points.shapes.points[points.shapes.parts[s.start as usize].points.start as usize]).collect();
        if dots.is_empty() || dots.len() > MOST_POINTS || around.width > 180.0 {
            continue;
        }
        let count = dots.iter().filter(|dot| on_earth.at(**dot, 0.0, Kind::Areas).is_none()).count();
        if count > 0 {
            out.push(Between::Outside { points: points.id, areas: areas.id, count, of: dots.len() });
        }
    }
    out
}

// ---- The picture

/// Start the thread that draws one map. It ends together with the map. Only the latest order counts.
pub fn painter(post: impl Fn(Done) -> bool + Send + 'static) -> Sender<Order> {
    let (sender, orders) = channel::<Order>();
    thread::spawn(move || {
        let mut painter = Painter::default();
        while let Ok(mut order) = orders.recv() {
            while let Ok(newer) = orders.try_recv() {
                order = newer;
            }
            if !post(painter.draw(&order)) {
                return;
            }
        }
    });
    sender
}

#[derive(Default)]
pub struct Painter {
    known: HashMap<u64, Placed>,
    projection: Option<Projection>,
    compared: Vec<(u64, u64)>,
}

impl Painter {
    pub fn draw(&mut self, order: &Order) -> Done {
        let editions: Vec<(u64, u64)> = order.all.iter().map(|l| (l.id, l.edition)).collect();
        let fresh = self.projection.is_none() || self.compared != editions;
        // Places on another plane mean nothing here.
        let mut turned = false;
        if fresh {
            self.compared = editions;
            let first = order.all.iter().find(|l| !l.plane && !l.shapes.points.is_empty());
            let projection = first.map_or(Projection::Plane, |l| Projection::for_places(&l.shapes.points));
            if self.projection.replace(projection) != Some(projection) {
                turned = !self.known.is_empty();
                self.known.clear();
            }
            // A layer can be gone, or nobody knows any more where on Earth it is.
            let fits = |l: &Drawn| l.plane == (projection == Projection::Plane);
            self.known.retain(|id, _| order.all.iter().any(|l| l.id == *id && fits(l)));
            for layer in order.all.iter().filter(|l| fits(l)) {
                if self.known.get(&layer.id).is_none_or(|k| k.edition != layer.edition) {
                    self.known.insert(layer.id, Placed::new(layer, projection));
                }
            }
        }
        let projection = self.projection.unwrap_or(Projection::Plane);
        let view = match order.aim {
            Aim::At(view) if !turned => view,
            Aim::Layer(id) => fit(self.known.get(&id).and_then(Placed::extent), order.size),
            _ => fit(self.together(order), order.size),
        };
        let mut canvas = Canvas::new(order, view);
        for kind in [Kind::Areas, Kind::Lines, Kind::Points] {
            for layer in order.layers.iter().filter(|l| l.shapes.has(kind)) {
                if let Some(placed) = self.known.get(&layer.id) {
                    canvas.layer(layer, placed, kind);
                }
            }
        }
        let facts = fresh.then(|| (order.all.iter().filter_map(|l| self.known.get(&l.id).cloned()).collect(), compare(&order.all)));
        Done { image: canvas.image(), aim: order.aim, aimed: order.aimed, view, size: order.size, projection, facts }
    }

    /// Around the first layer and all that touch it. One that is far away would make everything else tiny.
    fn together(&self, order: &Order) -> Option<[f64; 4]> {
        let shown: Vec<&Drawn> = if order.layers.is_empty() { order.all.iter().collect() } else { order.layers.iter().collect() };
        let mut boxes = shown.iter().filter_map(|l| self.known.get(&l.id)?.extent());
        let first = boxes.next()?;
        Some(boxes.fold(first, |all, b| if b[0] <= all[2] && all[0] <= b[2] && b[1] <= all[3] && all[1] <= b[3] { join(all, b) } else { all }))
    }
}

/// The view that shows all of this, with some room around it.
fn fit(extent: Option<[f64; 4]>, [width, height]: [f32; 2]) -> View {
    let Some([left, bottom, right, top]) = extent else { return View { middle: [0.0, 0.0], scale: 50_000.0 } };
    let room = |all: f32| f64::from((all - 56.0).max(all * 0.5).max(1.0));
    let scale = ((right - left) / room(width)).max((top - bottom) / room(height));
    // A single place needs some surroundings, too.
    View { middle: [(left + right) / 2.0, (bottom + top) / 2.0], scale: if scale > 0.0 { scale } else { 20.0 } }
}

struct Canvas {
    size: [usize; 2],
    density: f32,
    page: Color32,
    pixels: Vec<Color32>,
    view: View,
    /// Room for one shape, which is used again and again.
    cover: Vec<f32>,
}

impl Canvas {
    fn new(order: &Order, view: View) -> Self {
        let size = order.size.map(|s| ((s * order.density).floor() as usize).clamp(1, 16_384));
        Self { size, density: order.density, page: order.page, pixels: vec![order.page; size[0] * size[1]], view, cover: Vec::new() }
    }

    fn image(self) -> ColorImage {
        ColorImage::new(self.size, self.pixels)
    }

    /// From the plane to a pixel.
    fn at(&self, p: [f64; 2]) -> [f32; 2] {
        let k = f64::from(self.density) / self.view.scale;
        [((p[0] - self.view.middle[0]) * k) as f32 + self.size[0] as f32 / 2.0, ((self.view.middle[1] - p[1]) * k) as f32 + self.size[1] as f32 / 2.0]
    }

    fn mix(&mut self, x: usize, y: usize, colour: Color32, cover: f32) {
        let pixel = &mut self.pixels[y * self.size[0] + x];
        *pixel = if cover >= 0.996 { colour } else { pixel.lerp_to_gamma(colour, cover) };
    }

    /// Draw everything in a layer that is of one kind.
    fn layer(&mut self, layer: &Drawn, placed: &Placed, kind: Kind) {
        let reach = 8.0 * self.density;
        let (width, height) = (self.size[0] as f32, self.size[1] as f32);
        let visible: Vec<(usize, [f32; 4])> = (0..placed.boxes.len())
            .filter_map(|i| {
                let b = placed.boxes[i];
                if b[0] > b[2] {
                    return None;
                }
                let ([left, bottom], [right, top]) = (self.at([b[0], b[1]]), self.at([b[2], b[3]]));
                (right > -reach && left < width + reach && bottom > -reach && top < height + reach).then_some((i, [left, top, right, bottom]))
            })
            .collect();
        let plain = if kind == Kind::Areas { layer.colours.plain } else { layer.colours.marks };
        let parts = |i: usize| placed.parts(i).filter(|(k, _)| k.kind() == kind).map(|(_, points)| points);
        let colour = |i: usize| layer.shade.as_ref().map_or(plain, |s| layer.colours.of(s.get(i).copied().unwrap_or(NONE)));
        match kind {
            Kind::Areas => {
                if layer.shade.is_some() || layer.colours.filled {
                    for (i, around) in &visible {
                        self.fill(placed, *i, *around, colour(*i));
                    }
                }
                // Where the areas are tiny, borders would hide them.
                let typical = visible.iter().map(|(_, b)| (b[2] - b[0]).max(b[3] - b[1])).sum::<f32>() / visible.len().max(1) as f32 / self.density;
                let outline = layer.shade.is_none() && !layer.colours.filled;
                let strength = if outline { 1.0 } else { ((typical - 4.0) / 14.0).clamp(0.0, 1.0) };
                if strength > 0.0 {
                    let (colour, wide) = if outline { (layer.colours.plain, 1.6) } else { (layer.colours.border, 1.0) };
                    let mut mask = vec![0.0; self.size[0] * self.size[1]];
                    for (i, _) in &visible {
                        parts(*i).for_each(|points| self.line(points, wide, &mut mask));
                    }
                    self.stamp(&mask, colour, strength);
                }
            }
            Kind::Lines => {
                if layer.shapes.has(Kind::Areas) {
                    // They can lie on an area of the same colour, so they get an edge like that of the points.
                    let mut mask = vec![0.0; self.size[0] * self.size[1]];
                    for (i, _) in &visible {
                        parts(*i).for_each(|points| self.line(points, 5.0, &mut mask));
                    }
                    self.stamp(&mask, self.page, 1.0);
                }
                let mut colours: Vec<Color32> = visible.iter().map(|(i, _)| colour(*i)).collect();
                colours.sort_by_key(|c| c.to_array());
                colours.dedup();
                for each in colours {
                    let mut mask = vec![0.0; self.size[0] * self.size[1]];
                    for (i, _) in visible.iter().filter(|(i, _)| colour(*i) == each) {
                        parts(*i).for_each(|points| self.line(points, 2.0, &mut mask));
                    }
                    self.stamp(&mask, each, 1.0);
                }
            }
            Kind::Points => {
                let radius = radius(visible.len()) * self.density;
                for (i, _) in visible {
                    for points in parts(i) {
                        for point in points {
                            let at = self.at(*point);
                            self.dot(at, radius + 1.5 * self.density, self.page);
                            self.dot(at, radius, colour(i));
                        }
                    }
                }
            }
            Kind::Nothing => {}
        }
    }

    fn stamp(&mut self, mask: &[f32], colour: Color32, strength: f32) {
        for (pixel, cover) in self.pixels.iter_mut().zip(mask) {
            if *cover > 0.0 {
                *pixel = pixel.lerp_to_gamma(colour, (cover * strength).min(1.0));
            }
        }
    }

    fn dot(&mut self, [x, y]: [f32; 2], radius: f32, colour: Color32) {
        let range = |at: f32, end: usize| (at - radius - 1.0).floor().clamp(0.0, end as f32) as usize..(at + radius + 2.0).ceil().clamp(0.0, end as f32) as usize;
        for py in range(y, self.size[1]) {
            for px in range(x, self.size[0]) {
                let far = (px as f32 + 0.5 - x).hypot(py as f32 + 0.5 - y);
                let cover = (radius + 0.5 - far).clamp(0.0, 1.0);
                if cover > 0.0 {
                    self.mix(px, py, colour, cover);
                }
            }
        }
    }

    /// The points that make a difference at this size.
    fn thin(&self, points: &[[f64; 2]]) -> Vec<[f32; 2]> {
        let mut out: Vec<[f32; 2]> = Vec::with_capacity(points.len().min(512));
        for (i, point) in points.iter().enumerate() {
            let at = self.at(*point);
            if out.last().is_none_or(|last| (last[0] - at[0]).abs().max((last[1] - at[1]).abs()) >= 0.4) || i + 1 == points.len() {
                out.push(at);
            }
        }
        out
    }

    /// Mark how much of each pixel a line covers.
    fn line(&self, points: &[[f64; 2]], wide: f32, mask: &mut [f32]) {
        let half = wide * self.density / 2.0;
        let (width, height) = (self.size[0] as f32, self.size[1] as f32);
        for pair in self.thin(points).windows(2) {
            let Some((a, b)) = clip(pair[0], pair[1], [-half - 1.0, -half - 1.0, width + half + 1.0, height + half + 1.0]) else { continue };
            let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
            let long = dx.hypot(dy).max(1e-6);
            // Walk along the longer side, and look across it.
            let steep = dy.abs() > dx.abs();
            let flat = |p: [f32; 2]| if steep { [p[1], p[0]] } else { p };
            let (a, b) = if flat(a)[0] <= flat(b)[0] { (flat(a), flat(b)) } else { (flat(b), flat(a)) };
            let (ends, sides) = if steep { (self.size[1], self.size[0]) } else { (self.size[0], self.size[1]) };
            let slope = (b[1] - a[1]) / (b[0] - a[0]).max(1e-6);
            let across = (half + 1.0) * long / (b[0] - a[0]).max(long * 0.5);
            for i in (a[0] - half).floor().max(0.0) as usize..((b[0] + half).ceil().max(0.0) as usize).min(ends) {
                let along = i as f32 + 0.5;
                let middle = a[1] + (along.clamp(a[0], b[0]) - a[0]) * slope;
                for j in (middle - across).floor().max(0.0) as usize..((middle + across).ceil().max(0.0) as usize).min(sides) {
                    let far = to_line([f64::from(along), f64::from(j as f32 + 0.5)], a.map(f64::from), b.map(f64::from)) as f32;
                    let cover = (half + 0.5 - far).clamp(0.0, 1.0);
                    let at = if steep { i * self.size[0] + j } else { j * self.size[0] + i };
                    mask[at] = mask[at].max(cover);
                }
            }
        }
    }

    /// Fill a shape. Each border adds what lies to its right, and what is counted once in the end is inside.
    fn fill(&mut self, placed: &Placed, shape: usize, [left, top, right, bottom]: [f32; 4], colour: Color32) {
        let (x0, x1) = (left.floor().clamp(0.0, self.size[0] as f32) as usize, (right.ceil() + 1.0).clamp(0.0, self.size[0] as f32) as usize);
        let (y0, y1) = (top.floor().clamp(0.0, self.size[1] as f32) as usize, (bottom.ceil() + 1.0).clamp(0.0, self.size[1] as f32) as usize);
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        let (width, height) = (x1 - x0, y1 - y0);
        let mut cover = std::mem::take(&mut self.cover);
        cover.clear();
        cover.resize((width + 2) * height, 0.0);
        for (kind, points) in placed.parts(shape) {
            if matches!(kind, PartKind::Ring | PartKind::Hole) {
                let points: Vec<[f32; 2]> = self.thin(points).into_iter().map(|p| [p[0] - x0 as f32, p[1] - y0 as f32]).collect();
                for (a, b) in points.iter().zip(points.iter().cycle().skip(1)) {
                    edge(&mut cover, width, height, *a, *b);
                }
            }
        }
        for y in 0..height {
            let mut sum = 0.0;
            for x in 0..width {
                sum += cover[y * (width + 2) + x];
                let part = f32::abs(sum).min(1.0);
                if part > 0.004 {
                    self.mix(x0 + x, y0 + y, colour, part);
                }
            }
        }
        self.cover = cover;
    }
}

/// The size of a dot, which is smaller where there are many.
pub fn radius(count: usize) -> f32 {
    (6.0 - (count.max(1) as f32).log10() * 0.95).clamp(1.6, 5.0)
}

/// Add one border to the sums of its rows (after the rasterizer of font-rs).
fn edge(cover: &mut [f32], width: usize, height: usize, a: [f32; 2], b: [f32; 2]) {
    if a[1] == b[1] {
        return;
    }
    let (sign, a, b) = if a[1] < b[1] { (1.0, a, b) } else { (-1.0, b, a) };
    let slope = (b[0] - a[0]) / (b[1] - a[1]);
    let mut x = a[0] + (a[1].max(0.0) - a[1]) * slope;
    for y in a[1].max(0.0) as usize..(b[1].ceil().max(0.0) as usize).min(height) {
        let row = y * (width + 2);
        let part = (y as f32 + 1.0).min(b[1]) - (y as f32).max(a[1]);
        if part <= 0.0 {
            continue;
        }
        let next = x + slope * part;
        let amount = part * sign;
        // What lies outside of the picture counts at its edge.
        let most = width as f32;
        let (from, to) = (x.min(next).clamp(0.0, most), x.max(next).clamp(0.0, most));
        let (first, last) = (from.floor(), to.ceil());
        let i = first as usize;
        if last <= first + 1.0 {
            let middle = (from + to) * 0.5 - first;
            cover[row + i] += amount * (1.0 - middle);
            cover[row + i + 1] += amount * middle;
        } else {
            let share = 1.0 / (to - from);
            let start = from - first;
            let begin = 0.5 * share * (1.0 - start) * (1.0 - start);
            let rest = to - last + 1.0;
            let end = 0.5 * share * rest * rest;
            cover[row + i] += amount * begin;
            if last == first + 2.0 {
                cover[row + i + 1] += amount * (1.0 - begin - end);
            } else {
                let second = share * (1.5 - start);
                cover[row + i + 1] += amount * (second - begin);
                for middle in i + 2..last as usize - 1 {
                    cover[row + middle] += amount * share;
                }
                let before = second + (last - first - 3.0) * share;
                cover[row + last as usize - 1] += amount * (1.0 - before - end);
            }
            cover[row + last as usize] += amount * end;
        }
        x = next;
    }
}

/// The part of a line that is inside a box (Liang and Barsky).
fn clip(a: [f32; 2], b: [f32; 2], [left, top, right, bottom]: [f32; 4]) -> Option<([f32; 2], [f32; 2])> {
    let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
    let (mut from, mut to) = (0.0f32, 1.0f32);
    for (p, q) in [(-dx, a[0] - left), (dx, right - a[0]), (-dy, a[1] - top), (dy, bottom - a[1])] {
        if p == 0.0 {
            if q < 0.0 {
                return None;
            }
        } else if p < 0.0 {
            from = from.max(q / p);
        } else {
            to = to.min(q / p);
        }
    }
    (from <= to).then(|| ([a[0] + from * dx, a[1] + from * dy], [a[0] + to * dx, a[1] + to * dy]))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::maps::tests::{area, point, square};

    const PAGE: Color32 = Color32::WHITE;
    const RED: Color32 = Color32::RED;
    const BLUE: Color32 = Color32::BLUE;

    fn colours(plain: Color32) -> Colours {
        Colours { plain, marks: plain, filled: true, border: plain, classes: [RED, RED, RED, RED, BLUE], words: [RED; 4], none: Color32::GRAY, by_size: true }
    }

    fn layer(id: u64, kind: Kind, plane: bool, shapes: &[Vec<u8>]) -> Drawn {
        Drawn { id, edition: 1, plane, kind, shapes: Arc::new(Shapes::read(&shapes.concat()).unwrap()), shade: None, colours: colours(RED) }
    }

    fn order(layers: &[Drawn], aim: Aim) -> Order {
        Order { layers: layers.to_vec(), all: layers.to_vec(), aim, aimed: 0, size: [100.0, 100.0], density: 1.0, page: PAGE }
    }

    /// One unit of the plane is one pixel, and 0, 0 is at the bottom left.
    fn exact() -> Aim {
        Aim::At(View { middle: [50.0, 50.0], scale: 1.0 })
    }

    fn pixel(done: &Done, x: usize, y: usize) -> Color32 {
        done.image[(x, 99 - y)]
    }

    #[test]
    fn places_keep_their_size_and_come_back() {
        for projection in [Projection::Around { lon: -120.0, lat: 38.0 }, Projection::Around { lon: 179.0, lat: -17.0 }, Projection::World { lon: 0.0 }] {
            for place in [[-121.5, 38.5], [178.0, -18.0], [-179.5, -16.0], [10.0, 51.0]] {
                let Some(at) = projection.place(place) else { continue };
                let back = projection.back(at).unwrap();
                assert!((back[0] - place[0]).abs() < 1e-6 && (back[1] - place[1]).abs() < 1e-6, "{projection:?} {place:?} {back:?}");
            }
        }
        // One degree is about 111 km from south to north, and the plane says the same near its middle.
        let around = Projection::Around { lon: -120.0, lat: 38.0 };
        let [x, y] = around.place([-120.0, 39.0]).unwrap();
        assert!(x.abs() < 1e-6 && (y - 111_194.0).abs() < 20.0, "{y}");
        assert_eq!(around.place([60.0, -38.0]), None, "the other side of the Earth");
        assert_eq!(around.place([38.0, -121.0]), None, "there is no such latitude");
    }

    #[test]
    fn the_first_layer_decides_which_part_of_the_earth_is_on_show() {
        assert_eq!(Projection::for_places(&[[-122.0, 37.0], [-120.0, 39.0]]), Projection::Around { lon: -121.0, lat: 38.0 });
        // Fiji lies on both sides of the line where the longitude jumps.
        assert_eq!(Projection::for_places(&[[177.0, -18.0], [-179.0, -16.0]]), Projection::Around { lon: 179.0, lat: -17.0 });
        assert_eq!(Projection::for_places(&[[-179.0, -60.0], [-150.0, 0.0], [-100.0, 0.0], [-50.0, 0.0], [0.0, 10.0], [50.0, 0.0], [100.0, 0.0], [150.0, 70.0]]), Projection::World { lon: 0.0 });
    }

    #[test]
    fn a_map_that_moves_to_another_part_of_the_earth_shows_everything_there() {
        let place = |id, lon: f64, side| layer(id, Kind::Areas, false, &[square(lon, 38.0, side)]);
        let mut painter = Painter::default();
        let (one, other) = (place(1, -121.0, 1.0), place(2, 8.0, 3.0));
        let before = painter.draw(&order(&[one, other.clone()], Aim::All));
        // Without the first layer, the second one decides. The old view means nothing there.
        let after = painter.draw(&order(&[other], Aim::At(before.view)));
        assert!(before.projection != after.projection && after.view != before.view);
        assert!(after.view.middle[0].abs() < 1000.0, "{:?}", after.view);
    }

    #[test]
    fn areas_are_filled_and_holes_are_not() {
        // Files do not agree on the direction of borders, so both are tried.
        let outer = [[10.0, 10.0], [90.0, 10.0], [90.0, 90.0], [10.0, 90.0], [10.0, 10.0]];
        let mut hole = [[40.0, 40.0], [60.0, 40.0], [60.0, 60.0], [40.0, 60.0], [40.0, 40.0]];
        for _ in 0..2 {
            let done = Painter::default().draw(&order(&[layer(1, Kind::Areas, true, &[area(&[&outer, &hole])])], exact()));
            assert_eq!([(20, 20), (50, 80), (89, 50)].map(|(x, y)| pixel(&done, x, y)), [RED; 3]);
            assert_eq!([(50, 50), (5, 50), (95, 95)].map(|(x, y)| pixel(&done, x, y)), [PAGE; 3]);
            hole.reverse();
        }
    }

    #[test]
    fn an_area_that_reaches_beyond_the_picture_fills_it() {
        let done = Painter::default().draw(&order(&[layer(1, Kind::Areas, true, &[square(-5000.0, -5000.0, 10_000.0)])], exact()));
        assert!(done.image.pixels().iter().all(|p| *p == RED));
        // Its right border crosses the picture.
        let done = Painter::default().draw(&order(&[layer(1, Kind::Areas, true, &[square(-9950.0, -5000.0, 10_000.0)])], exact()));
        assert_eq!([0, 25, 48].map(|x| pixel(&done, x, 50)), [RED; 3]);
        assert_eq!([52, 75, 99].map(|x| pixel(&done, x, 50)), [PAGE; 3]);
    }

    #[test]
    fn half_of_a_pixel_gets_half_of_the_colour() {
        let mut one = layer(1, Kind::Areas, true, &[square(10.0, 10.5, 40.0)]);
        one.colours = Colours { plain: Color32::BLACK, border: Color32::BLACK, ..colours(RED) };
        let mut canvas = Canvas::new(&order(&[], exact()), View { middle: [50.0, 50.0], scale: 1.0 });
        let placed = Placed::new(&one, Projection::Plane);
        canvas.fill(&placed, 0, [10.0, 49.5, 50.0, 89.5], Color32::BLACK);
        let image = canvas.image();
        let grey = image[(30, 89)].r();
        assert!((100..156).contains(&grey), "{grey}");
        assert_eq!((image[(30, 88)], image[(30, 90)]), (Color32::BLACK, PAGE));
    }

    #[test]
    fn values_give_the_colours() {
        let mut one = layer(1, Kind::Areas, true, &[square(0.0, 0.0, 30.0), square(30.0, 0.0, 30.0), square(60.0, 0.0, 30.0)]);
        one.shade = Some(Arc::new(vec![0, 4, NONE]));
        one.colours.border = PAGE;
        let done = Painter::default().draw(&order(&[one], exact()));
        assert_eq!([15, 45, 75].map(|x| pixel(&done, x, 15)), [RED, BLUE, Color32::GRAY]);
        // Neighbours have a thin line between them.
        assert_ne!(pixel(&done, 30, 15), RED);
        assert_ne!(pixel(&done, 30, 15), BLUE);
    }

    #[test]
    fn lines_and_points_are_drawn_on_top() {
        let line = [&[1, 2, 0, 0, 0, 2, 0, 0, 0][..], &[10.0f64, 50.0, 90.0, 50.0].iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()].concat();
        let mut points = layer(1, Kind::Points, true, &[point(50.0, 50.0), point(-500.0, 3.0)]);
        points.colours.marks = BLUE;
        let done = Painter::default().draw(&order(&[points, layer(2, Kind::Lines, true, &[line])], exact()));
        assert_eq!((pixel(&done, 50, 50), pixel(&done, 20, 50), pixel(&done, 20, 60)), (BLUE, RED, PAGE));
    }

    fn line(from: [f64; 2], to: [f64; 2]) -> Vec<u8> {
        [&[1, 2, 0, 0, 0, 2, 0, 0, 0][..], &[from, to].iter().flatten().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>()].concat()
    }

    #[test]
    fn a_layer_with_areas_lines_and_points_shows_all_of_them() {
        let mut one = layer(1, Kind::Areas, true, &[square(10.0, 10.0, 30.0), line([10.0, 70.0], [90.0, 70.0]), point(70.0, 25.0), point(25.0, 25.0)]);
        one.colours.marks = BLUE;
        let done = Painter::default().draw(&order(&[one.clone()], exact()));
        assert_eq!((pixel(&done, 15, 15), pixel(&done, 50, 50)), (RED, PAGE));
        assert_eq!((pixel(&done, 70, 25), pixel(&done, 25, 25)), (BLUE, BLUE), "a point beside the area, and one on it");
        assert_ne!(pixel(&done, 50, 70), PAGE, "the line");
        // Each of them can be clicked, and the point comes before the area under it.
        let placed = Placed::new(&one, Projection::Plane);
        assert_eq!([Kind::Points, Kind::Lines, Kind::Areas].map(|kind| placed.at([25.0, 25.0], 4.0, kind)), [Some(3), None, Some(0)]);
        assert_eq!(placed.at([50.0, 72.0], 4.0, Kind::Lines), Some(1));
    }

    #[test]
    fn a_layer_that_loses_its_system_is_taken_off_the_map() {
        let ground = layer(1, Kind::Areas, false, &[square(8.0, 50.0, 1.0)]);
        let mut other = layer(2, Kind::Points, false, &[point(8.5, 50.5)]);
        let mut painter = Painter::default();
        let done = painter.draw(&order(&[ground.clone(), other.clone()], Aim::All));
        assert_eq!(done.facts.unwrap().0.len(), 2);
        (other.edition, other.plane) = (2, true);
        let done = painter.draw(&order(&[ground, other], Aim::All));
        assert_eq!(done.facts.unwrap().0.iter().map(|p| p.id).collect::<Vec<_>>(), [1], "nobody knows where the second one is now");
    }

    #[test]
    fn everything_that_belongs_together_fits_into_the_picture() {
        let near = layer(1, Kind::Areas, false, &[square(-121.0, 37.0, 1.0)]);
        let touching = layer(2, Kind::Points, false, &[point(-120.5, 37.5)]);
        let far = layer(3, Kind::Points, false, &[point(37.5, -80.5)]);
        let mut painter = Painter::default();
        let done = painter.draw(&order(&[near.clone(), touching, far], Aim::All));
        // About 111 km from south to north on 50 points.
        assert!((1800.0..2700.0).contains(&done.view.scale), "{:?}", done.view);
        let (placed, _) = done.facts.expect("the layers are new");
        assert_eq!(placed.len(), 3);
        assert_eq!(placed[0].at(done.view.middle, 0.0, Kind::Areas), Some(0));
        assert!(painter.draw(&order(&[near], Aim::Layer(1))).facts.is_some(), "there are fewer layers now");
        let one = layer(4, Kind::Points, false, &[point(8.0, 50.0)]);
        let done = Painter::default().draw(&order(&[one], Aim::All));
        assert_eq!(done.view.scale, 20.0, "a single place");
        assert_eq!(done.image[(50, 50)], RED);
    }

    #[test]
    fn layers_that_do_not_meet_are_found() {
        let areas = layer(1, Kind::Areas, false, &[square(8.0, 50.0, 1.0), square(9.0, 50.0, 1.0)]);
        let good = layer(2, Kind::Points, false, &[point(8.5, 50.5), point(9.5, 50.5)]);
        assert_eq!(compare(&[areas.clone(), good]), []);
        let some = layer(2, Kind::Points, false, &[point(8.5, 50.5), point(9.5, 51.5), point(9.5, 49.5)]);
        assert_eq!(compare(&[areas.clone(), some]), [Between::Outside { points: 2, areas: 1, count: 2, of: 3 }]);
        // Germany with the numbers in the wrong order is near Somalia, which nothing but the other layer gives away.
        let swapped = layer(2, Kind::Points, false, &[point(50.5, 8.5), point(50.5, 9.5)]);
        let found = compare(&[areas.clone(), swapped]);
        assert!(matches!(found[..], [Between::Apart { one: 2, other: 1, kilometres, turned: true, far: true }] if (5000.0..7000.0).contains(&kilometres)), "{found:?}");
        let elsewhere = layer(2, Kind::Points, false, &[point(8.5, 48.0)]);
        assert!(matches!(compare(&[areas.clone(), elsewhere])[..], [Between::Apart { kilometres, turned: false, far: false, .. }] if (kilometres - 222.0).abs() < 2.0));
        // Dots beside each other are nothing special, but dots on another continent are.
        let dots = |id, lon| layer(id, Kind::Points, false, &[point(lon, 48.0)]);
        assert_eq!(compare(&[dots(1, 8.5), dots(2, 9.0)]), []);
        assert!(matches!(compare(&[dots(1, 8.5), dots(2, 60.0)])[..], [Between::Apart { turned: false, far: true, .. }]));
        let plane = layer(2, Kind::Points, true, &[point(1.0, 1.0)]);
        assert_eq!(compare(&[areas, plane]), [], "nobody knows where that one is");
    }

    #[test]
    fn a_click_finds_the_nearest_place() {
        let placed = Placed::new(&layer(1, Kind::Points, true, &[point(10.0, 10.0), point(14.0, 10.0)]), Projection::Plane);
        assert_eq!([11.0, 13.0, 30.0].map(|x| placed.at([x, 10.0], 5.0, Kind::Points)), [Some(0), Some(1), None]);
        let hole = [[4.0, 4.0], [6.0, 4.0], [6.0, 6.0], [4.0, 6.0], [4.0, 4.0]];
        let outer = [[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0], [0.0, 0.0]];
        let placed = Placed::new(&layer(1, Kind::Areas, true, &[area(&[&outer, &hole])]), Projection::Plane);
        assert_eq!([2.0, 5.0].map(|x| placed.at([x, 5.0], 0.0, Kind::Areas)), [Some(0), None]);
    }
}
