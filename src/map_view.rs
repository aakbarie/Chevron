//! The page that shows a map, with what there is to know about its layers beside it.

use eframe::egui::{
    self, Align, Color32, EventFilter, Frame, Id, Key, Label, Layout, Modifiers, Painter, Popup, Pos2, Rect, RichText, ScrollArea, Sense, Shape,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, pos2, vec2,
};

use crate::app::App;
use crate::map_paint::{self, Aim, Colours, Order, Projection, View, radius};
use crate::maps::{self, Finding, Kind, Layer, Level, Map, NONE, OTHERS, Source, Where};
use crate::session::Language;
use crate::table::many;
use crate::theme::{self, Icon, Look, describe};
use crate::view::{Action, quiet, row};

const TITLE: f32 = 74.0;
const SIDE: f32 = 288.0;
/// Windows that are narrower than this have the layers under the map.
const NARROW: f32 = 700.0;
/// How far one press of an arrow moves the map.
const STEP: f32 = 80.0;

// ---- Colours

/// The colours of maps. Each set was checked: neighbours can be told apart by people who do not see all colours, and
/// a larger value is always further away from the page.
struct Palette {
    /// For words, and for layers of points and lines.
    words: [Color32; 3],
    others: Color32,
    none: Color32,
    /// For numbers of areas, from small to large.
    cool: [Color32; 5],
    /// The same for points and lines, which can lie on such areas.
    warm: [Color32; 5],
    land: Color32,
    border: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

static LIGHT: Palette = Palette {
    words: [rgb(0xf47230), rgb(0x00b894), rgb(0x257de0)],
    others: rgb(0x98989f),
    none: rgb(0xe9e9ed),
    cool: [rgb(0xcce3fd), rgb(0x84b9f3), rgb(0x338ced), rgb(0x1b64be), rgb(0x0e3d7e)],
    warm: [rgb(0xfdd7c7), rgb(0xed9f7c), rgb(0xde5f15), rgb(0xa74302), rgb(0x6c2700)],
    land: rgb(0xebebef),
    border: rgb(0xa9a9b1),
};

static DARK: Palette = Palette {
    words: [rgb(0xe76624), rgb(0x00a888), rgb(0x338ced)],
    others: rgb(0x808088),
    none: rgb(0x38383c),
    cool: [rgb(0x0e3d7e), rgb(0x1b64be), rgb(0x338ced), rgb(0x84b9f3), rgb(0xcce3fd)],
    warm: [rgb(0x6c2700), rgb(0xa74302), rgb(0xde5f15), rgb(0xed9f7c), rgb(0xfdd7c7)],
    land: rgb(0x333337),
    border: rgb(0x68686f),
};

/// The colours of each layer. The first areas are the ground that everything else lies on.
fn colours(map: &Map, look: &Look, dark: bool) -> Vec<Colours> {
    let palette = if dark { &DARK } else { &LIGHT };
    let (mut ground, mut marks) = (false, 0);
    let mut each = |layer: &Layer| {
        let areas = layer.about.as_ref().is_none_or(|a| a.kind == Kind::Areas);
        let filled = areas && !ground && layer.shown;
        ground |= filled;
        let plain = if filled {
            palette.land
        } else {
            marks += 1;
            palette.words.get(marks - 1).copied().unwrap_or(look.text)
        };
        // Points and lines on the ground of their own layer would not stand out in its colour.
        let marks = if filled && layer.about.as_ref().is_some_and(|a| a.shapes.mixed()) {
            marks += 1;
            palette.words.get(marks - 1).copied().unwrap_or(look.text)
        } else {
            plain
        };
        let [a, b, c] = palette.words;
        Colours {
            plain,
            marks,
            filled,
            // Between areas with colours, a little of the page looks calmer than a line.
            border: if layer.shade.is_some() { look.page } else { palette.border },
            classes: if areas { palette.cool } else { palette.warm },
            words: [a, b, c, palette.others],
            none: palette.none,
            by_size: layer.shade.as_ref().is_some_and(|s| s.numbers),
        }
    };
    map.layers.iter().map(&mut each).collect()
}

// ---- The page

pub fn page(app: &mut App, ui: &mut Ui) {
    let ctx = ui.ctx().clone();
    let look = theme::look(&ctx);
    let dark = ui.visuals().dark_mode;
    let mut actions: Vec<Action> = Vec::new();
    let free = app.dialog.is_none() && app.palette.is_none() && app.picker.is_none();
    let session = app.sessions.iter().find(|s| s.language == Language::R);
    let state = State { open: session.is_some_and(|s| s.is_open()), busy: session.is_some_and(|s| s.busy()), looking: app.busy > 0, asking: app.dialog.is_some() };
    let sources = app.sources();
    let area = ui.available_rect_before_wrap();
    let Some(map) = app.map() else { return };
    let id = map.id;
    let colours = colours(map, look, dark);
    let margin: f32 = if area.width() < 760.0 { 16.0 } else { 26.0 };
    let (head, body) = area.split_top_bottom_at_y((area.top() + TITLE).min(area.bottom()));
    top(map, ui, look, head.shrink2(vec2(margin.min(area.width() / 2.0), 0.0)), &sources, &mut actions);
    let body = Rect::from_min_max(pos2(body.left() + margin, body.top()), pos2(body.right() - 10.0, body.bottom() - 10.0));
    if body.width() < 60.0 || body.height() < 60.0 {
        return;
    }
    let (canvas, side) = if area.width() < NARROW {
        let (a, b) = body.split_top_bottom_at_fraction(0.55);
        (a.with_max_x(body.right() - margin + 10.0), b.with_min_y(b.top() + 10.0))
    } else {
        let (a, b) = body.split_left_right_at_x(body.right() - SIDE);
        (a.with_max_x(a.right() - 8.0), b)
    };
    let order = draw(map, ui, look, canvas, &colours, state, free, &mut actions);
    let mut panel = ui.new_child(UiBuilder::new().max_rect(side).layout(Layout::top_down(Align::Min)));
    ScrollArea::vertical().id_salt(("layers", id)).auto_shrink(false).show(&mut panel, |ui| {
        ui.set_width(ui.available_width() - 12.0);
        ui.spacing_mut().item_spacing = vec2(6.0, 4.0);
        layers(map, ui, look, &colours, &mut actions);
    });
    if free && ctx.input(|i| i.key_pressed(Key::Escape)) {
        match app.map().filter(|m| m.picked.is_some()) {
            Some(map) => map.picked = None,
            None => app.back(),
        }
    }
    app.draw_map(id, |_| order);
    for action in actions {
        action(app, &ctx);
    }
}

/// What R is up to.
#[derive(Clone, Copy)]
struct State {
    open: bool,
    busy: bool,
    looking: bool,
    asking: bool,
}

fn top(map: &mut Map, ui: &mut Ui, look: &Look, rect: Rect, sources: &[Source], actions: &mut Vec<Action>) {
    let mut right = row(ui, rect.with_min_y(rect.top() + 14.0).with_max_y(rect.bottom() - 16.0), Layout::right_to_left(Align::Center));
    right.spacing_mut().item_spacing.x = 4.0;
    let add = quiet(&mut right, look, "Add Layer…");
    if add.clicked() {
        actions.push(Box::new(|app, ctx| app.find_files(ctx)));
    }
    Popup::menu(&add).show(|ui| {
        ui.set_min_width(180.0);
        if sources.is_empty() {
            ui.label(RichText::new("R and this project have no other maps").font(theme::body(13.0)).color(look.soft));
        }
        ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            for source in sources {
                let button = ui.button(source.title());
                let button = button.on_hover_text(source.file().map_or("A variable in R".to_owned(), str::to_owned));
                if button.clicked() {
                    let source = source.clone();
                    actions.push(Box::new(move |app, ctx| app.add_layer(ctx, source)));
                }
            }
        });
    });
    if let Some(path) = map.layers.first().and_then(|l| l.source.file()).filter(|p| p.to_lowercase().ends_with(".geojson"))
        && quiet(&mut right, look, "Open as Text").clicked()
    {
        let path = path.to_owned();
        actions.push(Box::new(move |app, ctx| app.open_map_as_text(ctx, path)));
    }
    if quiet(&mut right, look, "Fit").on_hover_text("Show everything (0)").clicked() {
        map.look_at(Aim::All);
    }
    let width = right.min_rect().left() - rect.left() - 14.0;
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 26.0), map.title(), theme::title(25.0), look.text, width);
    let layers = if map.layers.len() == 1 { "1 layer".to_owned() } else { format!("{} layers", map.layers.len()) };
    let (wrong, odd) = map.count();
    let wrong = match wrong {
        0 => String::new(),
        1 => "  ·  1 thing is wrong".into(),
        n => format!("  ·  {n} things are wrong"),
    };
    let odd = match odd {
        0 => String::new(),
        1 => "  ·  1 is worth a look".into(),
        n => format!("  ·  {n} are worth a look"),
    };
    let ready = map.layers.iter().all(|l| l.about.is_some());
    let fine = if ready && wrong.is_empty() && odd.is_empty() { "  ·  Nothing looks wrong" } else { "" };
    theme::write(ui.painter(), pos2(rect.left(), rect.top() + 52.0), &format!("{layers}{wrong}{odd}{fine}"), theme::body(12.5), look.soft, width);
}

