//! Which projects belong together, and whether all of them form a small world.
//!
//! Projects are tied when they are about the same things, or when a note links to both. Clusters are found with
//! the Louvain method. The small world is judged the way Watts and Strogatz described it: much more clustered than
//! random networks with the same ties for each project, and yet hardly more steps from one project to another.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::memory::{Index, Kind, Place, Star, Target, is_common, seed, settle, spelled};

/// The most projects to look at.
const MOST: usize = 150;
/// Each project is tied to the few it resembles most.
const NEIGHBOURS: usize = 3;
/// The least resemblance that counts, from 0 to 1.
const ALIKE: f32 = 0.1;
/// What a note that links to both projects adds.
const BY_A_NOTE: f32 = 0.3;
/// Below this number of connected projects, the measures say nothing.
pub const LEAST: usize = 12;
/// How many random networks to compare with.
pub const RANDOM: usize = 100;

type Tie = (usize, usize, f32);

#[derive(Default)]
pub struct Network {
    /// The projects. Their places are relative to their cluster, from -1 to 1.
    pub stars: Vec<Star>,
    pub ties: Vec<Tie>,
    /// The largest first.
    pub clusters: Vec<Cluster>,
    /// Projects without any tie.
    pub alone: Vec<usize>,
    /// Projects through which most ways from one cluster to another lead.
    pub between: Vec<usize>,
    pub world: World,
}

pub struct Cluster {
    /// The words that hold it together.
    pub about: Vec<String>,
    pub members: Vec<usize>,
}

/// Measures of the largest connected part.
#[derive(Default, Clone, Debug)]
pub struct World {
    pub projects: usize,
    /// How often two neighbours of a project are neighbours too, from 0 to 1.
    pub clustering: f32,
    /// Steps between two projects, on average.
    pub steps: f32,
    pub random_clustering: f32,
    pub random_steps: f32,
    /// How many of the random networks were at least as clustered.
    pub as_clustered: usize,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Verdict {
    TooFew,
    SmallWorld,
    /// Clustered, but it takes many steps to get around.
    Spread,
    /// No more clustered than random networks.
    Chance,
}

impl World {
    /// Clustering and steps in one number, each compared with random networks. Above 1 suggests a small world.
    pub fn index(&self) -> f32 {
        (self.clustering / self.random_clustering.max(0.001)) / (self.steps / self.random_steps.max(0.001)).max(0.001)
    }

    pub fn verdict(&self) -> Verdict {
        if self.projects < LEAST {
            Verdict::TooFew
        } else if self.as_clustered * 20 >= RANDOM || self.index() <= 1.0 {
            Verdict::Chance
        } else if self.steps > self.random_steps * 2.0 {
            Verdict::Spread
        } else {
            Verdict::SmallWorld
        }
    }

