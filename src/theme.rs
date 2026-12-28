//! Type, colour and the few controls the interface is made of.
//!
//! Three typefaces, each with one job: a Garamond for titles and prose, Inter for the interface,
//! Geist Mono for code. Colour is kept for things that can be acted on, or that need attention.
//!
//! How strong a colour is follows from how much it matters, as people cannot help noticing strong ones. In
//! experiments saturation stirs people more than hue or brightness do, and hue only counts once a colour is strong,
//! red the most (Wilms and Oberfeld, 2018). So whatever stays on the screen has next to no colour, tints behind text
//! have little, code has a medium strength that is the same for every part, and only “waiting for you” and the one
//! button to press come close to full strength. Neighbours do not differ much in colour, which people find tiring
//! (Haigh and others, 2013). Light text on dark is not quite white, as it seems to glow otherwise. The tests below
//! hold all of this fast.

use std::sync::Arc;

use eframe::egui::text::{LayoutJob, TextWrapping};
use eframe::egui::{pos2, 
    self, Color32, ColorImage, Context, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, FontTweak, Galley, Id, Painter, Pos2,
    Rect, Response, Role, Sense, Shadow, Stroke, StrokeKind, SystemTheme, TextFormat, TextStyle, TextureFilter, TextureHandle, TextureOptions,
    Theme, ThemePreference, Ui, Vec2, ViewportCommand, WidgetInfo, vec2,
};
use serde::{Deserialize, Serialize};

pub struct Look {
    pub page: Color32,
    pub side: Color32,
    /// Quiet fill for controls and selected rows.
    pub fill: Color32,
    pub hover: Color32,
    pub card: Color32,
    pub line: Color32,
    pub text: Color32,
    pub soft: Color32,
    pub faint: Color32,
    pub accent: Color32,
    pub on_accent: Color32,
    pub danger: Color32,
    /// The ring's lit marks.
    pub spark: Color32,
    /// The light that shows work in progress. That is nothing to worry about, so it is softer than `spark`.
    pub working: Color32,
    pub selection: Color32,
    pub hit: Color32,
    pub hit_current: Color32,
    /// Behind lines an agent wants to add or remove.
    pub added: Color32,
    pub removed: Color32,
    pub code: Code,
}

/// Colours for code. Keywords have none: they are set in a heavier weight instead.
pub struct Code {
    pub comment: Color32,
    pub string: Color32,
    pub number: Color32,
    pub function: Color32,
    pub kind: Color32,
}

const fn rgb(hex: u32) -> Color32 {
    Color32::from_rgb((hex >> 16) as u8, (hex >> 8) as u8, hex as u8)
}

pub static LIGHT: Look = Look {
    page: rgb(0xffffff),
    side: rgb(0xf5f5f7),
    fill: rgb(0xe9e9ed),
    hover: rgb(0xf0f0f3),
    card: rgb(0xffffff),
    line: rgb(0xd9d9de),
    text: rgb(0x1d1d1f),
    soft: rgb(0x66666c),
    faint: rgb(0x8b8b91),
    accent: rgb(0x0066cc),
    on_accent: rgb(0xffffff),
    danger: rgb(0xb33538),
    spark: rgb(0xef8a24),
    working: rgb(0xdc6453),
    selection: rgb(0xd1e3f9),
    hit: rgb(0xfbf0d0),
    hit_current: rgb(0xf8d68a),
    added: rgb(0xe5f6eb),
    removed: rgb(0xffebeb),
    code: Code {
        comment: rgb(0x6f6f75),
        string: rgb(0x027453),
        number: rgb(0x965527),
        function: rgb(0x255ea7),
        kind: rgb(0x7c4b90),
    },
};