// ---- The map itself

/// Where the plane of the map lies on the screen.
#[derive(Clone, Copy)]
struct Screen {
    view: View,
    centre: Pos2,
}

impl Screen {
    fn there(&self, p: [f64; 2]) -> Pos2 {
        let at = |v: f64, middle: f64| ((v - middle) / self.view.scale).clamp(-1e6, 1e6) as f32;
        self.centre + vec2(at(p[0], self.view.middle[0]), -at(p[1], self.view.middle[1]))
    }

    fn back(&self, p: Pos2) -> [f64; 2] {
        let off = p - self.centre;
        [self.view.middle[0] + f64::from(off.x) * self.view.scale, self.view.middle[1] - f64::from(off.y) * self.view.scale]
    }
}

/// The same place stays under the pointer while everything around it grows.
fn zoomed(view: View, centre: Pos2, at: Pos2, times: f64) -> View {
    let scale = (view.scale / times).clamp(1e-7, 1e6);
    let under = Screen { view, centre }.back(at);
    let off = at - centre;
    View { middle: [under[0] - f64::from(off.x) * scale, under[1] + f64::from(off.y) * scale], scale }
}

#[expect(clippy::too_many_arguments, reason = "they are what a page has to know")]
fn draw(map: &mut Map, ui: &mut Ui, look: &Look, rect: Rect, colours: &[Colours], state: State, free: bool, actions: &mut Vec<Action>) -> Order {
    let ctx = ui.ctx().clone();
    let id = Id::unique(("map", map.id));
    let response = ui.interact(rect, id, Sense::click_and_drag());
    let count = map.layers.iter().filter(|l| l.shown).count();
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("Map {} with {count} layers. Arrows move it, plus and minus change its size, 0 shows everything, Enter chooses what is in the middle", map.title())));
    if response.has_focus() {
        ui.memory_mut(|m| m.set_focus_lock_filter(id, EventFilter { horizontal_arrows: true, vertical_arrows: true, ..Default::default() }));
    }
    if free && ui.memory(|m| m.focused().is_none()) {
        response.request_focus();
    }
    let p = ui.painter().with_clip_rect(rect);
    let round = 10.0;
    p.rect_filled(rect, round, look.page);
    let aim = map.aim;
    if let Some(picture) = &map.picture {
        // Until the view is known, the old picture stays.
        let view = if let Aim::At(view) = aim { view } else { picture.view };
        let frame = Screen { view, centre: rect.center() };
        let middle = frame.there(picture.view.middle);
        let size = vec2(picture.size[0], picture.size[1]) * (picture.view.scale / view.scale) as f32;
        p.image(picture.texture.id(), Rect::from_center_size(middle, size), Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)), Color32::WHITE);
        look_around(map, ui, &p, look, &response, frame, colours, free);
    }
    p.rect_stroke(rect, round, Stroke::new(1.0, look.line), StrokeKind::Inside);
    // Cover what the round corners leave over.
    p.rect_stroke(rect.expand(3.0), round + 3.0, Stroke::new(3.0, look.page), StrokeKind::Inside);
    if response.has_focus() && ctx.memory(|m| m.focused() == Some(id)) && ctx.input(|i| i.pointer.hover_pos()).is_none_or(|at| !rect.contains(at)) && map.picture.is_some() {
        // Where Enter chooses something.
        let c = rect.center();
        for step in [vec2(1.0, 0.0), vec2(-1.0, 0.0), vec2(0.0, 1.0), vec2(0.0, -1.0)] {
            p.line_segment([c + step * 4.0, c + step * 10.0], Stroke::new(1.5, look.soft));
        }
    }
    if let Some(text) = missing(map, state) {
        let since = ctx.animate_bool_with_time(id.with("late"), true, 0.4);
        // Quick answers need no announcement.
        if since >= 1.0 || !state.open {
            let galley = theme::set_whole(&p, &text, theme::body(14.0), look.soft, rect.width() - 60.0);
            let at = pos2(rect.center().x - galley.size().x / 2.0, rect.center().y - galley.size().y - 6.0);
            p.galley(at, galley, look.soft);
        }
        if !state.open && !state.looking && !state.asking {
            let mut below = ui.new_child(UiBuilder::new().max_rect(Rect::from_center_size(rect.center() + vec2(0.0, 24.0), vec2(110.0, 32.0))).layout(Layout::centered_and_justified(egui::Direction::TopDown)));
            if below.scope(|ui| theme::button(ui, "Start R", theme::Kind::Main)).inner.clicked() {
                actions.push(Box::new(|app, ctx| app.wake(ctx, Language::R)));
            }
        }
    }
    // On a very large screen, the picture is a little less sharp instead of too large for the graphics card.
    let largest = ctx.input(|i| i.max_texture_side) as f32 / rect.width().max(rect.height());
    let each = || map.layers.iter().zip(colours);
    let everything = each().filter_map(|(l, c)| maps::drawn(l, *c, true)).map(|d| map_paint::Drawn { shade: None, ..d });
    Order {
        layers: each().filter_map(|(l, c)| maps::drawn(l, *c, false)).collect(),
        all: everything.collect(),
        aim: map.aim,
        aimed: map.aimed,
        size: [rect.width().round(), rect.height().round()],
        density: ctx.pixels_per_point().min(largest),
        page: look.page,
    }
}