    fn new(count: usize, ties: &[Tie]) -> Self {
        let near = neighbours(count, ties);
        let part = largest_part(&near);
        let place: HashMap<usize, usize> = part.iter().enumerate().map(|(i, n)| (*n, i)).collect();
        let ties: Vec<(usize, usize)> = ties.iter().filter_map(|(a, b, _)| Some((*place.get(a)?, *place.get(b)?))).collect();
        let near = neighbours_of(part.len(), &ties);
        let mut world = Self { projects: part.len(), clustering: clustering(&near), steps: steps(&near), ..Default::default() };
        if part.len() < LEAST {
            return world;
        }
        let mut random = Random(7);
        for _ in 0..RANDOM {
            let near = neighbours_of(part.len(), &shuffled_ties(part.len(), &ties, &mut random));
            let clustering = clustering(&near);
            world.random_clustering += clustering / RANDOM as f32;
            world.random_steps += steps(&near) / RANDOM as f32;
            world.as_clustered += usize::from(clustering >= world.clustering - 1e-6);
        }
        world
    }
}

impl Network {
    pub fn new(index: &Index) -> Self {
        let places: Vec<&Place> = index.places.iter().map(|p| &**p).filter(|p| !p.notes && !p.missing).take(MOST).collect();
        let subjects = subjects(&places);
        let ties = ties(index, &places, &subjects);
        let group = communities(places.len(), &ties);
        let tied: HashSet<usize> = ties.iter().flat_map(|(a, b, _)| [*a, *b]).collect();

        let mut members: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
        tied.iter().for_each(|i| members.entry(group[*i]).or_default().push(*i));
        let mut members: Vec<Vec<usize>> = members.into_values().collect();
        members.iter_mut().for_each(|m| m.sort_unstable());
        members.sort_by_key(|m| (std::cmp::Reverse(m.len()), m[0]));

        let mut stars: Vec<Star> = places.iter().map(|p| Star { at: Default::default(), name: p.name.clone(), path: p.path.clone(), kind: Kind::Project, pages: p.pages.len() }).collect();
        for members in &members {
            let mut at: Vec<_> = (0..members.len()).map(seed).collect();
            let inside = |i: &usize| members.binary_search(i).ok();
            let lines: Vec<_> = ties.iter().filter_map(|(a, b, _)| Some((inside(a)?, inside(b)?))).collect();
            settle(&mut at, &lines);
            members.iter().zip(at).for_each(|(i, at)| stars[*i].at = at);
        }
        let across = |i: usize| ties.iter().any(|(a, b, _)| (*a == i || *b == i) && group[*a] != group[*b]);
        let passed = betweenness(&neighbours(places.len(), &ties));
        let mut between: Vec<usize> = (0..places.len()).filter(|i| across(*i)).collect();
        between.sort_by(|a, b| passed[*b].total_cmp(&passed[*a]).then(a.cmp(b)));
        between.truncate(3);
        Self {
            clusters: members.into_iter().map(|members| Cluster { about: about(&places, &subjects, &members), members }).collect(),
            alone: (0..places.len()).filter(|i| !tied.contains(i)).collect(),
            world: World::new(places.len(), &ties),
            between,
            stars,
            ties,
        }
    }
}

// ---- What projects are about

/// For each project its words, sorted by number, with how telling each is (tf-idf, scaled to length 1).
fn subjects(places: &[&Place]) -> Vec<Vec<(u32, f32)>> {
    let counts: Vec<BTreeMap<u32, u32>> = places
        .iter()
        .map(|place| {
            let mut all = BTreeMap::new();
            for (word, n) in place.pages.iter().flat_map(|p| p.words.iter()).filter(|(word, _)| !is_common(*word)) {
                *all.entry(*word).or_default() += *n as u32;
            }
            all
        })
        .collect();
    let mut with: HashMap<u32, f32> = HashMap::new();
    counts.iter().flat_map(|c| c.keys()).for_each(|word| *with.entry(*word).or_default() += 1.0);
    let scaled = |counts: BTreeMap<u32, u32>| {
        let mut out: Vec<(u32, f32)> = counts.into_iter().map(|(word, n)| (word, (1.0 + (n as f32).ln()) * ((places.len() + 1) as f32 / with[&word]).ln())).collect();
        let length = out.iter().map(|(_, v)| v * v).sum::<f32>().sqrt().max(f32::MIN_POSITIVE);
        out.iter_mut().for_each(|(_, v)| *v /= length);
        out
    };
    counts.into_iter().map(scaled).collect()
}

/// How alike two projects are, from 0 to 1.
fn alike(a: &[(u32, f32)], b: &[(u32, f32)]) -> f32 {
    let (mut i, mut j, mut sum) = (0, 0, 0.0);
    while i < a.len() && j < b.len() {
        match a[i].0.cmp(&b[j].0) {
            std::cmp::Ordering::Less => i += 1,
            std::cmp::Ordering::Greater => j += 1,
            std::cmp::Ordering::Equal => {
                sum += a[i].1 * b[j].1;
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    sum
}

fn ties(index: &Index, places: &[&Place], subjects: &[Vec<(u32, f32)>]) -> Vec<Tie> {
    let mut found: BTreeMap<(usize, usize), f32> = BTreeMap::new();
    let mut close: Vec<Vec<(f32, usize)>> = vec![Vec::new(); places.len()];
    for a in 0..places.len() {
        for b in 0..a {
            let alike = alike(&subjects[a], &subjects[b]);
            if alike >= ALIKE {
                close[a].push((alike, b));
                close[b].push((alike, a));
            }
        }
    }
    for (a, mut close) in close.into_iter().enumerate() {
        close.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
        found.extend(close.into_iter().take(NEIGHBOURS).map(|(alike, b)| ((a.min(b), a.max(b)), alike)));
    }
    for note in index.notes().iter().flat_map(|n| &n.pages) {
        let project = |link: &String| match index.follow(link)? {
            Target::Project(path) => places.iter().position(|p| p.path == path),
            Target::Note(_) => None,
        };
        let mut linked: Vec<usize> = note.links.iter().filter_map(project).collect();
        linked.sort_unstable();
        linked.dedup();
        for (i, a) in linked.iter().enumerate() {
            linked[i + 1..].iter().for_each(|b| *found.entry((*a, *b)).or_default() += BY_A_NOTE);
        }
    }
    found.into_iter().map(|((a, b), weight)| (a, b, weight)).collect()
}

/// Up to three words that most members share, and that others rarely use.
fn about(places: &[&Place], subjects: &[Vec<(u32, f32)>], members: &[usize]) -> Vec<String> {
    let mut shared: HashMap<u32, (usize, f32)> = HashMap::new();
    for (word, value) in members.iter().flat_map(|i| &subjects[*i]) {
        let entry = shared.entry(*word).or_default();
        *entry = (entry.0 + 1, entry.1 + value);
    }
    let most = members.len().div_ceil(2).max(2);
    let mut shared: Vec<(u32, f32)> = shared.into_iter().filter(|(_, (n, _))| *n >= most).map(|(word, (_, value))| (word, value)).collect();
    shared.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    let mut out: Vec<String> = Vec::new();
    for (word, _) in shared.into_iter().take(12) {
        let place = members.iter().map(|i| places[*i]).find_map(|p| Some((p, p.pages.iter().find(|page| page.words.binary_search_by_key(&word, |w| w.0).is_ok())?)));
        let name = place.and_then(|(place, page)| spelled(place, page, word));
        out.extend(name.filter(|n| n.chars().count() > 2 && n.chars().all(char::is_alphabetic)));
        if out.len() == 3 {
            break;
        }
    }
    out
}

// ---- Clusters

/// Random enough for this, and the same every time, so that nothing moves without a reason.
struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % limit.max(1) as u64) as usize
    }
}

/// The group of each project. The result depends a little on the order, so the best of several is taken.
fn communities(count: usize, ties: &[Tie]) -> Vec<usize> {
    let tries = (0..10).map(|n| louvain(count, ties, &mut Random(n)));
    let rated = tries.map(|group| (modularity(ties, &group), group));
    rated.reduce(|best, next| if next.0 > best.0 + 1e-9 { next } else { best }).map(|(_, group)| group).unwrap_or_default()
}

/// How much more ties there are inside the groups than chance would put there, from -0.5 to 1.
fn modularity(ties: &[Tie], group: &[usize]) -> f64 {
    let total: f64 = ties.iter().map(|t| t.2 as f64).sum::<f64>() * 2.0;
    let mut inside = 0.0;
    let mut sums: BTreeMap<usize, f64> = BTreeMap::new();
    for (a, b, weight) in ties {
        let weight = *weight as f64;
        inside += if group[*a] == group[*b] { weight * 2.0 } else { 0.0 };
        [a, b].into_iter().for_each(|i| *sums.entry(group[*i]).or_default() += weight);
    }
    if total == 0.0 { 0.0 } else { inside / total - sums.values().map(|s| (s / total).powi(2)).sum::<f64>() }
}

fn louvain(count: usize, ties: &[Tie], random: &mut Random) -> Vec<usize> {
    let mut group: Vec<usize> = (0..count).collect();
    // Ties between the groups so far, in both directions. Those inside a group count twice.
    let mut weights: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); count];
    for (a, b, weight) in ties {
        *weights[*a].entry(*b).or_default() += *weight as f64;
        *weights[*b].entry(*a).or_default() += *weight as f64;
    }
    loop {
        let degree: Vec<f64> = weights.iter().map(|w| w.values().sum()).collect();
        let total: f64 = degree.iter().sum();
        let mut home: Vec<usize> = (0..weights.len()).collect();
        let mut sums = degree.clone();
        let mut order = home.clone();
        (1..order.len()).rev().for_each(|i| order.swap(i, random.below(i + 1)));
        let mut moved = total > 0.0;
        let mut better = false;
        while moved {
            moved = false;
            for &i in &order {
                let mut near: BTreeMap<usize, f64> = BTreeMap::new();
                weights[i].iter().filter(|(j, _)| **j != i).for_each(|(j, w)| *near.entry(home[*j]).or_default() += w);
                sums[home[i]] -= degree[i];
                let gain = |g: usize| near.get(&g).copied().unwrap_or(0.0) - sums[g] * degree[i] / total;
                let best = near.keys().fold((home[i], gain(home[i])), |best, g| if gain(*g) > best.1 + 1e-10 { (*g, gain(*g)) } else { best }).0;
                sums[best] += degree[i];
                if best != home[i] {
                    home[i] = best;
                    (moved, better) = (true, true);
                }
            }
        }
        if !better {
            return group;
        }
        // Every group becomes a single point for the next round.
        let mut numbers: BTreeMap<usize, usize> = BTreeMap::new();
        for h in &mut home {
            let next = numbers.len();
            *h = *numbers.entry(*h).or_insert(next);
        }
        let mut joined = vec![BTreeMap::new(); numbers.len()];
        for (i, near) in weights.iter().enumerate() {
            near.iter().for_each(|(j, w)| *joined[home[i]].entry(home[*j]).or_default() += w);
        }
        group.iter_mut().for_each(|g| *g = home[*g]);
        weights = joined;
    }
}