pub static DARK: Look = Look {
    page: rgb(0x1d1d1f),
    side: rgb(0x242427),
    fill: rgb(0x38383c),
    hover: rgb(0x2d2d31),
    card: rgb(0x2b2b2e),
    line: rgb(0x414145),
    text: rgb(0xe2e2e6),
    soft: rgb(0xa7a7ad),
    faint: rgb(0x75757c),
    accent: rgb(0x5ca4f4),
    on_accent: rgb(0x08182a),
    danger: rgb(0xf68a84),
    spark: rgb(0xfaa656),
    working: rgb(0xe86f60),
    selection: rgb(0x2c4869),
    hit: rgb(0x4b442f),
    hit_current: rgb(0x745e2b),
    added: rgb(0x26372e),
    removed: rgb(0x412c2d),
    code: Code {
        comment: rgb(0x909097),
        string: rgb(0x86d0b0),
        number: rgb(0xe9b483),
        function: rgb(0x8bbcf7),
        kind: rgb(0xd4aae3),
    },
};

pub fn look(ctx: &Context) -> &'static Look {
    if ctx.theme() == Theme::Dark { &DARK } else { &LIGHT }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Appearance {
    #[default]
    System,
    Light,
    Dark,
}

impl Appearance {
    pub fn apply(self, ctx: &Context) {
        let (inside, title_bar) = match self {
            Self::System => (ThemePreference::System, SystemTheme::SystemDefault),
            Self::Light => (ThemePreference::Light, SystemTheme::Light),
            Self::Dark => (ThemePreference::Dark, SystemTheme::Dark),
        };
        ctx.set_theme(inside);
        ctx.send_viewport_cmd(ViewportCommand::SetTheme(title_bar));
    }
}

// ---- Type

fn family(name: &'static str) -> FontFamily {
    FontFamily::Name(name.into())
}

/// Titles. Meant to be large.
pub fn title(size: f32) -> FontId {
    FontId::new(size, family("title"))
}

pub fn body(size: f32) -> FontId {
    FontId::proportional(size)
}

pub fn strong(size: f32) -> FontId {
    FontId::new(size, family("strong"))
}

pub fn prose(size: f32) -> FontId {
    FontId::new(size, family("prose"))
}

pub fn prose_strong(size: f32) -> FontId {
    FontId::new(size, family("prose strong"))
}

pub fn code(size: f32) -> FontId {
    FontId::monospace(size)
}

/// The same widths as `code`, so columns still line up.
pub fn code_strong(size: f32) -> FontId {
    FontId::new(size, family("code strong"))
}

fn fonts() -> FontDefinitions {
    const GARAMOND: &[u8] = include_bytes!("../assets/fonts/EBGaramond.ttf");
    const INTER: &[u8] = include_bytes!("../assets/fonts/Inter.ttf");
    const MONO: &[u8] = include_bytes!("../assets/fonts/GeistMono.ttf");
    let mut fonts = FontDefinitions::default();
    // egui's own fonts fill in for symbols that these three do not have. For code, the first of them has letters of equal width too.
    let [fallback, for_code] = [FontFamily::Proportional, FontFamily::Monospace].map(|f| fonts.families[&f].clone());
    for (name, bytes, weight, target) in [
        ("title", GARAMOND, 500.0, family("title")),
        ("prose", GARAMOND, 420.0, family("prose")),
        ("prose strong", GARAMOND, 650.0, family("prose strong")),
        ("body", INTER, 420.0, FontFamily::Proportional),
        ("strong", INTER, 580.0, family("strong")),
        ("code", MONO, 400.0, FontFamily::Monospace),
        ("code strong", MONO, 680.0, family("code strong")),
    ] {
        let mut tweak = FontTweak::default();
        tweak.coords.push(b"wght", weight);
        fonts.font_data.insert(name.into(), Arc::new(FontData::from_static(bytes).tweak(tweak)));
        let mut chain = vec![name.to_owned()];
        chain.extend(if name.starts_with("code") { &for_code } else { &fallback }.iter().cloned());
        fonts.families.insert(target, chain);
    }
    fonts
}

/// Large type looks loose unless it is set a little tighter.
pub fn tracking(size: f32) -> f32 {
    if size >= 20.0 { -0.012 * size } else { 0.0 }
}