/// Why there is no map to see yet.
fn missing(map: &Map, state: State) -> Option<String> {
    if map.picture.is_some() && map.layers.iter().any(|l| l.about.is_some()) {
        return None;
    }
    if map.layers.iter().all(|l| l.trouble.is_some()) {
        return map.layers.first().and_then(|l| l.trouble.as_ref()).map(|t| t.0.clone());
    }
    if map.layers.iter().any(|l| l.about.is_some()) {
        return None;
    }
    Some(match state {
        State { open: false, looking: true, .. } => "Looking for R…".into(),
        State { open: false, .. } => "Chevron reads maps with R. It has to be running for that.".into(),
        State { busy: true, .. } => "This map appears as soon as the code is done.".into(),
        _ => "Reading…".into(),
    })
}

/// What happens on the map: moving it, pointing at places and choosing them.
#[expect(clippy::too_many_arguments, reason = "they are what a page has to know")]
fn look_around(map: &mut Map, ui: &Ui, p: &Painter, look: &Look, response: &egui::Response, frame: Screen, colours: &[Colours], free: bool) {
    let (rect, centre) = (response.rect, frame.centre);
    let mut view = frame.view;
    if response.dragged() {
        let by = response.drag_delta();
        view.middle[0] -= f64::from(by.x) * view.scale;
        view.middle[1] += f64::from(by.y) * view.scale;
        ui.set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    let over = response.hover_pos();
    if let Some(at) = over.filter(|_| free && response.hovered()) {
        let (scrolled, pinched) = ui.input(|i| (i.smooth_scroll_delta().y, i.zoom_delta()));
        let times = f64::from(pinched) * f64::from(scrolled / 240.0).exp2();
        if times != 1.0 {
            view = zoomed(view, centre, at, times);
        }
        if response.double_clicked() {
            view = zoomed(view, centre, at, 2.0);
        }
    }
    let mut fit = false;
    let mut chosen = response.clicked().then(|| response.interact_pointer_pos()).flatten();
    if free && response.has_focus() {
        ui.input_mut(|i| {
            for (key, by) in [(Key::ArrowLeft, vec2(-1.0, 0.0)), (Key::ArrowRight, vec2(1.0, 0.0)), (Key::ArrowUp, vec2(0.0, -1.0)), (Key::ArrowDown, vec2(0.0, 1.0))] {
                let times = i.count_and_consume_key(Modifiers::NONE, key) as f32;
                view.middle[0] += f64::from(by.x * STEP * times) * view.scale;
                view.middle[1] -= f64::from(by.y * STEP * times) * view.scale;
            }
            // Plus is above the equals sign on many keyboards. With Ctrl or Cmd these keys change the size of the window's text.
            for (key, times) in [(Key::Plus, 1.5), (Key::Equals, 1.5), (Key::Minus, 1.0 / 1.5)] {
                if i.key_pressed(key) && !i.modifiers.command {
                    view = zoomed(view, centre, centre, times);
                }
            }
            fit = i.consume_key(Modifiers::NONE, Key::Num0);
            if i.consume_key(Modifiers::NONE, Key::Enter) {
                chosen = Some(centre);
            }
        });
    }
    if fit {
        map.look_at(Aim::All);
    } else if view != frame.view {
        map.look_at(Aim::At(view));
    }

    let frame = Screen { view, centre };
    if let Some(at) = chosen {
        let found = under(map, frame, at);
        map.pick(found);
    }
    if let Some(picked) = &map.picked {
        outline(map, p, look, frame, picked.layer, picked.shape);
    }
    if let Some(at) = over.filter(|_| !response.dragged())
        && let Some((layer, shape)) = under(map, frame, at)
    {
        ui.set_cursor_icon(egui::CursorIcon::PointingHand);
        tell(map, p, look, rect, at, layer, shape, colours);
    }
    corner(map, p, look, rect, frame, over);
}

/// The place at a point of the screen. What is drawn on top comes first.
fn under(map: &Map, frame: Screen, at: Pos2) -> Option<(u64, usize)> {
    let place = frame.back(at);
    for kind in [Kind::Points, Kind::Lines, Kind::Areas] {
        for layer in map.layers.iter().rev().filter(|l| l.shown && l.about.as_ref().is_some_and(|a| a.shapes.has(kind))) {
            let Some(placed) = map.placed.iter().find(|p| p.id == layer.id && Some(p.edition) == layer.about.as_ref().map(|a| a.edition)) else { continue };
            let reach = match kind {
                Kind::Points => radius(placed.boxes.len()) + 4.0,
                Kind::Lines => 6.0,
                _ => 0.0,
            };
            if let Some(shape) = placed.at(place, f64::from(reach) * frame.view.scale, kind) {
                return Some((layer.id, shape));
            }
        }
    }
    None
}

/// Mark the place that was chosen.
fn outline(map: &Map, p: &Painter, look: &Look, frame: Screen, layer: u64, shape: usize) {
    let shown = map.layer(layer).is_some_and(|l| l.shown);
    let Some(placed) = map.placed.iter().find(|p| p.id == layer).filter(|_| shown) else { return };
    let wide = Stroke::new(5.0, look.page.gamma_multiply(0.9));
    let line = Stroke::new(2.5, look.accent);
    for (kind, points) in placed.parts(shape) {
        if kind == maps::PartKind::Dot {
            let at = frame.there(points[0]);
            let radius = radius(placed.boxes.len()) + 3.5;
            p.circle_stroke(at, radius, wide);
            p.circle_stroke(at, radius, line);
            continue;
        }
        let mut out: Vec<Pos2> = Vec::new();
        for (i, point) in points.iter().enumerate() {
            let at = frame.there(*point);
            if out.last().is_none_or(|last| (at - *last).length_sq() > 0.6) || i + 1 == points.len() {
                out.push(at);
            }
        }
        if kind != maps::PartKind::Line && out.first() != out.last() {
            out.extend(out.first().copied());
        }
        p.add(Shape::line(out.clone(), wide));
        p.add(Shape::line(out, line));
    }
}

/// What is at the pointer: its name, and the value that gives it its colour.
#[expect(clippy::too_many_arguments, reason = "they are what a label has to know")]
fn tell(map: &Map, p: &Painter, look: &Look, rect: Rect, at: Pos2, layer: u64, shape: usize, colours: &[Colours]) {
    let Some((layer, colours)) = map.layers.iter().zip(colours).find(|(l, _)| l.id == layer) else { return };
    let name = layer.names().and_then(|n| layer.value(n, shape)).map_or_else(|| layer.source.title().to_owned(), str::to_owned);
    let value = layer.by.as_deref().filter(|_| layer.shade.is_some()).map(|by| (by, layer.value(by, shape).unwrap_or("No value")));
    let name = theme::set(p, &name, theme::strong(12.5), look.text, 260.0);
    let value = value.map(|(by, value)| theme::set(p, &format!("{by}: {value}"), theme::body(12.5), look.text, 260.0));
    let swatch = if value.is_some() { 16.0 } else { 0.0 };
    let size = vec2(name.size().x.max(value.as_ref().map_or(0.0, |v| v.size().x + swatch)), name.size().y + value.as_ref().map_or(0.0, |v| v.size().y + 3.0)) + vec2(20.0, 14.0);
    // Beside the pointer, and never outside of the map.
    let x = if at.x + 14.0 + size.x > rect.right() - 6.0 { at.x - 10.0 - size.x } else { at.x + 14.0 };
    let y = (at.y + 14.0).min(rect.bottom() - 6.0 - size.y);
    let label = Rect::from_min_size(pos2(x.max(rect.left() + 6.0), y), size);
    p.rect_filled(label, 7.0, look.card);
    p.rect_stroke(label, 7.0, Stroke::new(1.0, look.line), StrokeKind::Inside);
    let start = label.min + vec2(10.0, 7.0);
    let below = start.y + name.size().y + 3.0;
    p.galley(start, name, look.text);
    if let Some(value) = value {
        let class = layer.shade.as_ref().and_then(|s| s.of.get(shape)).copied().unwrap_or(NONE);
        p.rect_filled(Rect::from_center_size(pos2(start.x + 5.0, below + value.size().y / 2.0), vec2(10.0, 10.0)), 3.0, colours.of(class));
        p.galley(pos2(start.x + swatch, below), value, look.text);
    }
}

/// How far something is, and where the pointer is.
fn corner(map: &Map, p: &Painter, look: &Look, rect: Rect, frame: Screen, over: Option<Pos2>) {
    let Some(projection) = map.picture.as_ref().map(|p| p.projection) else { return };
    let on_page = |at: Pos2, size: Vec2| p.rect_filled(Rect::from_min_size(at, size).expand2(vec2(6.0, 4.0)), 6.0, look.page.gamma_multiply(0.85));
    // Distances are only the same everywhere on a map of a part of the Earth.
    if matches!(projection, Projection::Around { .. }) && rect.width() > 180.0 {
        let long = nice(frame.view.scale * 120.0);
        let width = (long / frame.view.scale) as f32;
        let text = theme::set(p, &distance(long), theme::body(11.5), look.soft, f32::INFINITY);
        let at = pos2(rect.left() + 16.0, rect.bottom() - 18.0);
        on_page(at - vec2(0.0, text.size().y + 6.0), vec2(width.max(text.size().x), text.size().y + 6.0));
        p.galley(at - vec2(0.0, text.size().y + 5.0), text, look.soft);
        p.line(vec![at + vec2(0.0, -4.0), at, at + vec2(width, 0.0), at + vec2(width, -4.0)], Stroke::new(1.5, look.soft));
    }
    if let Some([lon, lat]) = over.and_then(|at| projection.back(frame.back(at))) {
        let digits = (5.0 - frame.view.scale.log10()).clamp(1.0, 5.0) as usize;
        let text = format!("{:.digits$}° {}, {:.digits$}° {}", lat.abs(), if lat < 0.0 { "S" } else { "N" }, lon.abs(), if lon < 0.0 { "W" } else { "E" });
        let text = theme::set(p, &text, theme::body(11.5), look.soft, f32::INFINITY);
        let at = rect.right_bottom() - vec2(14.0, 12.0) - text.size();
        on_page(at, text.size());
        p.galley(at, text, look.soft);
    }
}

/// The largest round number that is not above this.
fn nice(most: f64) -> f64 {
    let ten = 10f64.powf(most.log10().floor());
    [5.0, 2.0, 1.0].into_iter().map(|n| n * ten).find(|n| *n <= most).unwrap_or(ten)
}

fn distance(meters: f64) -> String {
    let short = |v: f64| if v >= 10.0 { many(v.round() as usize) } else { format!("{}", (v * 10.0).round() / 10.0) };
    let feet = meters * 3.28084;
    let here = if meters >= 1000.0 { format!("{} km", many((meters / 1000.0).round() as usize)) } else { format!("{} m", short(meters)) };
    let there = if feet >= 1000.0 { format!("{} mi", short(feet / 5280.0)) } else { format!("{} ft", many(feet.round() as usize)) };
    format!("{here}  ·  {there}")
}

// ---- Beside the map

fn text(ui: &mut Ui, words: &str, size: f32, colour: Color32) {
    ui.add(Label::new(RichText::new(words).font(theme::body(size)).color(colour)).wrap());
}

fn layers(map: &mut Map, ui: &mut Ui, look: &Look, colours: &[Colours], actions: &mut Vec<Action>) {
    chosen(map, ui, look, actions);
    let together = map.findings(false);
    let alone = map.layers.len() == 1;
    let (mut gone, mut find) = (None, None);
    for (layer, colours) in map.layers.iter_mut().zip(colours) {
        ui.push_id(layer.id, |ui| one_layer(layer, ui, look, colours, alone, &mut gone, &mut find));
        ui.add_space(8.0);
        let line = ui.allocate_exact_size(vec2(ui.available_width(), 1.0), Sense::hover()).0;
        ui.painter().hline(line.x_range(), line.center().y, Stroke::new(1.0, look.line));
        ui.add_space(8.0);
    }
    if !together.is_empty() {
        ui.label(RichText::new("The layers together").font(theme::strong(13.5)).color(look.text));
        findings(ui, look, &together);
        ui.add_space(12.0);
    }
    if let Some(layer) = find {
        map.look_at(Aim::Layer(layer));
    }
    if let Some(layer) = gone {
        map.layers.retain(|l| l.id != layer);
        if map.picked.as_ref().is_some_and(|p| p.layer == layer) {
            map.picked = None;
        }
    }
}

/// The row of the place that was clicked.
fn chosen(map: &mut Map, ui: &mut Ui, look: &Look, actions: &mut Vec<Action>) {
    let Some(picked) = &map.picked else { return };
    let Some(layer) = map.layer(picked.layer) else { return };
    let source = layer.source.clone();
    let mut close = false;
    Frame::NONE.fill(look.side).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        let title = picked.row.as_ref().map_or(source.title().to_owned(), |(row, _)| format!("Row {} of {}", many(*row), source.title()));
        ui.horizontal(|ui| {
            let width = ui.available_width() - 32.0;
            let galley = theme::set(ui.painter(), &title, theme::strong(13.5), look.text, width);
            let (place, _) = ui.allocate_exact_size(vec2(width, 28.0), Sense::hover());
            ui.painter().galley(pos2(place.left(), place.center().y - galley.size().y / 2.0), galley, look.text);
            close = theme::icon_button(ui, Icon::Close, "Choose Nothing").clicked();
        });
        let Some((row, values)) = &picked.row else { return };
        if values.is_empty() {
            text(ui, "The table says nothing more about it.", 12.5, look.soft);
        }
        for (name, value) in values {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(name).font(theme::body(12.5)).color(look.soft));
                let value = value.as_deref().map_or(RichText::new("missing").color(look.faint), |v| RichText::new(v).color(look.text));
                ui.label(value.font(theme::body(12.5)));
            });
        }
        if let Source::Variable(name) = &source {
            ui.add_space(4.0);
            if quiet(ui, look, "Show in Table").clicked() {
                let (name, row) = (name.clone(), *row);
                actions.push(Box::new(move |app, _| app.open_row(Language::R, &name, row)));
            }
        }
    });
    ui.add_space(12.0);
    if close {
        map.picked = None;
    }
}

