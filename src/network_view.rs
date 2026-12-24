//! Clusters of projects on the page of Memory Alpha, and what the whole network looks like.

use eframe::egui::{Align2, Label, Rect, RichText, Sense, Ui, pos2, vec2};

use crate::memory_view::{Dots, dots, plural};
use crate::network::{Cluster, LEAST, Network, RANDOM, Verdict, World};
use crate::theme::{self, Look};
use crate::view::Action;

const GAP: f32 = 12.0;

pub fn clusters(ui: &mut Ui, look: &Look, network: &Network, current: Option<&str>, actions: &mut Vec<Action>) {
    let (area, tiles) = tiles(ui, &network.clusters);
    let count = network.stars.len();
    let mut at = vec![area.min; count];
    let mut bounds = vec![area; count];
    let mut home = vec![usize::MAX; count];
    let mut taken = Vec::new();
    let mut titles = Vec::new();
    for (n, (cluster, tile)) in network.clusters.iter().zip(&tiles).enumerate() {
        ui.painter().rect_filled(*tile, 14.0, look.side);
        let number = theme::set(ui.painter(), &plural(cluster.members.len(), "project"), theme::body(12.0), look.soft, 90.0);
        let right = tile.right() - 16.0 - number.size().x;
        let title = theme::set(ui.painter(), &title(network, cluster), theme::strong(14.5), look.text, right - tile.left() - 26.0);
        titles.push((pos2(right, tile.top() + 24.0 - number.size().y / 2.0), number));
        titles.push((pos2(tile.left() + 16.0, tile.top() + 23.0 - title.size().y / 2.0), title));
        taken.push(Rect::from_min_max(tile.min, pos2(tile.right(), tile.top() + 38.0)));
        let inner = Rect::from_min_max(tile.min + vec2(54.0, 62.0), tile.max - vec2(54.0, 40.0));
        // A few dots in a wide tile stay close together.
        let inner = inner.shrink2(vec2(((inner.width() - 170.0 * cluster.members.len() as f32) / 2.0).max(0.0), 0.0));
        for i in &cluster.members {
            at[*i] = inner.center() + network.stars[*i].at * inner.size().max(vec2(10.0, 10.0)) / 2.0;
            bounds[*i] = tile.shrink(6.0);
            home[*i] = n;
        }
    }
    let shown: Vec<bool> = home.iter().map(|h| *h != usize::MAX).collect();
    let lines = network.ties.iter().map(|(a, b, _)| (*a, *b, home[*a] != home[*b])).collect();
    dots(ui, look, Dots { stars: &network.stars, shown, at, bounds, lines, taken, behind: look.side }, current, actions);
    // On top of any line that crosses them.
    for (at, text) in titles {
        ui.painter().rect_filled(Rect::from_min_size(at, text.size()).expand2(vec2(4.0, 1.0)), 3.0, look.side);
        ui.painter().galley(at, text, look.text);
    }

    let names = |all: &[usize]| all.iter().map(|i| network.stars[*i].name.as_str()).collect::<Vec<_>>().join(", ");
    ui.add_space(14.0);
    if !network.between.is_empty() {
        fact(ui, look, "Between clusters", &names(&network.between), "Most ways from one cluster to another lead through these projects");
    }
    if !network.alone.is_empty() {
        fact(ui, look, "On their own", &names(&network.alone), "These projects have too little in common with any other");
    }
    ui.add_space(18.0);
    world(ui, look, &network.world);
}