/// Lay out one line, cut off with … if it does not fit.
pub fn set(p: &Painter, text: &str, font: FontId, colour: Color32, width: f32) -> Arc<Galley> {
    let mut format = TextFormat::simple(font, colour);
    format.extra_letter_spacing = tracking(format.font_id.size);
    let mut job = LayoutJob::simple_format(text.to_owned(), format);
    if width.is_finite() {
        job.wrap = TextWrapping::truncate_at_width(width.max(0.0));
    }
    p.layout_job(job)
}

/// The same, on as many lines as it takes.
pub fn set_whole(p: &Painter, text: &str, font: FontId, colour: Color32, width: f32) -> Arc<Galley> {
    let mut format = TextFormat::simple(font, colour);
    format.extra_letter_spacing = tracking(format.font_id.size);
    let mut job = LayoutJob::simple_format(text.to_owned(), format);
    job.wrap = TextWrapping::wrap_at_width(width.max(0.0));
    p.layout_job(job)
}

/// Paint one line of text starting at `at.x` and centred on `at.y`. Returns its right edge.
pub fn write(p: &Painter, at: Pos2, text: &str, font: FontId, colour: Color32, width: f32) -> f32 {
    let galley = set(p, text, font, colour, width);
    let size = galley.size();
    p.galley(at - vec2(0.0, size.y / 2.0), galley, colour);
    at.x + size.x
}

// ---- Setting up

pub fn install(ctx: &Context, appearance: Appearance) {
    ctx.set_fonts(fonts());
    // Ctrl+Plus and Ctrl+Minus change the text size instead.
    ctx.options_mut(|o| o.zoom_with_keyboard = false);
    appearance.apply(ctx);
    for (theme, look) in [(Theme::Light, &LIGHT), (Theme::Dark, &DARK)] {
        ctx.style_mut_of(theme, |s| style(s, look));
    }
}

fn style(s: &mut egui::Style, look: &Look) {
    s.text_styles = [
        (TextStyle::Small, body(12.0)),
        (TextStyle::Body, body(14.0)),
        (TextStyle::Button, body(13.5)),
        (TextStyle::Heading, title(26.0)),
        (TextStyle::Monospace, code(13.0)),
    ]
    .into();
    s.spacing.item_spacing = vec2(8.0, 6.0);
    s.spacing.button_padding = vec2(10.0, 5.0);
    s.spacing.menu_margin = egui::Margin::same(6);
    s.spacing.interact_size.y = 28.0;
    s.spacing.scroll.floating = true;
    let v = &mut s.visuals;
    let shadow = Shadow { offset: [0, 12], blur: 40, spread: 0, color: Color32::from_black_alpha(if v.dark_mode { 130 } else { 50 }) };
    v.panel_fill = look.page;
    v.window_fill = look.card;
    v.window_stroke = Stroke::new(1.0, look.line);
    v.window_corner_radius = CornerRadius::same(14);
    v.window_shadow = shadow;
    v.popup_shadow = shadow;
    v.menu_corner_radius = CornerRadius::same(10);
    v.extreme_bg_color = look.page;
    v.faint_bg_color = look.side;
    v.text_edit_bg_color = Some(look.fill);
    v.hyperlink_color = look.accent;
    v.error_fg_color = look.danger;
    v.weak_text_color = Some(look.soft);
    v.selection.bg_fill = look.selection;
    v.selection.stroke = Stroke::new(1.0, look.text);
    v.text_cursor.stroke = Stroke::new(2.0, look.accent);
    let w = &mut v.widgets;
    for (state, fill) in [
        (&mut w.noninteractive, look.card),
        (&mut w.inactive, Color32::TRANSPARENT),
        (&mut w.hovered, look.fill),
        (&mut w.active, look.fill),
        (&mut w.open, look.fill),
    ] {
        state.bg_fill = fill;
        state.weak_bg_fill = fill;
        state.fg_stroke = Stroke::new(1.0, look.text);
        state.bg_stroke = Stroke::NONE;
        state.corner_radius = CornerRadius::same(7);
        state.expansion = 0.0;
    }
    w.noninteractive.bg_stroke = Stroke::new(1.0, look.line);
    // Scroll bars take their colour from these.
    w.inactive.bg_fill = look.faint;
    w.hovered.bg_fill = look.soft;
    w.active.bg_fill = look.soft;
}