fn one_layer(layer: &mut Layer, ui: &mut Ui, look: &Look, colours: &Colours, alone: bool, gone: &mut Option<u64>, find: &mut Option<u64>) {
    let title = layer.source.title().to_owned();
    let kind = layer.about.as_ref().map(|a| a.kind);
    ui.horizontal(|ui| {
        let switches = if alone { 44.0 } else { 78.0 };
        let (place, over) = ui.allocate_exact_size(vec2(ui.available_width() - switches, 26.0), Sense::hover());
        let mut left = place.left();
        if layer.shade.is_none() && kind.is_some_and(|k| k != Kind::Nothing) {
            let at = pos2(left + 6.0, place.center().y);
            swatch(ui.painter(), at, kind, colours.plain, look);
            if colours.marks != colours.plain {
                ui.painter().circle_filled(at, 3.0, colours.marks);
            }
            left += 19.0;
        }
        theme::write(ui.painter(), pos2(left, place.center().y), &title, theme::strong(13.5), look.text, place.right() - left);
        if let Some(path) = layer.source.file() {
            over.on_hover_text(path);
        }
        if !alone && theme::icon_button(ui, Icon::Close, &format!("Take {title} off the map")).on_hover_text("Take it off the map").clicked() {
            *gone = Some(layer.id);
        }
        let (place, _) = ui.allocate_exact_size(vec2(38.0, 26.0), Sense::hover());
        if theme::switch(ui, place.center(), layer.shown, &format!("Show {title}")).clicked() {
            layer.shown ^= true;
        }
    });
    if let Some((why, code)) = &layer.trouble {
        findings(ui, look, &[Finding { level: Level::Wrong, say: why.clone(), code: code.clone() }]);
        return;
    }
    let Some(about) = &layer.about else {
        return text(ui, "Reading…", 12.5, look.soft);
    };
    ui.horizontal(|ui| {
        ui.label(RichText::new(about.count()).font(theme::body(12.5)).color(look.soft));
        // With one layer, the button at the top does the same.
        if !alone && matches!(about.place, Where::Known | Where::Doubted | Where::Guessed) && quiet(ui, look, "Find").on_hover_text(format!("Show all of {title}")).clicked() {
            *find = Some(layer.id);
        }
    });
    text(ui, &about.system(), 12.5, look.soft);
    if matches!(about.place, Where::Nowhere) {
        text(ui, "It is not on the map. The reason is below.", 12.5, look.soft);
    }
    if !about.columns.is_empty() && !matches!(about.kind, Kind::Nothing) {
        ui.add_space(3.0);
        shade(layer, ui, look, &title);
    }
    if let Some(shade) = &layer.shade {
        ui.add_space(3.0);
        for (class, words, count) in &shade.legend {
            let (place, line) = ui.allocate_exact_size(vec2(ui.available_width(), 20.0), Sense::hover());
            line.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, format!("{words}: {}", many(*count))));
            swatch(ui.painter(), pos2(place.left() + 7.0, place.center().y), kind, colours.of(*class), look);
            let count = theme::set(ui.painter(), &many(*count), theme::body(12.0), look.soft, 80.0);
            let end = place.right() - count.size().x;
            let colour = if matches!(*class, NONE | OTHERS) && !shade.numbers || *class == NONE { look.soft } else { look.text };
            theme::write(ui.painter(), pos2(place.left() + 22.0, place.center().y), words, theme::body(12.5), colour, end - place.left() - 32.0);
            ui.painter().galley(pos2(end, place.center().y - count.size().y / 2.0), count, look.soft);
        }
    }
    if let Some(about) = &layer.about {
        findings(ui, look, &about.findings);
    }
}