// ---- The small world

fn neighbours(count: usize, ties: &[Tie]) -> Vec<Vec<usize>> {
    neighbours_of(count, &ties.iter().map(|(a, b, _)| (*a, *b)).collect::<Vec<_>>())
}

fn neighbours_of(count: usize, ties: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut near = vec![Vec::new(); count];
    for (a, b) in ties {
        near[*a].push(*b);
        near[*b].push(*a);
    }
    near.iter_mut().for_each(|n| n.sort_unstable());
    near
}

/// The average over all projects. One with fewer than two neighbours counts as 0.
fn clustering(near: &[Vec<usize>]) -> f32 {
    let one = |mine: &Vec<usize>| {
        let pairs = mine.len() * mine.len().saturating_sub(1);
        let tied: usize = mine.iter().map(|a| near[*a].iter().filter(|b| mine.binary_search(b).is_ok()).count()).sum();
        if pairs == 0 { 0.0 } else { tied as f32 / pairs as f32 }
    };
    near.iter().map(one).sum::<f32>() / near.len().max(1) as f32
}

fn distances(near: &[Vec<usize>], from: usize) -> Vec<Option<u32>> {
    let mut out = vec![None; near.len()];
    out[from] = Some(0);
    let mut next = VecDeque::from([(from, 0)]);
    while let Some((at, steps)) = next.pop_front() {
        for to in &near[at] {
            if out[*to].is_none() {
                out[*to] = Some(steps + 1);
                next.push_back((*to, steps + 1));
            }
        }
    }
    out
}

