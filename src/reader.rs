//! What is known about the Markdown files that are open: their parts, their pictures, and what happens when somebody clicks on them.

use std::collections::HashMap;
use std::io::Cursor;
use std::sync::Arc;

use eframe::egui::{ColorImage, Context, OpenUrl, TextureHandle, Ui};
use image::{ImageDecoder, ImageReader, metadata::Orientation};

use crate::app::{App, Event};
use crate::chunks::is_report;
use crate::document::{Document, ending, file_name};
use crate::editing;
use crate::editor;
use crate::machine::{Machine, Stamp};
use crate::markdown::{self, Block, Placed, Taste};
use crate::reader_view::{self, Click, Heights, Set};
use crate::theme;

/// Pictures with more points than this stay closed, whatever their file says.
const POINTS: u64 = 60_000_000;
const BYTES: usize = 40 << 20;

/// A picture on a page.
pub enum Picture {
    Coming,
    Here(TextureHandle, Option<Stamp>),
    /// Why it cannot be seen.
    Not(String),
}

/// A file that is open to be read. It can be on show twice, so whatever is about a view is there twice.
#[derive(Default)]
pub struct Shown {
    made: Option<(u64, Taste)>,
    pub blocks: Vec<Placed>,
    pub prints: Vec<u64>,
    pub heights: [Heights; 2],
    /// By their addresses on the page.
    pub pictures: HashMap<String, Picture>,
    /// Look for all of them again.
    again: bool,
    /// The block to go to, and whether to stay if it can be seen.
    pub goal: [Option<(usize, bool)>; 2],
    /// Where somebody went, until they move on. Pictures that arrive above it would push it away.
    pub held: [Option<(usize, bool)>; 2],
    /// The part that a link from another page led to.
    part: Option<String>,
    /// The block that was written in last, while the other view is for writing.
    pub followed: Option<usize>,
    pub offset: [f32; 2],
    /// Where the page is gliding to after a key, so that two quick ones go twice as far.
    pub glide: [Option<f32>; 2],
}

impl Shown {
    /// The block with the cursor.
    pub fn block_of(&self, doc: &Document) -> usize {
        markdown::block_at(&self.blocks, editing::byte_of(&doc.text, doc.cursor.start))
    }

    /// What a search or another command has selected: the block it is in, its words, and which of their places there.
    pub fn chosen(&self, doc: &Document) -> Option<(usize, String, usize)> {
        if doc.cursor.is_empty() {
            return None;
        }
        let (from, to) = (editing::byte_of(&doc.text, doc.cursor.start), editing::byte_of(&doc.text, doc.cursor.end));
        let words = doc.text.get(from..to).filter(|w| w.len() <= 1000 && !w.contains('\n'))?;
        let block = markdown::block_at(&self.blocks, from);
        let start = self.blocks.get(block)?.at.start.min(from);
        Some((block, words.to_owned(), doc.text[start..from].matches(words).count()))
    }

    fn block_named(&self, name: &str) -> Option<usize> {
        self.blocks.iter().position(|b| b.name.as_deref() == Some(name)).or_else(|| {
            let name = name.to_lowercase();
            self.blocks.iter().position(|b| b.name.as_ref().is_some_and(|n| n.to_lowercase() == name))
        })
    }
}

/// Draws a picture of a file, or says where it is.
pub fn hang(ui: &mut Ui, set: &Set, pictures: &HashMap<String, Picture>, picture: (&str, &str, Option<&str>), width: f32, clicks: &mut Vec<Click>) {
    let (file, about, link) = picture;
    let words = if about.is_empty() { file_name(file) } else { about };
    let link = link.map(str::to_owned);
    match pictures.get(file) {
        Some(Picture::Here(texture, _)) => _ = reader_view::picture(ui, set.look, texture, picture, width, clicks),
        Some(Picture::Not(why)) => reader_view::no_picture(ui, set, format!("Picture: {words} ({why})"), link, clicks),
        Some(Picture::Coming) => reader_view::no_picture(ui, set, format!("Picture: {words}"), link, clicks),
        // Nothing is loaded from elsewhere just because a page is on show.
        None => reader_view::no_picture(ui, set, format!("Picture elsewhere: {words}"), link.or_else(|| markdown::is_web(file).then(|| file.to_owned())), clicks),
    }
}

/// Whether a file with this name is a picture that can be seen here.
pub fn is_picture(path: &str) -> bool {
    matches!(ending(path).as_str(), "png" | "jpg" | "jpeg" | "gif" | "webp")
}