// ---- Controls

#[derive(Clone, Copy, PartialEq)]
pub enum Kind {
    /// The one thing most people will want to do here.
    Main,
    Plain,
    /// Loses something for good.
    Danger,
}

/// Tell screen readers, and the tests, what this is.
/// A picture that is ready to be shown. Smaller copies made in advance keep thin lines smooth.
/// Graphics cards have a limit, so a picture that is larger loses detail instead of ending the program.
pub fn texture(ctx: &Context, name: &str, image: Arc<ColorImage>) -> TextureHandle {
    let options = TextureOptions { mipmap_mode: Some(TextureFilter::Linear), ..TextureOptions::LINEAR };
    let [width, height] = image.resolution();
    let step = width.max(height).div_ceil(ctx.input(|i| i.max_texture_side).max(1));
    if step < 2 {
        return ctx.load_texture(name, image, options);
    }
    let size = [width.div_ceil(step), height.div_ceil(step)];
    let from = image.pixels();
    let pixels = (0..size[0] * size[1]).map(|i| {
        let (left, top) = (i % size[0] * step, i / size[0] * step);
        let mut sum = [0; 4];
        let mut count = 0;
        for y in top..height.min(top + step) {
            for pixel in &from[y * width + left..y * width + width.min(left + step)] {
                pixel.to_array().iter().zip(&mut sum).for_each(|(part, all)| *all += usize::from(*part));
                count += 1;
            }
        }
        let [r, g, b, a] = sum.map(|all| (all / count) as u8);
        Color32::from_rgba_premultiplied(r, g, b, a)
    });
    ctx.load_texture(name, ColorImage::new(size, pixels.collect()), options)
}

pub fn describe(response: &Response, selected: bool, label: &str) {
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
}

/// 0 at rest, 1 when pointed at or reached with the keyboard.
fn warmth(ui: &Ui, response: &Response) -> f32 {
    ui.ctx().animate_bool_with_time(response.id, response.hovered() || response.has_focus(), 0.1)
}

pub fn button(ui: &mut Ui, label: &str, kind: Kind) -> Response {
    let look = look(ui.ctx());
    let (fill, text) = match kind {
        Kind::Main => (look.accent, look.on_accent),
        Kind::Plain => (look.fill, look.text),
        Kind::Danger => (look.fill, look.danger),
    };
    let galley = set(ui.painter(), label, strong(13.5), text, f32::INFINITY);
    let (rect, response) = ui.allocate_exact_size(vec2(galley.size().x + 30.0, 32.0), Sense::click());
    describe(&response, false, label);
    let fill = fill.lerp_to_gamma(look.text, warmth(ui, &response) * 0.1);
    ui.painter().rect_filled(rect, 9.0, fill);
    if response.has_focus() {
        ui.painter().rect_stroke(rect.expand(2.0), 11.0, Stroke::new(2.0, look.accent.gamma_multiply(0.5)), StrokeKind::Outside);
    }
    ui.painter().galley(rect.center() - galley.size() / 2.0, galley, text);
    response
}

/// An on-off switch around a point.
pub fn switch(ui: &mut Ui, centre: Pos2, on: bool, label: &str) -> Response {
    let look = look(ui.ctx());
    let rect = Rect::from_center_size(centre, vec2(38.0, 23.0));
    let response = ui.interact(rect, ui.scope_id().with(("switch", label)), Sense::click());
    describe(&response, on, label);
    let turn = ui.ctx().animate_bool_with_time(response.id, on, 0.12);
    let p = ui.painter();
    p.rect_filled(rect, 11.5, look.faint.lerp_to_gamma(look.accent, turn));
    let knob = egui::pos2(egui::lerp(rect.left() + 11.5..=rect.right() - 11.5, turn), rect.center().y);
    p.circle_filled(knob, 9.5, Color32::WHITE);
    if response.has_focus() {
        p.rect_stroke(rect.expand(2.0), 13.5, Stroke::new(2.0, look.accent.gamma_multiply(0.5)), StrokeKind::Outside);
    }
    response
}