/// A sample of the colour, in the shape that it has on the map.
fn swatch(p: &Painter, at: Pos2, kind: Option<Kind>, colour: Color32, look: &Look) {
    match kind {
        Some(Kind::Points) => _ = p.circle_filled(at, 5.0, colour),
        Some(Kind::Lines) => _ = p.line_segment([at - vec2(7.0, 0.0), at + vec2(7.0, 0.0)], Stroke::new(3.0, colour)),
        _ => {
            let rect = Rect::from_center_size(at, vec2(13.0, 13.0));
            p.rect_filled(rect, 3.5, colour);
            p.rect_stroke(rect, 3.5, Stroke::new(1.0, look.line), StrokeKind::Inside);
        }
    }
}

/// Choose the column that gives the colours.
fn shade(layer: &mut Layer, ui: &mut Ui, look: &Look, title: &str) {
    let columns: Vec<String> = layer.about.iter().flat_map(|a| &a.columns).map(|(name, _)| name.clone()).collect();
    let shown = layer.by.as_ref().map_or("Shade by a column…".to_owned(), |by| format!("Shaded by {by}"));
    let (rect, response) = ui.allocate_exact_size(vec2(ui.available_width(), 30.0), Sense::click());
    describe(&response, layer.by.is_some(), &format!("{title}: {shown}"));
    let warm = response.hovered() || response.has_focus();
    ui.painter().rect_filled(rect, 8.0, if warm { look.fill } else { look.side });
    theme::write(ui.painter(), pos2(rect.left() + 11.0, rect.center().y), &shown, theme::body(12.5), look.text, rect.width() - 36.0);
    theme::disclosure(ui.painter(), pos2(rect.right() - 14.0, rect.center().y + 1.0), 1.0, look.soft);
    let mut wanted = None;
    Popup::menu(&response).show(|ui| {
        ui.set_min_width(200.0);
        ScrollArea::vertical().max_height(320.0).show(ui, |ui| {
            if layer.by.is_some() && ui.button("All the same").clicked() {
                wanted = Some(None);
            }
            for name in columns {
                if ui.button(&name).clicked() {
                    wanted = Some(Some(name));
                }
            }
        });
    });
    if let Some(by) = wanted {
        layer.shade_by(by);
    }
}