/// The average over all pairs with a way between them. A random network may fall apart, which makes it look
/// shorter than it is, and so makes a small world harder to find, not easier.
fn steps(near: &[Vec<usize>]) -> f32 {
    let (mut sum, mut pairs) = (0u64, 0u64);
    for from in 0..near.len() {
        for steps in distances(near, from).into_iter().flatten().filter(|s| *s > 0) {
            sum += steps as u64;
            pairs += 1;
        }
    }
    sum as f32 / pairs.max(1) as f32
}

fn largest_part(near: &[Vec<usize>]) -> Vec<usize> {
    let mut seen = HashSet::new();
    let mut best = Vec::new();
    for from in 0..near.len() {
        if !seen.contains(&from) {
            let part: Vec<usize> = distances(near, from).iter().enumerate().filter(|(_, d)| d.is_some()).map(|(i, _)| i).collect();
            seen.extend(part.iter().copied());
            if part.len() > best.len() {
                best = part;
            }
        }
    }
    best
}

/// A random network in which everyone keeps their number of ties: two ties at a time swap their ends.
fn shuffled_ties(count: usize, ties: &[(usize, usize)], random: &mut Random) -> Vec<(usize, usize)> {
    let mut ties = ties.to_vec();
    let mut tied = vec![false; count * count];
    let mark = |a: usize, b: usize, on: bool, tied: &mut Vec<bool>| {
        tied[a * count + b] = on;
        tied[b * count + a] = on;
    };
    ties.iter().for_each(|(a, b)| mark(*a, *b, true, &mut tied));
    for _ in 0..ties.len() * 10 {
        let (i, j) = (random.below(ties.len()), random.below(ties.len()));
        let ((a, b), (mut c, mut d)) = (ties[i], ties[j]);
        if random.below(2) == 0 {
            (c, d) = (d, c);
        }
        if a == c || a == d || b == c || b == d || tied[a * count + d] || tied[c * count + b] {
            continue;
        }
        mark(a, b, false, &mut tied);
        mark(c, d, false, &mut tied);
        mark(a, d, true, &mut tied);
        mark(c, b, true, &mut tied);
        (ties[i], ties[j]) = ((a, d), (c, b));
    }
    ties
}