#[derive(Clone, Copy)]
pub enum Icon {
    Add,
    Close,
    Sidebar,
    /// A window with three parts.
    Split,
    Search,
    Up,
    Down,
    More,
    /// A ring with a spark in it.
    Agents,
    Play,
    Stop,
    /// Three stars, two of them linked to the third.
    Memory,
    Back,
    Forward,
    Folder,
    File,
    /// An arrow that leaves a tray.
    Deploy,
    /// Three columns of cards.
    Board,
    /// An open book.
    Guide,
    /// A window with something to read in it.
    App,
    /// Four projects.
    Projects,
    /// Somebody says something.
    Requests,
    /// A line that leaves another one.
    Git,
    /// The thing that opens doors.
    Key,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str) -> Response {
    icon_switch(ui, icon, label, false)
}

/// An icon for something that is on or off.
pub fn icon_switch(ui: &mut Ui, icon: Icon, label: &str, on: bool) -> Response {
    let look = look(ui.ctx());
    let (rect, response) = ui.allocate_exact_size(Vec2::splat(28.0), Sense::click());
    describe(&response, on, label);
    let warm = if on { 1.0 } else { warmth(ui, &response) };
    ui.painter().rect_filled(rect, 8.0, look.fill.gamma_multiply(warm));
    draw_icon(ui.painter(), rect.center(), icon, look.soft.lerp_to_gamma(look.text, warm));
    response
}