/// What is wrong or worth a look, each with the code that helps.
fn findings(ui: &mut Ui, look: &Look, all: &[Finding]) {
    for (i, finding) in all.iter().enumerate() {
        ui.add_space(6.0);
        let (title, colour) = match finding.level {
            Level::Wrong => ("Wrong", look.danger),
            Level::Look => ("Worth a look", look.text),
            Level::Note => ("Good to know", look.soft),
        };
        ui.label(RichText::new(title).font(theme::strong(12.0)).color(colour));
        text(ui, &finding.say, 12.5, look.text);
        if finding.code.is_empty() {
            continue;
        }
        Frame::NONE.fill(look.side).corner_radius(8.0).inner_margin(egui::Margin::symmetric(10, 7)).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.add(Label::new(RichText::new(&finding.code).font(theme::code(11.5)).color(look.text)).wrap());
        });
        ui.push_id(("copy", i), |ui| {
            if quiet(ui, look, "Copy Code").clicked() {
                ui.copy_text(finding.code.clone());
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_place_stays_under_the_pointer() {
        let centre = pos2(200.0, 100.0);
        let view = View { middle: [1000.0, -500.0], scale: 10.0 };
        let at = pos2(260.0, 40.0);
        let before = Screen { view, centre }.back(at);
        let closer = Screen { view: zoomed(view, centre, at, 4.0), centre };
        assert_eq!(closer.view.scale, 2.5);
        let after = closer.back(at);
        assert!((before[0] - after[0]).abs() < 1e-9 && (before[1] - after[1]).abs() < 1e-9);
        assert_eq!(closer.there(before), at);
    }

    #[test]
    fn distances_are_round() {
        assert_eq!([950.0, 120.0, 51_000.0, 0.7].map(nice), [500.0, 100.0, 50_000.0, 0.5]);
        assert_eq!(distance(50_000.0), "50 km  ·  31 mi");
        assert_eq!(distance(200.0), "200 m  ·  656 ft");
        assert_eq!(distance(1000.0), "1 km  ·  0.6 mi");
    }
}