/// A picture from the bytes of its file. Of one that moves, this is the start.
pub fn decode(bytes: &[u8]) -> Result<ColorImage, String> {
    let unreadable = |_| "it cannot be read".to_owned();
    if bytes.len() > BYTES {
        return Err("it is too large".into());
    }
    let reader = || ImageReader::new(Cursor::new(bytes)).with_guessed_format().map_err(|e| e.to_string());
    if bytes.starts_with(b"\x89PNG") {
        // Its size comes first, before anything that takes memory.
        let number = |at: usize| bytes.get(at..at + 4).map_or(0, |b| u64::from(u32::from_be_bytes([b[0], b[1], b[2], b[3]])));
        if number(16) * number(20) > POINTS {
            return Err("it is too large".into());
        }
        return crate::session::decode(bytes).map_err(|_| "it cannot be read".into());
    }
    if reader()?.format().is_none() {
        // A drawing is a text with instructions, which only browsers and a few others follow.
        let is_drawing = bytes.trim_ascii_start().starts_with(b"<");
        return Err(if is_drawing { "it can only be seen outside of Chevron" } else { "it is not a picture that Chevron can read" }.into());
    }
    let mut decoder = reader()?.into_decoder().map_err(unreadable)?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > POINTS {
        return Err("it is too large".into());
    }
    // Phones say which side is up, and leave the turning to others.
    let turn = decoder.orientation().unwrap_or(Orientation::NoTransforms);
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(unreadable)?;
    image.apply_orientation(turn);
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    let white = |part: u8, opacity: u8| ((u32::from(part) * u32::from(opacity) + 255 * (255 - u32::from(opacity)) + 127) / 255) as u8;
    let rgb: Vec<u8> = image.pixels().flat_map(|p| [white(p[0], p[3]), white(p[1], p[3]), white(p[2], p[3])]).collect();
    Ok(ColorImage::from_rgb(size, &rgb))
}

/// The file that an address on a page means. Nothing that starts at a drive or at another computer, because a page can come from anybody.
/// An address that starts with `/` counts from the top of the project.
pub fn file_at(machine: &Machine, page: &str, root: Option<&str>, to: &str) -> Option<String> {
    let to = to.split(['#', '?']).next().unwrap_or_default().replace('\\', "/");
    let to = markdown::decoded(&to).replace('\\', "/");
    if to.is_empty() || to.contains(':') || to.starts_with("//") {
        return None;
    }
    let above = |folder: &str| folder.trim_end_matches(['/', '\\']).rfind(['/', '\\']).filter(|at| *at > 0).map(|at| folder[..at].to_owned());
    let mut folder = if to.starts_with('/') { root?.to_owned() } else { above(page)? };
    for part in to.split('/') {
        match part {
            "" | "." => {}
            ".." => folder = above(&folder)?,
            part => folder = machine.join(&folder, part),
        }
    }
    Some(folder)
}

impl App {
    /// How a file is taken apart.
    fn taste(&self, doc: &Document) -> Taste {
        let is_note = doc.machine.is_local() && doc.path.as_ref().zip(self.settings.notes.as_ref()).is_some_and(|(path, notes)| Machine::Local.relative(notes, path).is_some());
        Taste { tags: is_note, report: is_report(&doc.extension()), lines: false }
    }

    /// The top of the project that a file belongs to, if that is the open one.
    fn root_of(&self, doc: &Document) -> Option<String> {
        let place = self.workspace.as_ref().filter(|w| w.machine.same(&doc.machine))?;
        place.machine.relative(&place.root, doc.path.as_deref()?).map(|_| place.root.clone())
    }