/// Fine line drawings, all on the same small grid.
pub fn draw_icon(p: &Painter, c: Pos2, icon: Icon, colour: Color32) {
    let pen = Stroke::new(1.5, colour);
    let line = |a: Vec2, b: Vec2| {
        p.line_segment([c + a, c + b], pen);
    };
    match icon {
        Icon::Add => {
            line(vec2(-5.5, 0.0), vec2(5.5, 0.0));
            line(vec2(0.0, -5.5), vec2(0.0, 5.5));
        }
        Icon::Close => {
            line(vec2(-3.5, -3.5), vec2(3.5, 3.5));
            line(vec2(-3.5, 3.5), vec2(3.5, -3.5));
        }
        Icon::Sidebar => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), 3.0, pen, StrokeKind::Middle);
            line(vec2(-2.5, -6.0), vec2(-2.5, 6.0));
        }
        Icon::Split => {
            p.rect_stroke(Rect::from_center_size(c, vec2(16.0, 12.0)), 3.0, pen, StrokeKind::Middle);
            line(vec2(1.5, -6.0), vec2(1.5, 6.0));
            line(vec2(-8.0, 1.0), vec2(1.5, 1.0));
        }
        Icon::Search => {
            p.circle_stroke(c + vec2(-1.5, -1.5), 4.0, pen);
            line(vec2(2.4, 2.4), vec2(5.5, 5.5));
        }
        Icon::Up | Icon::Down => {
            let d = if matches!(icon, Icon::Up) { -1.0 } else { 1.0 };
            p.line(vec![c + vec2(-4.5, -2.0 * d), c + vec2(0.0, 2.5 * d), c + vec2(4.5, -2.0 * d)], pen);
        }
        Icon::Back | Icon::Forward => {
            let d = if matches!(icon, Icon::Back) { -1.0 } else { 1.0 };
            p.line(vec![c + vec2(-2.0 * d, -4.5), c + vec2(2.5 * d, 0.0), c + vec2(-2.0 * d, 4.5)], pen);
        }
        Icon::Folder => {
            let points = [vec2(-7.0, 5.5), vec2(-7.0, -5.5), vec2(-2.0, -5.5), vec2(-0.2, -3.3), vec2(7.0, -3.3), vec2(7.0, 5.5)].map(|v| c + v);
            p.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.4, colour)));
        }
        Icon::File => {
            // A page with a folded corner.
            let points = [vec2(-5.0, 6.5), vec2(-5.0, -6.5), vec2(1.5, -6.5), vec2(5.0, -3.0), vec2(5.0, 6.5)].map(|v| c + v);
            p.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.2, colour)));
            p.line(vec![c + vec2(1.5, -6.5), c + vec2(1.5, -3.0), c + vec2(5.0, -3.0)], Stroke::new(1.2, colour));
        }
        Icon::Deploy => {
            line(vec2(0.0, 2.5), vec2(0.0, -6.0));
            p.line(vec![c + vec2(-3.4, -2.8), c + vec2(0.0, -6.2), c + vec2(3.4, -2.8)], pen);
            p.line(vec![c + vec2(-6.0, 1.5), c + vec2(-6.0, 5.5), c + vec2(6.0, 5.5), c + vec2(6.0, 1.5)], pen);
        }
        Icon::Git => {
            let (left, right) = (c.x - 3.5, c.x + 4.5);
            p.vline(left, c.y - 2.6..=c.y + 2.6, pen);
            p.line(vec![pos2(right, c.y - 2.4), pos2(right, c.y - 0.6), pos2(right - 2.0, c.y + 1.2), pos2(left, c.y + 1.2)], pen);
            for at in [pos2(left, c.y - 4.7), pos2(left, c.y + 4.7), pos2(right, c.y - 4.5)] {
                p.circle_stroke(at, 2.0, pen);
            }
        }
        Icon::Key => {
            p.circle_stroke(c + vec2(-3.4, 0.0), 3.0, pen);
            line(vec2(-0.4, 0.0), vec2(6.6, 0.0));
            line(vec2(3.0, 0.0), vec2(3.0, 2.8));
            line(vec2(6.0, 0.0), vec2(6.0, 3.4));
        }
        Icon::Board => {
            for (x, tall) in [(-6.0, 11.0), (0.0, 6.0), (6.0, 8.5)] {
                p.rect_stroke(Rect::from_min_size(c + vec2(x - 1.9, -5.5), vec2(3.8, tall)), 1.2, Stroke::new(1.3, colour), StrokeKind::Middle);
            }
        }
        Icon::Guide => {
            // Two pages that meet in the middle, a little lower there.
            let pen = Stroke::new(1.3, colour);
            for side in [-1.0, 1.0] {
                let page = [vec2(0.0, -4.0), vec2(side * 3.4, -5.4), vec2(side * 7.0, -4.6), vec2(side * 7.0, 4.6), vec2(side * 3.4, 3.8), vec2(0.0, 5.2)];
                p.line(page.iter().map(|at| c + *at).collect(), pen);
            }
            p.line_segment([c + vec2(0.0, -4.0), c + vec2(0.0, 5.2)], pen);
        }
        Icon::App => {
            let pen = Stroke::new(1.3, colour);
            p.rect_stroke(Rect::from_center_size(c, vec2(14.0, 11.5)), 2.6, pen, StrokeKind::Middle);
            p.line_segment([c + vec2(-7.0, -2.2), c + vec2(7.0, -2.2)], pen);
        }
        Icon::Projects => {
            for at in [vec2(-3.7, -3.7), vec2(3.7, -3.7), vec2(-3.7, 3.7), vec2(3.7, 3.7)] {
                p.rect_stroke(Rect::from_center_size(c + at, Vec2::splat(5.0)), 1.4, Stroke::new(1.3, colour), StrokeKind::Middle);
            }
        }
        Icon::Requests => {
            let points = [vec2(-7.0, -5.5), vec2(7.0, -5.5), vec2(7.0, 3.0), vec2(-0.5, 3.0), vec2(-4.0, 6.4), vec2(-4.0, 3.0), vec2(-7.0, 3.0)].map(|v| c + v);
            p.add(egui::Shape::closed_line(points.to_vec(), Stroke::new(1.3, colour)));
            line(vec2(-3.6, -1.3), vec2(3.6, -1.3));
        }
        Icon::More => {
            for x in [-5.0, 0.0, 5.0] {
                p.circle_filled(c + vec2(x, 0.0), 1.4, colour);
            }
        }
        Icon::Agents => {
            p.circle_stroke(c, 5.5, pen);
            p.circle_filled(c, 1.8, colour);
        }
        Icon::Play => {
            // The outline rounds the corners.
            let points = [vec2(-3.4, -5.0), vec2(5.0, 0.0), vec2(-3.4, 5.0)].map(|v| c + v);
            p.add(egui::Shape::convex_polygon(points.to_vec(), colour, pen));
        }
        Icon::Memory => {
            let stars = [vec2(-5.0, 3.5), vec2(0.5, -4.5), vec2(5.5, 4.5)];
            line(stars[0], stars[1]);
            line(stars[1], stars[2]);
            for star in stars {
                p.circle_filled(c + star, 2.6, colour);
            }
        }
        Icon::Stop => _ = p.rect_filled(Rect::from_center_size(c, Vec2::splat(10.0)), 2.5, colour),
    }
}