/// For each project, how many of the shortest ways between two others lead through it (Brandes' method).
fn betweenness(near: &[Vec<usize>]) -> Vec<f32> {
    let mut out = vec![0.0; near.len()];
    for from in 0..near.len() {
        let mut ways = vec![0.0f32; near.len()];
        let mut distance = vec![usize::MAX; near.len()];
        let mut order = Vec::new();
        (ways[from], distance[from]) = (1.0, 0);
        let mut next = VecDeque::from([from]);
        while let Some(at) = next.pop_front() {
            order.push(at);
            for &to in &near[at] {
                if distance[to] == usize::MAX {
                    distance[to] = distance[at] + 1;
                    next.push_back(to);
                }
                if distance[to] == distance[at] + 1 {
                    ways[to] += ways[at];
                }
            }
        }
        let mut share = vec![0.0f32; near.len()];
        for &at in order.iter().rev().filter(|at| **at != from) {
            for &before in near[at].iter().filter(|b| distance[**b] != usize::MAX && distance[**b] + 1 == distance[at]) {
                share[before] += ways[before] / ways[at] * (1.0 + share[at]);
            }
            // Every pair is met from both ends.
            out[at] += share[at] / 2.0;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memory::projects_in;
    use crate::machine::tests::TempDir;

    /// Prints what is found among real programs: the open-source packages that cargo downloaded.
    /// Run it with `cargo test -- --ignored --nocapture real_packages`.
    #[test]
    #[ignore = "reads the packages that cargo downloaded, and only prints"]
    fn real_packages() {
        let home = std::env::var(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).unwrap();
        let registry = std::fs::read_dir(format!("{home}/.cargo/registry/src")).unwrap().flatten().next().unwrap().path();
        let mut found = projects_in(&registry.to_string_lossy());
        found.sort();
        let step = (found.len() / 60).max(1);
        let folders: Vec<_> = found.into_iter().step_by(step).map(|p| (p, false)).collect();
        let start = std::time::Instant::now();
        let index = Index::build(&folders, &[], &Index::default(), None);
        println!("read {} in {:?}", folders.len(), start.elapsed());
        let start = std::time::Instant::now();
        let network = Network::new(&index);
        println!("analysed in {:?}: {} ties", start.elapsed(), network.ties.len());
        let name = |i: &usize| network.stars[*i].name.clone();
        for cluster in &network.clusters {
            println!("{:?}: {}", cluster.about, cluster.members.iter().map(name).collect::<Vec<_>>().join(", "));
        }
        println!("alone: {:?}", network.alone.iter().map(name).collect::<Vec<_>>());
        println!("between: {:?}", network.between.iter().map(name).collect::<Vec<_>>());
        println!("{:?} index {} {:?}", network.world, network.world.index(), network.world.verdict());
        let mut weights: Vec<f32> = network.ties.iter().map(|t| t.2).collect();
        weights.sort_by(f32::total_cmp);
        println!("weights {:?}", weights.iter().step_by((weights.len() / 10).max(1)).collect::<Vec<_>>());
    }

    #[test]
    fn projects_about_the_same_things_form_clusters() {
        let dir = TempDir::new();
        let subjects = [
            ("weather", "rain wind stations forecast pressure humidity coast storm"),
            ("clinic", "patients visits diagnosis appointments nurse triage referrals ward"),
            ("budget", "invoice ledger expenses quarter vendor payments accrual forecast"),
        ];
        let mut folders = Vec::new();
        let mut add = |name: &str, text: &str| {
            let path = dir.0.join(name);
            std::fs::create_dir_all(&path).unwrap();
            // Everyone has the same table from Chevron, which must not count.
            let draft = crate::project::Draft { name: name.into(), ..Default::default() };
            let readme = draft.files().into_iter().find(|(name, _)| name == "README.md").unwrap().1;
            std::fs::write(path.join("README.md"), format!("{readme}\n{text}\n")).unwrap();
            folders.push((path.to_string_lossy().into_owned(), name == "notes"));
        };
        for (subject, words) in subjects {
            for i in 0..4 {
                let words: Vec<&str> = words.split(' ').enumerate().filter(|(n, _)| n % 4 != i).map(|(_, w)| w).collect();
                add(&format!("{subject} {i}"), &words.join(" "));
            }
        }
        add("poems", "autumn silence");
        add("notes", "[[clinic 1]] and [[weather 2]] and [[weather 2]] again");
        let index = Index::build(&folders, &[], &Index::default(), None);
        assert!(index.places.iter().any(|p| p.name == "poems" && p.about == "autumn silence"), "the table does not describe a project");
        let network = Network::new(&index);
        let name = |i: &usize| network.stars[*i].name.as_str();
        let clusters: Vec<Vec<&str>> = network.clusters.iter().map(|c| c.members.iter().map(name).collect()).collect();
        assert_eq!(clusters.len(), 3, "{clusters:?}");
        for (cluster, (subject, words)) in network.clusters.iter().zip(subjects) {
            assert!(cluster.members.len() == 4 && cluster.members.iter().all(|i| name(i).starts_with(subject)), "{clusters:?}");
            assert!(cluster.about.len() == 3 && cluster.about.iter().all(|w| words.contains(w) || w == subject), "{:?}", cluster.about);
        }
        assert_eq!(network.alone.iter().map(name).collect::<Vec<_>>(), ["poems"]);
        assert!(network.ties.iter().any(|(a, b, _)| [name(a), name(b)] == ["weather 2", "clinic 1"]), "a note ties them");
        assert!(network.between.iter().map(name).any(|n| n == "weather 2"));
    }

    /// Zachary's karate club: the usual test for such methods, with well-known results.
    fn karate() -> Vec<Tie> {
        let near: [(usize, &[usize]); 26] = [
            (0, &[1, 2, 3, 4, 5, 6, 7, 8, 10, 11, 12, 13, 17, 19, 21, 31]),
            (1, &[2, 3, 7, 13, 17, 19, 21, 30]),
            (2, &[3, 7, 8, 9, 13, 27, 28, 32]),
            (3, &[7, 12, 13]),
            (4, &[6, 10]),
            (5, &[6, 10, 16]),
            (6, &[16]),
            (8, &[30, 32, 33]),
            (9, &[33]),
            (13, &[33]),
            (14, &[32, 33]),
            (15, &[32, 33]),
            (18, &[32, 33]),
            (19, &[33]),
            (20, &[32, 33]),
            (22, &[32, 33]),
            (23, &[25, 27, 29, 32, 33]),
            (24, &[25, 27, 31]),
            (25, &[31]),
            (26, &[29, 33]),
            (27, &[33]),
            (28, &[31, 33]),
            (29, &[32, 33]),
            (30, &[32, 33]),
            (31, &[32, 33]),
            (32, &[33]),
        ];
        near.iter().flat_map(|(a, all)| all.iter().map(|b| (*a, *b, 1.0))).collect()
    }

    /// Everyone is tied to the two next ones on each side. Some ties then lead anywhere instead.
    fn ring(count: usize, shortcuts: usize) -> Vec<Tie> {
        let mut ties: Vec<Tie> = (0..count).flat_map(|i| [(i, (i + 1) % count, 1.0), (i, (i + 2) % count, 1.0)]).collect();
        let mut random = Random(3);
        for i in 0..shortcuts {
            let at = i * ties.len() / shortcuts;
            let from = ties[at].0;
            let to = (from + 3 + random.below(count - 6)) % count;
            if !ties.iter().any(|t| (t.0, t.1) == (from, to) || (t.0, t.1) == (to, from)) {
                ties[at].1 = to;
            }
        }
        ties
    }

    #[test]
    fn the_measures_match_the_published_ones() {
        let ties = karate();
        assert_eq!(ties.len(), 78);
        let near = neighbours(34, &ties);
        assert!((clustering(&near) - 0.5706).abs() < 0.0001, "{}", clustering(&near));
        assert!((steps(&near) - 2.4082).abs() < 0.0001, "{}", steps(&near));
        let group = communities(34, &ties);
        let found = modularity(&ties, &group);
        assert!((0.4188..0.4199).contains(&found), "the best possible is 0.4198, found {found}");
        assert_eq!(group.iter().collect::<HashSet<_>>().len(), 4);
        // The two people around whom the club broke apart.
        let passed = betweenness(&near);
        assert!((passed[0] / 528.0 - 0.4376).abs() < 0.0001 && (passed[33] / 528.0 - 0.3041).abs() < 0.0001, "{} {}", passed[0] / 528.0, passed[33] / 528.0);
    }

    #[test]
    fn a_small_world_is_told_from_everything_else() {
        let world = |count, ties: &[Tie]| World::new(count, ties);
        let plain = world(100, &ring(100, 0));
        assert!((plain.clustering - 0.5).abs() < 0.001 && (plain.steps - 12.88).abs() < 0.01, "{plain:?}");
        assert_eq!(plain.verdict(), Verdict::Spread, "{plain:?}");
        let small = world(100, &ring(100, 20));
        assert_eq!(small.verdict(), Verdict::SmallWorld, "{small:?}");
        let ties: Vec<_> = ring(100, 0).iter().map(|t| (t.0, t.1)).collect();
        let random: Vec<Tie> = shuffled_ties(100, &ties, &mut Random(99)).into_iter().map(|(a, b)| (a, b, 1.0)).collect();
        assert_eq!(world(100, &random).verdict(), Verdict::Chance);
        assert_eq!(world(8, &ring(8, 0)).verdict(), Verdict::TooFew);
        for (count, ties) in [(0, vec![]), (1, vec![]), (3, vec![]), (2, vec![(0, 1, 1.0)])] {
            assert_eq!(world(count, &ties).verdict(), Verdict::TooFew);
            assert_eq!(communities(count, &ties).len(), count);
        }
        // Everyone tied to everyone cannot be told from chance.
        let all: Vec<Tie> = (0..14).flat_map(|a| (0..a).map(move |b| (b, a, 1.0))).collect();
        assert_eq!(world(14, &all).verdict(), Verdict::Chance);
    }

    #[test]
    fn shuffling_keeps_the_number_of_ties_of_everyone() {
        let ties: Vec<_> = karate().iter().map(|t| (t.0, t.1)).collect();
        let mixed = shuffled_ties(34, &ties, &mut Random(1));
        let count = |ties: &[(usize, usize)]| neighbours_of(34, ties).iter().map(Vec::len).collect::<Vec<_>>();
        assert_eq!(count(&ties), count(&mixed));
        let different: HashSet<_> = mixed.iter().map(|(a, b)| (a.min(b), a.max(b))).collect();
        assert_eq!(different.len(), 78, "nobody is tied twice or to themselves");
        assert!(ties.iter().filter(|t| different.contains(&(&t.0, &t.1))).count() < 60);
    }
}