    /// Take a file apart again if it has changed, and send for its pictures.
    pub fn bring_up_to_date(&mut self, ctx: &Context, id: u64, shown: &mut Shown) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        let taste = self.taste(doc);
        if shown.made != Some((doc.version, taste)) {
            shown.blocks = markdown::read_as(&doc.text, taste);
            shown.prints = reader_view::prints(&shown.blocks);
            shown.made = Some((doc.version, taste));
        }
        if let Some(block) = shown.part.take().and_then(|part| shown.block_named(&part)) {
            shown.goal[usize::from(doc.second)] = Some((block, false));
        }
        let files = shown.blocks.iter().filter_map(|b| if let Block::Picture { file, .. } = &b.block { Some(file) } else { None });
        let files: Vec<String> = files.filter(|f| !markdown::is_web(f) && (shown.again || !shown.pictures.contains_key(*f))).cloned().collect();
        shown.again = false;
        let Some(path) = doc.path.clone() else {
            // Without a place of its own, a page has nothing beside it.
            shown.pictures.extend(files.into_iter().map(|f| (f, Picture::Not("save the page first".into()))));
            return;
        };
        let root = self.root_of(doc);
        let mut wanted = Vec::new();
        for file in files {
            let place = file_at(&doc.machine, &path, root.as_deref(), &file);
            // A project shows what is in it, and nothing around it.
            match place.filter(|p| root.as_ref().is_none_or(|r| doc.machine.relative(r, p).is_some())) {
                Some(place) => {
                    let known = if let Some(Picture::Here(_, stamp)) = shown.pictures.get(&file) { stamp.clone() } else { None };
                    if known.is_none() {
                        shown.pictures.insert(file.clone(), Picture::Coming);
                    }
                    wanted.push((file, place, known));
                }
                None => _ = shown.pictures.insert(file, Picture::Not("it is not in this project".into())),
            }
        }
        if wanted.is_empty() {
            return;
        }
        let (machine, post) = (doc.machine.clone(), self.posting(ctx));
        std::thread::spawn(move || {
            for (file, place, known) in wanted {
                if known.is_some() && machine.stamp(&place) == known {
                    continue;
                }
                let result = machine.read(&place).map_err(|_| "it is not there".to_owned()).and_then(|(bytes, stamp)| Ok((Arc::new(decode(&bytes)?), stamp)));
                if !post(Event::Hung { doc: id, file, result }) {
                    return;
                }
            }
        });
    }

    pub fn finish_hanging(&mut self, ctx: &Context, id: u64, file: String, result: Result<(Arc<ColorImage>, Stamp), String>) {
        let Some(shown) = self.shown.get_mut(&id) else { return };
        let picture = match result {
            Ok((image, stamp)) => Picture::Here(theme::texture(ctx, &file, image), Some(stamp)),
            Err(why) => Picture::Not(why),
        };
        shown.pictures.insert(file, picture);
        for view in 0..2 {
            shown.heights[view].forget();
            shown.goal[view] = shown.goal[view].or(shown.held[view]);
        }
    }

    /// Another program may have changed them while the window was in the background.
    pub fn look_at_pictures(&mut self) {
        for (id, shown) in &mut self.shown {
            // Asking a server for each of them takes too long for something that nobody asked for.
            shown.again = self.docs.iter().any(|d| d.id == *id && d.machine.is_local());
        }
    }

    // ---- Reading and writing

    /// How a file begins: most Markdown is opened to read it, and an empty page to write on it.
    pub fn begin_page(&mut self, doc: &mut Document) {
        let write = self.write_next.take().is_some_and(|path| doc.path.as_ref() == Some(&path));
        let markdown = matches!(doc.extension().as_str(), "md" | "markdown");
        let reads = self.settings.read_first && markdown && !write && !doc.dirty && editor::is_prose(doc) && !doc.text.trim().is_empty();
        doc.reading = [reads; 2];
    }

    /// Open a file to change it, although others like it are opened to read them.
    pub fn open_to_write(&mut self, ctx: &Context, machine: Machine, path: String) {
        match self.showing(&machine, &path) {
            Some(id) => {
                self.show(id);
                self.set_reading(id, false);
            }
            None => {
                self.write_next = Some(path.clone());
                self.go_where(ctx, &machine, &path);
                self.read(ctx, machine, path, crate::app::Purpose::Open);
            }
        }
    }

    /// Show the active view of a file as a finished page, or as text.
    pub fn set_reading(&mut self, id: u64, reading: bool) {
        let Some(doc) = self.doc(id) else { return };
        doc.reading[usize::from(doc.second)] = reading;
        // The other one shows the same place.
        doc.jump = Some(doc.cursor.clone());
        doc.focus = true;
    }

    pub fn read_or_write(&mut self, ctx: &Context) {
        if !self.page_shown() {
            return self.tell(ctx, "Open a Markdown file first");
        }
        match self.active_doc().filter(|d| editor::is_prose(d)).map(|d| (d.id, d.is_read())) {
            Some((id, reading)) => self.set_reading(id, !reading),
            None => self.tell(ctx, "Only Markdown files, reports and notebooks can be read as a finished page"),
        }
    }

    pub fn toggle_reading_first(&mut self, ctx: &Context) {
        self.settings.read_first ^= true;
        self.tell(ctx, if self.settings.read_first { "Markdown files open as finished pages" } else { "Markdown files open as text to write in" });
        self.save_settings(ctx);
    }

    // ---- What a click on a page does

    /// Follow a link: to a note, to a place on this page, to another file, or in the browser.
    pub fn follow_link(&mut self, ctx: &Context, id: u64, view: usize, to: &str, note: bool) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        if !note && markdown::is_web(to) {
            return ctx.open_url(OpenUrl::new_tab(to.trim()));
        }
        let (page, at, machine, root) = (doc.path.clone(), doc.cursor.start, doc.machine.clone(), self.root_of(doc));
        if note {
            self.follow(ctx, to);
        } else if let Some(part) = to.strip_prefix('#') {
            let part = markdown::decoded(part);
            let Some(shown) = self.shown.get_mut(&id) else { return };
            match shown.block_named(&part) {
                Some(block) => shown.goal[view] = Some((block, false)),
                None => return self.tell(ctx, format!("There is no place called “{part}” on this page")),
            }
        } else {
            let Some(page) = &page else { return self.tell(ctx, "Save the page first. Its links start from where it is.") };
            match file_at(&machine, page, root.as_deref(), to) {
                Some(path) => self.open_part(ctx, machine.clone(), path, markdown::part_of(to)),
                None => return self.tell(ctx, "Chevron opens web pages, and files that are near this one. This link leads somewhere else."),
            }
        }
        // The way back starts in the project that the link leads to.
        if let Some(page) = page.filter(|_| machine.is_local()) {
            self.leave_trail(page, at);
        }
    }

    /// Follow a link of a file on this computer that is not open, such as one in the preview.
    pub fn follow_from(&mut self, ctx: &Context, page: &str, to: &str, note: bool) {
        if note {
            return self.follow(ctx, to);
        }
        if markdown::is_web(to) {
            return ctx.open_url(OpenUrl::new_tab(to.trim()));
        }
        let path = if to.starts_with('#') { Some(page.to_owned()) } else { file_at(&Machine::Local, page, None, to) };
        match path {
            Some(path) => self.open_part(ctx, Machine::Local, path, markdown::part_of(to)),
            None => self.tell(ctx, "Chevron opens web pages, and files that are near this one. This link leads somewhere else."),
        }
    }

    /// Follow a link in what an agent said. Its files belong to the project, whether it wrote down all of their path or not.
    pub fn follow_answer(&mut self, ctx: &Context, to: &str, note: bool) {
        if note {
            return self.follow(ctx, to);
        }
        if markdown::is_web(to) {
            return ctx.open_url(OpenUrl::new_tab(to.trim()));
        }
        let Some((machine, root)) = self.workspace.as_ref().map(|w| (w.machine.clone(), w.root.clone())) else { return };
        // An agent may also say where in the file, as in "plot.R:12".
        let (to, line) = match to.rsplit_once(':') {
            Some((file, line)) if !file.is_empty() && !line.is_empty() && line.bytes().all(|b| b.is_ascii_digit()) => (file, Some(format!("L{line}"))),
            _ => (to, None),
        };
        let whole = markdown::decoded(to.split('#').next().unwrap_or_default());
        let whole = if machine.is_local() && cfg!(windows) { whole.replace('/', "\\") } else { whole };
        let inside = machine.relative(&root, &whole).filter(|p| !p.split('/').any(|part| part == ".."));
        let place = inside.map(|p| p.split('/').fold(root.clone(), |all, part| machine.join(&all, part)));
        let place = place.or_else(|| file_at(&machine, &machine.join(&root, "answer"), Some(&root), to));
        match place.filter(|p| machine.relative(&root, p).is_some()) {
            Some(path) => self.open_part(ctx, machine, path, line.as_deref().or(markdown::part_of(to))),
            None => self.tell(ctx, "This link leads out of the project"),
        }
    }

    /// Open a file at a heading, or at a line such as `L12`.
    pub fn open_part(&mut self, ctx: &Context, machine: Machine, path: String, part: Option<&str>) {
        let line = part.and_then(|p| p.strip_prefix('L')).and_then(|n| n.split(['-', 'C']).next()?.parse::<usize>().ok()).filter(|n| *n > 0);
        if let Some(line) = line {
            return self.open_there(ctx, machine, path, line - 1, 0..0);
        }
        if let Some(part) = part.filter(|_| matches!(ending(&path).as_str(), "md" | "markdown" | "qmd" | "rmd")) {
            self.part_next = Some((path.clone(), markdown::decoded(part)));
        }
        self.open_on(ctx, machine, path);
        self.go_to_part();
    }

    /// Once the file is there, go to the part of it that a link meant.
    pub fn go_to_part(&mut self) {
        let Some((path, part)) = self.part_next.take() else { return };
        match self.active_doc().filter(|d| d.path.as_ref() == Some(&path)).map(|d| d.id) {
            Some(id) => self.shown.entry(id).or_default().part = Some(part),
            None => self.part_next = Some((path, part)),
        }
    }

    /// Tick something off, or take that back. It is a change like any other, so it has to be saved.
    pub fn tick_off(&mut self, ctx: &Context, id: u64, at: usize, done: bool) {
        let Some(doc) = self.doc(id) else { return };
        // The page may have changed since it was drawn.
        if !matches!(doc.text.get(at..at + 3), Some("[ ]" | "[x]" | "[X]")) {
            return;
        }
        let mut text = doc.text.clone();
        text.replace_range(at..at + 3, if done { "[x]" } else { "[ ]" });
        let cursor = text[..at].chars().count();
        editor::change(ctx, doc, text, cursor..cursor);
    }

    /// Show a picture of a page as large as it is.
    pub fn show_larger(&mut self, ctx: &Context, id: u64, file: &str) {
        let Some(doc) = self.docs.iter().find(|d| d.id == id) else { return };
        let (machine, root) = (doc.machine.clone(), self.root_of(doc));
        let Some(path) = doc.path.as_deref().and_then(|page| file_at(&machine, page, root.as_deref(), file)) else { return };
        self.job(ctx, move || Event::Picture { result: machine.read(&path).and_then(|(bytes, _)| decode(&bytes)), path });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn addresses_lead_to_files_near_the_page() {
        let at = |page: &str, to: &str| file_at(&Machine::Local, page, Some(if page.contains('\\') { "C:\\p" } else { "/p" }), to).map(|p| p.replace('\\', "/"));
        assert_eq!(at("/p/docs/a.md", "images/b%20c.png#x").as_deref(), Some("/p/docs/images/b c.png"));
        assert_eq!(at("C:\\p\\docs\\a.md", "..\\b.md").as_deref(), Some("C:/p/b.md"));
        assert_eq!(at("/p/docs/a.md", "/b.md").as_deref(), Some("/p/b.md"));
        for elsewhere in ["", "#a", "C:/x.png", "C:\\x.png", "//server/x.png", "\\\\server\\x.png", "%5C%5Cserver%5Cx.png", "file:///x", "https://a.b/c.png", "javascript:x", "../../../../x"] {
            assert_eq!(at("/p/docs/a.md", elsewhere), None, "{elsewhere}");
        }
    }

    #[test]
    fn pictures_of_many_kinds_can_be_seen() {
        use image::{DynamicImage, ImageFormat, Rgba, RgbaImage};
        let source = DynamicImage::from(RgbaImage::from_pixel(16, 8, Rgba([200, 40, 40, 255])));
        for format in [ImageFormat::Png, ImageFormat::Jpeg, ImageFormat::Gif, ImageFormat::WebP] {
            let mut bytes = Cursor::new(Vec::new());
            let plain = if format == ImageFormat::Jpeg { DynamicImage::from(source.to_rgb8()) } else { source.clone() };
            plain.write_to(&mut bytes, format).unwrap();
            let image = decode(bytes.get_ref()).unwrap_or_else(|e| panic!("{format:?}: {e}"));
            assert_eq!(image.resolution(), [16, 8]);
            assert!(image.pixels()[0].r() > 180 && image.pixels()[0].g() < 70, "{format:?}: {:?}", image.pixels()[0]);
            assert!(decode(&bytes.get_ref()[..20]).is_err(), "{format:?} cut short");
        }
        assert!(decode(b"<svg></svg>").unwrap_err().contains("outside of Chevron"));
        // The file is small, but the picture would fill the memory.
        let mut huge = Vec::new();
        let encoder = png::Encoder::new(&mut huge, 60_000, 60_000);
        drop(encoder.write_header().unwrap());
        assert_eq!(decode(&huge).unwrap_err(), "it is too large");
    }
}