/// A small arrow that points right, turning down as `open` goes from 0 to 1.
pub fn disclosure(p: &Painter, c: Pos2, open: f32, colour: Color32) {
    let turn = egui::emath::Rot2::from_angle(open * std::f32::consts::FRAC_PI_2);
    let points = [vec2(-1.8, -3.8), vec2(2.0, 0.0), vec2(-1.8, 3.8)].map(|v| c + turn * v);
    p.line(points.to_vec(), Stroke::new(1.5, colour));
}

/// Keep a value between frames. Returns whether it is different from last time.
pub fn changed<T: Clone + Send + Sync + 'static + PartialEq>(ctx: &Context, name: &'static str, value: T) -> bool {
    let id = Id::unique(name);
    let changed = ctx.data(|d| d.get_temp::<T>(id)).as_ref() != Some(&value);
    if changed {
        ctx.data_mut(|d| d.insert_temp(id, value));
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Contrast as defined by the web accessibility guidelines, from 1 to 21.
    fn contrast(a: Color32, b: Color32) -> f32 {
        let brightness = |c: Color32| {
            let part = |v: u8| {
                let v = v as f32 / 255.0;
                if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
            };
            0.2126 * part(c.r()) + 0.7152 * part(c.g()) + 0.0722 * part(c.b())
        };
        let (a, b) = (brightness(a), brightness(b));
        (a.max(b) + 0.05) / (a.min(b) + 0.05)
    }

    #[test]
    fn symbols_that_programs_print_can_be_shown() {
        let ctx = Context::default();
        ctx.set_fonts(fonts());
        ctx.run_ui(Default::default(), |_| {}).textures_delta.clear();
        // Programs that draw their own windows need these. Others, such as the thin tick of pytest, come from the fonts of the system.
        let symbols = "✔✖ℹ⚠★●○◉•…→←↑↓❯›»─━│┃┌┐└┘├┤┬┴┼╭╮╰╯═║█▉▊▋▌▍▎▏░▒▓▁▂▃▄▅▆▇■□▪▲▶▼◀";
        for font in [code(13.0), code_strong(13.0)] {
            let missing: String = symbols.chars().filter(|c| !ctx.fonts_mut(|f| f.has_glyph(&font, *c))).collect();
            assert_eq!(missing, "");
        }
    }

    #[test]
    fn all_text_is_easy_to_read_in_light_and_dark() {
        for (name, l) in [("light", &LIGHT), ("dark", &DARK)] {
            let c = &l.code;
            let mut pairs = vec![(l.on_accent, l.accent)];
            for paper in [l.page, l.side, l.card, l.hover, l.fill] {
                pairs.extend([l.text, l.soft, l.danger].map(|ink| (ink, paper)));
            }
            for paper in [l.page, l.side] {
                pairs.extend([c.comment, c.string, c.number, c.function, c.kind, l.accent].map(|ink| (ink, paper)));
            }
            for paper in [l.selection, l.hit, l.hit_current, l.added, l.removed] {
                pairs.push((l.text, paper));
            }
            for (ink, paper) in pairs {
                let c = contrast(ink, paper);
                assert!(c >= 4.5, "{name}: {ink:?} on {paper:?} has a contrast of only {c:.2}");
            }
        }
    }

    /// Lightness from 0 to 100, and the strength of the colour, both as in CIELAB. The third value is where the
    /// colour is on the plane in which equal distances look about equal, without its lightness.
    fn seen(c: Color32) -> (f32, f32, [f32; 2]) {
        let part = |v: u8| {
            let v = v as f32 / 255.0;
            if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let (r, g, b) = (part(c.r()), part(c.g()), part(c.b()));
        let (x, y, z) = (0.4124 * r + 0.3576 * g + 0.1805 * b, 0.2126 * r + 0.7152 * g + 0.0722 * b, 0.0193 * r + 0.1192 * g + 0.9505 * b);
        let f = |t: f32| if t > 0.008856 { t.cbrt() } else { 7.787 * t + 16.0 / 116.0 };
        let (fx, fy, fz) = (f(x / 0.95047), f(y), f(z / 1.08883));
        let sum = x + 15.0 * y + 3.0 * z;
        (116.0 * fy - 16.0, (500.0 * (fx - fy)).hypot(200.0 * (fy - fz)), [4.0 * x / sum, 9.0 * y / sum])
    }

    #[test]
    fn colours_are_as_strong_as_what_they_say() {
        for (name, l) in [("light", &LIGHT), ("dark", &DARK)] {
            let strength = |c: Color32| seen(c).1;
            for (what, c) in [("page", l.page), ("side", l.side), ("fill", l.fill), ("hover", l.hover), ("card", l.card), ("line", l.line), ("text", l.text), ("soft", l.soft), ("faint", l.faint)] {
                assert!(strength(c) < 5.0, "{name}: {what} is always there, so it has no colour: {:.0}", strength(c));
            }
            for (what, c) in [("selection", l.selection), ("hit", l.hit), ("added", l.added), ("removed", l.removed)] {
                assert!(strength(c) < 25.0, "{name}: {what} lies behind text: {:.0}", strength(c));
            }
            let code = [l.code.string, l.code.number, l.code.function, l.code.kind];
            for c in code {
                let (light, strong) = (seen(c).0 - seen(code[0]).0, strength(c));
                assert!((28.0..48.0).contains(&strong) && light.abs() < 6.0, "{name}: no part of code is louder than another: {c:?} {strong:.0} {light:.0}");
            }
            // Work in progress is the most usual thing there is.
            assert!(strength(l.working) < strength(l.spark) && strength(l.working) <= strength(l.danger) + 10.0, "{name}");
            assert!(strength(l.danger) < 65.0 && strength(l.spark) < 75.0, "{name}");
        }
    }

    #[test]
    fn neighbours_do_not_clash_and_nothing_glows() {
        for (name, l) in [("light", &LIGHT), ("dark", &DARK)] {
            let apart = |a: Color32, b: Color32| {
                let ([a, b], [c, d]) = (seen(a).2, seen(b).2);
                (a - c).hypot(b - d)
            };
            assert!(apart(l.added, l.removed) < 0.075, "{name}: {:.3}", apart(l.added, l.removed));
            // Signs, borders and line numbers can be made out, although they stay behind.
            assert!(contrast(l.faint, l.page) >= 3.0 && contrast(l.faint, l.side) >= 3.0, "{name}");
        }
        assert!((11.0..13.5).contains(&contrast(DARK.text, DARK.page)), "{}", contrast(DARK.text, DARK.page));
    }

    #[test]
    fn heavier_code_keeps_its_columns() {
        let ctx = Context::default();
        install(&ctx, Appearance::Light);
        let mut output = ctx.run_ui(Default::default(), |ui| {
            let width = |font: FontId| ui.painter().layout_no_wrap("mmii||00".into(), font, Color32::BLACK).size().x;
            assert_eq!(width(code(14.0)), width(code_strong(14.0)));
        });
        output.textures_delta.clear();
    }
}