fn title(network: &Network, cluster: &Cluster) -> String {
    if cluster.about.is_empty() {
        return format!("Around {}", network.stars[cluster.members[0]].name);
    }
    let words = cluster.about.join(", ");
    let mut letters = words.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

/// A tile for each cluster, in rows that fill the width.
fn tiles(ui: &mut Ui, clusters: &[Cluster]) -> (Rect, Vec<Rect>) {
    let width = ui.available_width();
    let mut rows: Vec<Vec<(f32, usize)>> = Vec::new();
    let mut used = f32::MAX;
    for cluster in clusters {
        let count = cluster.members.len();
        let wanted = (120.0 + 62.0 * count as f32).clamp(220.0, 620.0).min(width);
        if used + GAP + wanted > width {
            rows.push(Vec::new());
            used = -GAP;
        }
        used += GAP + wanted;
        rows.last_mut().expect("there is a row").push((wanted, count));
    }
    let height = |row: &[(f32, usize)]| 130.0 + 20.0 * row.iter().map(|r| r.1).max().unwrap_or(0).min(12) as f32;
    let total: f32 = rows.iter().map(|r| height(r) + GAP).sum::<f32>() - GAP;
    let (area, _) = ui.allocate_exact_size(vec2(width, total.max(0.0)), Sense::hover());
    let mut out = Vec::new();
    let mut top = area.top();
    for row in &rows {
        let stretch = (width - GAP * (row.len() - 1) as f32) / row.iter().map(|r| r.0).sum::<f32>();
        let mut left = area.left();
        for (wanted, _) in row {
            out.push(Rect::from_min_size(pos2(left, top), vec2(wanted * stretch, height(row))));
            left += wanted * stretch + GAP;
        }
        top += height(row) + GAP;
    }
    (area, out)
}

fn fact(ui: &mut Ui, look: &Look, name: &str, text: &str, more: &str) {
    ui.horizontal_top(|ui| {
        let (rect, _) = ui.allocate_exact_size(vec2(140.0, 22.0), Sense::hover());
        theme::write(ui.painter(), rect.left_center(), name, theme::strong(13.0), look.text, 134.0);
        ui.add(Label::new(RichText::new(text).font(theme::body(13.0)).color(look.soft).line_height(Some(22.0))).wrap()).on_hover_text(more);
    });
}

/// Whether it is a small world, in one sentence, and the numbers behind that.
fn world(ui: &mut Ui, look: &Look, world: &World) {
    let verdict = world.verdict();
    let sentence = match verdict {
        Verdict::TooFew => {
            let text = format!("Whether your projects form a small world can be told from {LEAST} connected ones on. So far {} are connected.", world.projects);
            ui.add(Label::new(RichText::new(text).font(theme::body(13.0)).color(look.soft)).wrap());
            return;
        }
        Verdict::SmallWorld => "Your projects form a small world: close clusters, and short ways between them.",
        Verdict::Spread => "Your projects form clusters, but the ways between them are long.",
        Verdict::Chance => "Your projects are no more clustered than chance would make them.",
    };
    ui.add(Label::new(RichText::new(sentence).font(theme::prose(21.0)).line_height(Some(30.0))).wrap());
    ui.add_space(14.0);
    let figures = [
        (format!("{:.2}", world.clustering), "Clustering", format!("{:.2} by chance", world.random_clustering)),
        (format!("{:.1}", world.steps), "Steps between projects", format!("{:.1} by chance", world.random_steps)),
        (format!("{:.1}", world.index()), "Small-world index", "Above 1 suggests one".to_owned()),
    ];
    let (area, response) = ui.allocate_exact_size(vec2(ui.available_width(), 74.0), Sense::hover());
    let width = area.width() / figures.len() as f32;
    for (i, (value, name, compared)) in figures.iter().enumerate() {
        let left = area.left() + width * i as f32;
        let p = ui.painter();
        let value = theme::set(p, value, theme::title(30.0), look.text, width - 12.0);
        p.galley(Align2::LEFT_CENTER.anchor_size(pos2(left, area.top() + 16.0), value.size()).min, value, look.text);
        theme::write(p, pos2(left, area.top() + 45.0), name, theme::strong(12.5), look.text, width - 12.0);
        theme::write(p, pos2(left, area.top() + 63.0), compared, theme::body(12.5), look.soft, width - 12.0);
    }
    let all = figures.iter().map(|(value, name, compared)| format!("{name} {value}, {compared}")).collect::<Vec<_>>().join(". ");
    response.widget_info(|| eframe::egui::WidgetInfo::labeled(eframe::egui::Role::Label, true, &all));
    ui.add_space(12.0);
    let as_clustered = match world.as_clustered {
        0 => "None of them was".to_owned(),
        1 => "One of them was".to_owned(),
        n => format!("{n} of them were"),
    };
    let text = format!(
        "Measured on {} connected projects, and compared with {RANDOM} random networks in which each project keeps its number of ties. {as_clustered} as clustered. Ties by resemblance favour clusters, so take this as a description, not as proof.",
        world.projects,
    );
    ui.add(Label::new(RichText::new(text).font(theme::body(12.5)).color(look.soft).line_height(Some(19.0))).wrap());
}
