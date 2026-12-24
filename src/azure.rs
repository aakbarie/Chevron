//! Work items in Azure DevOps, in the cloud and on a server of one's own.
//!
//! Version 5.0 of its interface is the oldest that has everything needed here, and newer servers still know it.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::board::{Item, State};
use crate::html;
use crate::source::{Access, Edit, Fault, Now, Place, Remote, Sort, day, escape, lately, state_by_name, target, unescape};

const VERSION: &str = "api-version=5.0";
/// More than this is no plan for one project any more.
const MAX: usize = 5_000;
/// The service gives no more than this at once.
const AT_ONCE: usize = 200;

/// The addresses that may be meant by what was typed, or copied from the browser. The likeliest comes first.
pub fn servers(typed: &str) -> Result<Vec<String>, String> {
    let plain = typed.split(['?', '#']).next().unwrap_or_default().trim_end_matches('/');
    let (scheme, rest) = plain.split_once("://").unwrap_or(("https", plain));
    let mut parts = rest.split('/');
    let host = parts.next().unwrap_or_default().to_lowercase();
    // Pages start with a line under them, such as `_boards`.
    let path: Vec<&str> = parts.take_while(|p| !p.starts_with('_')).collect();
    let start = format!("{}://{host}", scheme.to_lowercase());
    if host == "dev.azure.com" {
        let company = path.first().filter(|p| !p.is_empty()).ok_or("Add the name of your organization, such as dev.azure.com/company.")?;
        return Ok(vec![format!("{start}/{company}")]);
    }
    if host.ends_with(".visualstudio.com") {
        return Ok(vec![start]);
    }
    // On a server of one's own, only trying tells where the collection ends and the project starts.
    Ok((0..=path.len()).rev().map(|n| path[..n].iter().fold(start.clone(), |all, p| format!("{all}/{p}"))).collect())
}

pub fn user(access: &Access) -> Result<String, Fault> {
    access.get(&format!("/_apis/projects?$top=1&{VERSION}")).and_then(|a| a["value"].as_array().map(drop).ok_or(Fault::Missing))?;
    // Only for the greeting, so it does not matter if it is not there.
    let who = access.get("/_apis/connectionData").unwrap_or_default();
    let who = &who["authenticatedUser"];
    Ok(["customDisplayName", "providerDisplayName"].iter().find_map(|k| who[k].as_str()).unwrap_or_default().to_owned())
}

fn list(answer: &Value) -> impl Iterator<Item = &Value> {
    answer["value"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn places(access: &Access) -> Result<Vec<Place>, Fault> {
    let mut out: Vec<Place> = Vec::new();
    loop {
        let answer = access.get(&format!("/_apis/projects?$top=500&$skip={}&{VERSION}", out.len()))?;
        let some: Vec<Place> = list(&answer).map(|p| Place { id: text(&p["id"]), name: text(&p["name"]), about: text(&p["description"]), parts: true }).collect();
        let last = some.len() < 500;
        out.extend(some);
        if last || out.len() > 10_000 {
            return Ok(out);
        }
    }
}

/// The teams of a project. Each has a board of its own.
pub fn parts(access: &Access, place: &Place) -> Result<Vec<Place>, Fault> {
    let answer = access.get(&format!("/_apis/projects/{}/teams?$top=500&{VERSION}", escape(&place.id)))?;
    let team = |t: &Value| Place { id: format!("{}|team|{}", place.id, text(&t["name"])), name: text(&t["name"]), about: place.name.clone(), parts: false };
    Ok(list(&answer).map(team).collect())
}

/// Pages of a project, of the board of a team, and of a saved query.
pub fn find(access: &Access, link: &str) -> Result<Place, Fault> {
    let plain = link.trim().split(['?', '#']).next().unwrap_or_default();
    let there = |from: &str| plain.get(..from.len()).filter(|start| start.eq_ignore_ascii_case(from)).map(|_| &plain[from.len()..]);
    let rest = there(&access.server).ok_or(Fault::Other(format!("This page is not at {}.", access.server)))?;
    let parts: Vec<String> = rest.split('/').filter(|p| !p.is_empty()).map(unescape).collect();
    let parts: Vec<&str> = parts.iter().map(String::as_str).collect();
    let project = parts.first().filter(|p| !p.starts_with('_')).ok_or(Fault::Other("This page does not belong to a project.".into()))?;
    let found = access.get(&format!("/_apis/projects/{}?{VERSION}", escape(project)))?;
    let (id, name) = (text(&found["id"]), text(&found["name"]));
    let team = |team: &str| Place { id: format!("{id}|team|{team}"), name: team.to_owned(), about: name.clone(), parts: false };
    Ok(match &parts[1..] {
        ["_queries", "query" | "query-edit", query, ..] => {
            let found = access.get(&format!("/{id}/_apis/wit/queries/{}?{VERSION}", escape(query)))?;
            Place { id: format!("{id}|query|{}", text(&found["id"])), name: text(&found["name"]), about: name, parts: false }
        }
        ["_boards", "board", "t", name, ..] | ["_backlogs", "backlog", name, ..] | ["_sprints", _, name, ..] => team(name),
        _ => Place { id, name, about: String::new(), parts: false },
    })
}

// ---- What the words of a project mean

/// What a state means. `Some(None)` stands for something that is not wanted any more.
fn meaning(category: &str, name: &str) -> Option<Option<State>> {
    Some(match category {
        "Proposed" => Some(State::ToDo),
        // Many teams have added a column of their own for this.
        "InProgress" if state_by_name(name) == Some(State::Review) => Some(State::Review),
        "InProgress" => Some(State::Doing),
        "Resolved" => Some(State::Review),
        "Completed" => Some(State::Done),
        "Removed" => None,
        _ => return None,
    })
}

/// The states of one kind of item, in their order. The name of this in the interface has changed over time.
fn states(access: &Access, project: &str, kind: &str) -> Vec<(String, Option<State>)> {
    let ask = |version: &str| access.get(&format!("/{}/_apis/wit/workitemtypes/{}/states?api-version={version}", escape(project), escape(kind)));
    let answer = ask("7.0").or_else(|_| ask("5.0-preview.1")).unwrap_or_default();
    list(&answer).filter_map(|s| Some((text(&s["name"]), meaning(s["category"].as_str()?, s["name"].as_str()?)?))).collect()
}

fn guess(name: &str) -> Option<State> {
    if name.eq_ignore_ascii_case("removed") { None } else { Some(state_by_name(name).unwrap_or(State::Doing)) }
}

/// What the kinds of items and their states mean in one project.
#[derive(Default)]
struct Process {
    sorts: HashMap<String, Sort>,
    /// The top one is the last.
    portfolio: Vec<Vec<String>>,
    states: HashMap<(String, String), Option<State>>,
    /// The kind for new work.
    usual: String,
}

impl Process {
    fn load(access: &Access, project: &str) -> Self {
        let mut out = Self::default();
        let all = access.get(&format!("/{}/_apis/work/backlogconfiguration?{VERSION}", escape(project))).unwrap_or_default();
        let names = |level: &Value| level["workItemTypes"].as_array().into_iter().flatten().map(|t| text(&t["name"])).collect::<Vec<_>>();
        let mut levels: Vec<&Value> = all["portfolioBacklogs"].as_array().into_iter().flatten().collect();
        levels.sort_by_key(|l| l["rank"].as_i64().unwrap_or_default());
        out.portfolio = levels.into_iter().map(names).collect();
        if out.portfolio.is_empty() {
            out.portfolio = vec![vec!["Feature".into()], vec!["Epic".into()]];
        }
        out.sorts.extend(out.portfolio.iter().flatten().map(|n| (n.clone(), Sort::Group)));
        let work = names(&all["requirementBacklog"]);
        out.usual = all["requirementBacklog"]["defaultWorkItemType"]["name"].as_str().map(str::to_owned).or(work.first().cloned()).unwrap_or("Task".into());
        out.sorts.extend(work.into_iter().map(|n| (n, Sort::Work)));
        let steps = names(&all["taskBacklog"]);
        out.sorts.extend(if steps.is_empty() { vec!["Task".into()] } else { steps }.into_iter().map(|n| (n, Sort::Step)));
        match all["bugsBehavior"].as_str() {
            Some("asTasks") => _ = out.sorts.insert("Bug".into(), Sort::Step),
            Some("asRequirements") => _ = out.sorts.insert("Bug".into(), Sort::Work),
            _ => {}
        }
        for one in all["workItemTypeMappedStates"].as_array().into_iter().flatten() {
            for (state, category) in one["states"].as_object().into_iter().flatten() {
                if let Some(here) = category.as_str().and_then(|c| meaning(c, state)) {
                    out.states.insert((text(&one["workItemTypeName"]), state.clone()), here);
                }
            }
        }
        out
    }

    fn state(&self, kind: &str, name: &str) -> Option<State> {
        self.states.get(&(kind.to_owned(), name.to_owned())).copied().unwrap_or_else(|| guess(name))
    }
}

/// Some kinds are for testing software and for asking others to look at it, and do not belong to a plan.
fn is_plan(kind: &str) -> bool {
    !["Test ", "Shared ", "Code Review", "Feedback "].iter().any(|start| kind.starts_with(start))
}

fn quoted(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// What the board of a team covers: the field that decides, the values, and the one for new items.
fn areas(access: &Access, project: &str, team: &str) -> Result<Value, Fault> {
    access.get(&format!("/{project}/{}/_apis/work/teamsettings/teamfieldvalues?{VERSION}", escape(team)))
}

/// The numbers of all items of a project, a team or a query.
fn numbers(access: &Access, id: &str, everything: bool) -> Result<Vec<i64>, Fault> {
    let mut id = id.splitn(3, '|');
    let project = escape(id.next().unwrap_or_default());
    let part = (id.next(), id.next().unwrap_or_default());
    let limit = format!("$top={}&{VERSION}", MAX + 1);
    let answer = if let (Some("query"), query) = part {
        access.get(&format!("/{project}/_apis/wit/wiql/{}?{limit}", escape(query)))?
    } else {
        let mut wiql = "SELECT [System.Id] FROM WorkItems WHERE [System.TeamProject] = @project AND [System.State] <> 'Removed'".to_owned();
        if !everything {
            wiql += &format!(" AND ([System.State] NOT IN ('Closed', 'Done', 'Completed') OR [System.ChangedDate] >= '{}')", lately());
        }
        if let (Some("team"), team) = part {
            let areas = areas(access, &project, team)?;
            let field = areas["field"]["referenceName"].as_str().filter(|f| f.chars().all(|c| c.is_alphanumeric() || matches!(c, '.' | '_'))).unwrap_or("System.AreaPath");
            let under = |v: &Value| if v["includeChildren"] == true { "UNDER" } else { "=" };
            let areas: Vec<String> = areas["values"].as_array().into_iter().flatten().filter_map(|v| Some(format!("[{field}] {} {}", under(v), quoted(v["value"].as_str()?)))).collect();
            if !areas.is_empty() {
                wiql += &format!(" AND ({})", areas.join(" OR "));
            }
        }
        wiql += " ORDER BY [System.Id]";
        access.ask("POST", &format!("/{project}/_apis/wit/wiql?{limit}"), Some(&json!({ "query": wiql })))?
    };
    // A query for a tree answers with the lines between the items.
    let flat = answer["workItems"].as_array().into_iter().flatten().filter_map(|w| w["id"].as_i64());
    let tree = answer["workItemRelations"].as_array().into_iter().flatten().filter_map(|w| w["target"]["id"].as_i64());
    let mut seen = HashSet::new();
    let out: Vec<i64> = flat.chain(tree).filter(|n| seen.insert(*n)).collect();
    if out.len() > MAX {
        return Err(Fault::Other(format!("There are more than {MAX} items. Choose the board of a team, or paste the address of a saved query.")));
    }
    Ok(out)
}

fn number_in(url: &str) -> Option<i64> {
    url.split(['?', '#']).next()?.rsplit('/').next()?.parse().ok()
}

fn links<'a>(item: &'a Value, kind: &'a str) -> impl Iterator<Item = i64> + 'a {
    item["relations"].as_array().into_iter().flatten().filter(move |r| r["rel"] == kind).filter_map(|r| number_in(r["url"].as_str()?))
}

const PARENT: &str = "System.LinkTypes.Hierarchy-Reverse";
const CHILD: &str = "System.LinkTypes.Hierarchy-Forward";
const BEFORE: &str = "System.LinkTypes.Dependency-Reverse";

/// Not every process uses the same field, and few use more than one.
const DATES: [&str; 3] = ["Microsoft.VSTS.Scheduling.TargetDate", "Microsoft.VSTS.Scheduling.DueDate", "Microsoft.VSTS.Scheduling.FinishDate"];

fn due_in(fields: &Value) -> Option<NaiveDate> {
    DATES.iter().find_map(|k| day(&fields[k]))
}

fn page_of(access: &Access, project: &str, id: i64) -> String {
    format!("{}/{}/_workitems/edit/{id}", access.server, escape(project))
}

pub fn pull(access: &Access, id: &str, everything: bool, known: &[String]) -> Result<Vec<Remote>, Fault> {
    let project = id.split('|').next().unwrap_or_default();
    let known: HashMap<i64, &String> = known.iter().filter(|u| u.starts_with(&format!("{}/", access.server))).filter_map(|u| Some((number_in(u)?, u))).collect();
    let mut next = numbers(access, id, everything)?;
    let mut asked: HashSet<i64> = next.iter().copied().collect();
    next.extend(known.keys().filter(|k| asked.insert(**k)));

    let mut found: Vec<Value> = Vec::new();
    let mut process = Process::load(access, project);
    // Then what these belong to, and the steps of the work, which may be finished already.
    for _ in 0..5 {
        let chunks: Vec<&[i64]> = next.chunks(AT_ONCE).collect();
        let answers = access.all(&chunks, |ids| {
            access.ask("POST", &format!("/_apis/wit/workitemsbatch?{VERSION}"), Some(&json!({ "ids": ids, "$expand": "Relations", "errorPolicy": "Omit" })))
        })?;
        // Whatever may not be seen or is gone comes as nothing.
        let new: Vec<Value> = answers.iter().flat_map(list).filter(|i| i["id"].is_i64()).cloned().collect();
        next = Vec::new();
        for item in &new {
            let kind = item["fields"]["System.WorkItemType"].as_str().unwrap_or_default();
            let work = process.sorts.get(kind) != Some(&Sort::Group);
            next.extend(links(item, PARENT).chain(links(item, CHILD).filter(|_| work)).filter(|n| asked.insert(*n)));
        }
        found.extend(new);
        if next.is_empty() || found.len() > 2 * MAX {
            break;
        }
    }
    let of = |item: &Value, name: &str| text(&item["fields"][name]);
    found.retain(|i| is_plan(&of(i, "System.WorkItemType")));

    // Kinds that are on no backlog, and states that the team made up.
    let mut looked: HashSet<(String, String)> = HashSet::new();
    for item in &found {
        let (project, kind, state) = (of(item, "System.TeamProject"), of(item, "System.WorkItemType"), of(item, "System.State"));
        if !process.states.contains_key(&(kind.clone(), state)) && looked.insert((project.clone(), kind.clone())) {
            for (name, state) in states(access, &project, &kind) {
                process.states.entry((kind.clone(), name)).or_insert(state);
            }
        }
    }

    // Where a plan has several levels, the top one is what everybody works towards.
    let level = |item: &Value| process.portfolio.iter().position(|l| l.contains(&of(item, "System.WorkItemType")));
    let used: HashSet<usize> = found.iter().filter_map(level).collect();
    let top = used.iter().max().copied().filter(|_| used.len() > 1);

    let rank = |item: &Value| ["Microsoft.VSTS.Common.StackRank", "Microsoft.VSTS.Common.BacklogPriority"].iter().find_map(|k| item["fields"][k].as_f64()).unwrap_or(f64::MAX);
    found.sort_by(|a, b| rank(a).total_cmp(&rank(b)).then(a["id"].as_i64().cmp(&b["id"].as_i64())));
    let mut out: Vec<Remote> = Vec::new();
    for item in &found {
        let id = item["id"].as_i64().unwrap_or_default();
        let fields = &item["fields"];
        let kind = of(item, "System.WorkItemType");
        let sort = if top.is_some() && level(item) == top { Sort::Goal } else { process.sorts.get(&kind).copied().unwrap_or_default() };
        let who = &fields["System.AssignedTo"];
        let who = who["displayName"].as_str().or(who.as_str()).map(|w| w.split(" <").next().unwrap_or(w).to_owned());
        let page = ["System.Description", "Microsoft.VSTS.TCM.ReproSteps"].iter().map(|k| html::any(&of(item, k))).find(|t| !t.is_empty()).unwrap_or_default();
        out.push(Remote {
            id: id.to_string(),
            url: known.get(&id).map_or_else(|| page_of(access, &of(item, "System.TeamProject"), id), |u| (*u).clone()),
            sort,
            title: of(item, "System.Title"),
            text: page,
            points: html::points(&of(item, "Microsoft.VSTS.Common.AcceptanceCriteria")).into_iter().map(|p| (false, p)).collect(),
            state: process.state(&kind, &of(item, "System.State")),
            who,
            due: due_in(fields),
            parent: links(item, PARENT).next().map(|n| n.to_string()),
            after: links(item, BEFORE).map(|n| n.to_string()).collect(),
            ..Default::default()
        });
    }
    // What the board has and the service does not.
    let there: HashSet<i64> = found.iter().filter_map(|i| i["id"].as_i64()).collect();
    out.extend(known.iter().filter(|(n, _)| !there.contains(n)).map(|(n, url)| Remote { id: n.to_string(), url: (*url).clone(), ..Default::default() }));
    Ok(out)
}

// ---- Changes

fn set(field: &str, value: impl Into<Value>) -> Value {
    json!({ "op": "add", "path": format!("/fields/{field}"), "value": value.into() })
}

pub fn send(access: &Access, url: &str, seen: &str, edit: &Edit) -> Result<Option<State>, Fault> {
    let id = number_in(url).filter(|_| url.starts_with(&format!("{}/", access.server))).ok_or(Fault::Missing)?;
    let item = access.get(&format!("/_apis/wit/workitems/{id}?{VERSION}"))?;
    let fields = &item["fields"];
    let (project, kind, name) = (text(&fields["System.TeamProject"]), text(&fields["System.WorkItemType"]), text(&fields["System.State"]));
    let all = if edit.state.is_some() { states(access, &project, &kind) } else { Vec::new() };
    let state = all.iter().find(|s| s.0 == name).map_or_else(|| guess(&name), |s| s.1);
    Now { title: text(&fields["System.Title"]), state, due: due_in(fields) }.check(seen, edit)?;

    // The service refuses all of it if someone else is faster.
    let mut changes = vec![json!({ "op": "test", "path": "/rev", "value": item["rev"] })];
    changes.extend(edit.title.as_ref().map(|t| set("System.Title", t.clone())));
    let mut counts = None;
    if let Some(wanted) = edit.state {
        let (to, means) = target(&all, wanted).ok_or(Fault::Other(format!("Azure DevOps has no state like {} for this kind of item ({kind}).", wanted.name())))?;
        counts = Some(means);
        changes.extend((state != Some(means)).then(|| set("System.State", to.clone())));
    }
    if let Some(due) = edit.due {
        let used = DATES.iter().find(|k| !fields[k].is_null()).copied();
        let field = match used {
            Some(field) => field,
            None => {
                let about = access.get(&format!("/{}/_apis/wit/workitemtypes/{}?{VERSION}", escape(&project), escape(&kind)))?;
                let has = |name: &&&str| about["fields"].as_array().into_iter().flatten().any(|f| f["referenceName"] == **name);
                DATES.iter().find(has).copied().ok_or(Fault::Other(format!("Azure DevOps has no field for a due date in this kind of item ({kind}).")))?
            }
        };
        changes.push(match due {
            Some(due) => set(field, format!("{due}T00:00:00Z")),
            None => json!({ "op": "remove", "path": format!("/fields/{field}") }),
        });
    }
    if changes.len() > 1 {
        access.ask("PATCH", &format!("/_apis/wit/workitems/{id}?{VERSION}"), Some(&Value::Array(changes)))?;
    }
    Ok(counts)
}

/// Create a new item in its first state. Returns its address.
pub fn create(access: &Access, source: &str, item: &Item, parent: Option<&str>) -> Result<String, Fault> {
    let mut parts = source.splitn(3, '|');
    let project = escape(parts.next().unwrap_or_default());
    let mut changes = vec![set("System.Title", item.title.clone())];
    if !item.text.trim().is_empty() {
        changes.push(set("System.Description", html::from_markdown(&item.text)));
    }
    if !item.points.is_empty() {
        let list: String = item.points.iter().map(|(_, p)| format!("- {p}\n")).collect();
        changes.push(set("Microsoft.VSTS.Common.AcceptanceCriteria", html::from_markdown(&list)));
    }
    // Otherwise it would not be on the board of the team.
    if let (Some("team"), Some(team)) = (parts.next(), parts.next()) {
        let areas = areas(access, &project, team)?;
        if let (Some(field), Some(area)) = (areas["field"]["referenceName"].as_str(), areas["defaultValue"].as_str()) {
            changes.push(set(field, area));
        }
    }
    if let Some(parent) = parent.and_then(number_in) {
        changes.push(json!({ "op": "add", "path": "/relations/-", "value": { "rel": PARENT, "url": format!("{}/_apis/wit/workItems/{parent}", access.server) } }));
    }
    let kind = Process::load(access, &project).usual;
    let made = access.ask("POST", &format!("/{project}/_apis/wit/workitems/${}?{VERSION}", escape(&kind)), Some(&Value::Array(changes)))?;
    let id = made["id"].as_i64().ok_or(Fault::Other("Azure DevOps did not say which number the new item has.".into()))?;
    Ok(page_of(access, &text(&made["fields"]["System.TeamProject"]), id))
}

#[cfg(test)]
pub mod tests {
    use std::sync::{Arc, Mutex};

    use super::*;
    use crate::source::{Service, marks};
    use crate::web::tests::{Asked, pretend};

    #[test]
    fn addresses_from_the_browser_are_understood() {
        let first = |typed: &str| servers(typed).unwrap();
        assert_eq!(first("dev.azure.com/contoso/"), ["https://dev.azure.com/contoso"]);
        assert_eq!(first("https://dev.azure.com/contoso/Flu%20Watch/_boards/board/t/Team/Stories?x=1"), ["https://dev.azure.com/contoso"]);
        assert_eq!(first("https://Contoso.visualstudio.com/Flu"), ["https://contoso.visualstudio.com"]);
        assert_eq!(first("https://tfs.example.org/tfs/Main/Flu/_workitems"), ["https://tfs.example.org/tfs/Main/Flu", "https://tfs.example.org/tfs/Main", "https://tfs.example.org/tfs", "https://tfs.example.org"]);
        assert!(servers("https://dev.azure.com").unwrap_err().contains("organization"));
    }

    fn item(id: i64, kind: &str, state: &str, title: &str, links: &[(&str, i64)], more: Value) -> Value {
        let mut fields = json!({ "System.TeamProject": "Flu Watch", "System.WorkItemType": kind, "System.State": state, "System.Title": title });
        fields.as_object_mut().unwrap().extend(more.as_object().cloned().unwrap_or_default());
        let relations: Vec<Value> = links.iter().map(|(rel, to)| json!({ "rel": rel, "url": format!("https://dev.azure.com/x/_apis/wit/workItems/{to}"), "attributes": {} })).collect();
        json!({ "id": id, "rev": 1, "fields": fields, "relations": relations })
    }

    fn items() -> Vec<Value> {
        vec![
            item(1, "Epic", "Active", "Flu report", &[], json!({ "Microsoft.VSTS.Scheduling.TargetDate": "2027-01-31T00:00:00Z" })),
            item(2, "Feature", "New", "Data", &[(PARENT, 1)], json!({})),
            item(3, "User Story", "Active", "Load the visits", &[(PARENT, 2), (CHILD, 5), (CHILD, 6)], json!({
                "System.Description": "<div>Read both files.</div><div>Call Ana at 831-555-0123.</div>",
                "System.AssignedTo": { "displayName": "Ana Reyes", "uniqueName": "ana@example.org" },
                "Microsoft.VSTS.Common.AcceptanceCriteria": "<ul><li>Nothing is there twice</li></ul>",
                "Microsoft.VSTS.Common.StackRank": 2.5
            })),
            item(4, "User Story", "Ready for check", "Plot every week", &[(PARENT, 2), (BEFORE, 3)], json!({ "Microsoft.VSTS.Common.StackRank": 1.5 })),
            item(5, "Task", "Closed", "Find the files", &[(PARENT, 3)], json!({})),
            item(6, "Task", "New", "Write the code", &[(PARENT, 3)], json!({})),
            item(7, "Test Case", "Design", "Not part of a plan", &[], json!({})),
            item(8, "User Story", "Removed", "Not wanted", &[(PARENT, 2)], json!({})),
            item(9, "User Story", "Closed", "Finished long ago", &[(PARENT, 2)], json!({})),
        ]
    }

    /// Answers like a company with one project, which has two teams. Everything is made up, and changes are kept.
    pub fn company() -> impl Fn(&Asked) -> (u16, String) + Send + 'static {
        let items = Arc::new(Mutex::new(items()));
        move |asked| answer(asked, &mut items.lock().unwrap())
    }

    fn apply(item: &mut Value, changes: &Value) -> bool {
        for change in changes.as_array().unwrap() {
            let path = change["path"].as_str().unwrap();
            match (change["op"].as_str().unwrap(), path.strip_prefix("/fields/")) {
                ("test", _) if path == "/rev" => {
                    if item["rev"] != change["value"] {
                        return false;
                    }
                }
                ("add", Some(field)) => item["fields"][field] = change["value"].clone(),
                ("remove", Some(field)) => _ = item["fields"].as_object_mut().unwrap().remove(field),
                ("add", None) if path == "/relations/-" => item["relations"].as_array_mut().unwrap().push(change["value"].clone()),
                _ => panic!("{change}"),
            }
        }
        item["rev"] = json!(item["rev"].as_i64().unwrap() + 1);
        true
    }

    fn answer(asked: &Asked, items: &mut Vec<Value>) -> (u16, String) {
        if !asked.headers.contains(&"Authorization: Basic OnJpZ2h0".to_owned()) {
            // It answers like this with a wrong token.
            return (302, String::new());
        }
        let (method, whole) = asked.line.split_once(' ').unwrap();
        let (path, query) = whole.split_once('?').unwrap_or((whole, ""));
        let body: Value = serde_json::from_slice(&asked.body).unwrap_or_default();
        let kind = "Content-Type: application/json-patch+json".to_owned();
        if let Some(id) = path.strip_prefix("/x/_apis/wit/workitems/") {
            let Some(item) = items.iter_mut().find(|i| i["id"].to_string() == id) else { return (404, "{}".into()) };
            if method == "PATCH" && !(asked.headers.contains(&kind) && apply(item, &body)) {
                return (412, json!({ "message": "It was changed by someone else." }).to_string());
            }
            return (200, item.to_string());
        }
        if path == "/x/p-1/_apis/wit/workitems/$User%20Story" {
            assert!(method == "POST" && asked.headers.contains(&kind));
            let id = 100 + items.len() as i64;
            let mut new = item(id, "User Story", "New", "", &[], json!({}));
            apply(&mut new, &body);
            items.push(new.clone());
            return (200, new.to_string());
        }
        let answer = match path {
            "/x/_apis/projects" => json!({ "count": 1, "value": [{ "id": "p-1", "name": "Flu Watch", "description": "Weekly counts" }] }),
            "/x/_apis/projects/Flu%20Watch" => json!({ "id": "p-1", "name": "Flu Watch" }),
            "/x/_apis/connectionData" => json!({ "authenticatedUser": { "providerDisplayName": "Ana Reyes" } }),
            "/x/_apis/projects/p-1/teams" => json!({ "count": 2, "value": [{ "name": "Data Team" }, { "name": "Web Team" }] }),
            "/x/p-1/Data%20Team/_apis/work/teamsettings/teamfieldvalues" => json!({ "field": { "referenceName": "System.AreaPath" }, "defaultValue": "Flu Watch\\Ana's", "values": [{ "value": "Flu Watch\\Ana's", "includeChildren": true }, { "value": "Flu Watch", "includeChildren": false }] }),
            "/x/p-1/_apis/work/backlogconfiguration" => json!({
                "portfolioBacklogs": [{ "name": "Epics", "rank": 40, "workItemTypes": [{ "name": "Epic" }] }, { "name": "Features", "rank": 30, "workItemTypes": [{ "name": "Feature" }] }],
                "requirementBacklog": { "workItemTypes": [{ "name": "User Story" }], "defaultWorkItemType": { "name": "User Story" } },
                "taskBacklog": { "workItemTypes": [{ "name": "Task" }] },
                "bugsBehavior": "asRequirements",
                "workItemTypeMappedStates": [
                    { "workItemTypeName": "Epic", "states": { "New": "Proposed", "Active": "InProgress", "Closed": "Completed" } },
                    { "workItemTypeName": "Feature", "states": { "New": "Proposed", "Closed": "Completed" } },
                    { "workItemTypeName": "User Story", "states": { "New": "Proposed", "Active": "InProgress", "Closed": "Completed", "Removed": "Removed" } }
                ]
            }),
            // An old server.
            _ if path.ends_with("/states") && query == "api-version=7.0" => return (400, json!({ "message": "The requested version is out of range." }).to_string()),
            "/x/Flu%20Watch/_apis/wit/workitemtypes/Task/states" => json!({ "count": 2, "value": [{ "name": "New", "category": "Proposed" }, { "name": "Closed", "category": "Completed" }] }),
            "/x/Flu%20Watch/_apis/wit/workitemtypes/User%20Story/states" => json!({ "count": 5, "value": [{ "name": "New", "category": "Proposed" }, { "name": "Active", "category": "InProgress" }, { "name": "Ready for check", "category": "Resolved" }, { "name": "Closed", "category": "Completed" }, { "name": "Removed", "category": "Removed" }] }),
            "/x/Flu%20Watch/_apis/wit/workitemtypes/User%20Story" => json!({ "fields": [{ "referenceName": "System.Title" }, { "referenceName": DATES[1] }] }),
            "/x/p-1/_apis/wit/wiql" => {
                let everything = !body["query"].as_str().unwrap().contains("NOT IN");
                let old = |i: &&Value| matches!(i["id"].as_i64(), Some(1 | 2 | 5 | 6 | 8)) || i["id"] == 9 && !everything;
                json!({ "queryType": "flat", "workItems": items.iter().filter(|i| !old(i)).map(|i| json!({ "id": i["id"] })).collect::<Vec<_>>() })
            }
            "/x/p-1/_apis/wit/wiql/q-1" => json!({ "queryType": "tree", "workItemRelations": [{ "target": { "id": 2 } }, { "rel": "x", "source": { "id": 2 }, "target": { "id": 4 } }] }),
            "/x/p-1/_apis/wit/queries/q-1" => json!({ "id": "q-1", "name": "Open work" }),
            "/x/_apis/wit/workitemsbatch" => {
                assert!(body["fields"].is_null() && body["ids"].as_array().unwrap().len() <= AT_ONCE);
                let one = |id: &Value| items.iter().find(|i| i["id"] == *id).cloned().unwrap_or_default();
                json!({ "count": 1, "value": body["ids"].as_array().unwrap().iter().map(one).collect::<Vec<_>>() })
            }
            _ => return (404, json!({ "message": "There is nothing here." }).to_string()),
        };
        (200, answer.to_string())
    }

    #[test]
    fn a_plan_comes_with_everything_that_belongs_to_it() {
        let (url, asked) = pretend(company());
        let access = Access::new(Service::Azure, &format!("{url}/x"), "right");
        assert_eq!(user(&access).unwrap(), "Ana Reyes");
        let place = places(&access).unwrap().remove(0);
        assert_eq!((place.name.as_str(), place.parts), ("Flu Watch", true));
        assert_eq!(parts(&access, &place).unwrap()[0].id, "p-1|team|Data Team");

        let gone = format!("{url}/x/Flu%20Watch/_workitems/edit/77");
        let all = pull(&access, "p-1|team|Data Team", false, &[gone.clone(), "https://elsewhere.example.org/_workitems/edit/4".into()]).unwrap();
        let line = |r: &Remote| (r.id.clone(), r.sort, r.state, r.parent.clone().unwrap_or_default());
        assert_eq!(all.iter().map(line).collect::<Vec<_>>(), [
            ("4".to_owned(), Sort::Work, Some(State::Review), "2".to_owned()),
            ("3".into(), Sort::Work, Some(State::Doing), "2".into()),
            ("1".into(), Sort::Goal, Some(State::Doing), String::new()),
            ("2".into(), Sort::Group, Some(State::ToDo), "1".into()),
            ("5".into(), Sort::Step, Some(State::Done), "3".into()),
            ("6".into(), Sort::Step, Some(State::ToDo), "3".into()),
            ("77".into(), Sort::Work, None, String::new()),
        ]);
        let story = &all[1];
        assert_eq!((story.who.as_deref(), story.text.as_str(), &story.points[..]), (Some("Ana Reyes"), "Read both files.\nCall Ana at 831-555-0123.", &[(false, "Nothing is there twice".to_owned())][..]));
        assert_eq!(story.url, format!("{url}/x/Flu%20Watch/_workitems/edit/3"));
        assert_eq!((all[0].after.as_slice(), all[2].due.unwrap().to_string()), (&["3".to_owned()][..], "2027-01-31".into()));
        assert_eq!(all[6].url, gone);
        let wiql = asked.lock().unwrap().iter().find(|a| a.line.contains("/wiql?")).map(|a| String::from_utf8_lossy(&a.body).into_owned()).unwrap();
        assert!(wiql.contains(r"([System.AreaPath] UNDER 'Flu Watch\\Ana''s' OR [System.AreaPath] = 'Flu Watch')"), "{wiql}");
        assert!(wiql.contains(&format!("[System.ChangedDate] >= '{}'", lately())), "{wiql}");
        assert!(asked.lock().unwrap().iter().all(|a| a.line.starts_with("GET ") || a.line.contains("/wiql?") || a.line.contains("/workitemsbatch?")), "reading changes nothing");

        let all = pull(&access, "p-1", true, &[]).unwrap();
        assert!(all.iter().any(|r| r.id == "9" && r.state == Some(State::Done)));
        let all = pull(&access, "p-1|query|q-1", false, &[]).unwrap();
        assert!(all.iter().any(|r| r.id == "4") && all.iter().any(|r| r.id == "1"));
    }

    #[test]
    fn pages_in_the_browser_lead_to_their_board() {
        let (url, _) = pretend(company());
        let access = Access::new(Service::Azure, &format!("{url}/x"), "right");
        let find = |page: &str| find(&access, &format!("{url}/x/{page}")).map(|p| (p.id, p.name));
        assert_eq!(find("Flu%20Watch/_boards/board/t/Data%20Team/Stories").unwrap(), ("p-1|team|Data Team".into(), "Data Team".into()));
        assert_eq!(find("Flu%20Watch/_queries/query/q-1/?x=1").unwrap(), ("p-1|query|q-1".into(), "Open work".into()));
        assert_eq!(find("Flu%20Watch").unwrap(), ("p-1".into(), "Flu Watch".into()));
        assert_eq!(find("Other").unwrap_err(), Fault::Missing);
        assert!(super::find(&access, "https://dev.azure.com/y/z").unwrap_err().text(Service::Azure).contains("This page is not at"));
        assert_eq!(places(&Access::new(Service::Azure, &format!("{url}/x"), "wrong")).unwrap_err(), Fault::SignIn);
    }

    #[test]
    fn changes_go_there_only_if_nobody_else_was_faster() {
        let (url, asked) = pretend(company());
        let access = Access::new(Service::Azure, &format!("{url}/x"), "right");
        let page = |id: i64| format!("{url}/x/Flu%20Watch/_workitems/edit/{id}");
        let seen = |title: &str, state: State| marks(&Item { title: title.into(), state, ..Default::default() }).join(" ");
        let day = NaiveDate::from_ymd_opt(2027, 1, 15);
        let edit = Edit { title: Some("Load every visit".into()), state: Some(State::Review), due: Some(day) };
        assert_eq!(send(&access, &page(3), &seen("Load the visits", State::Doing), &edit), Ok(Some(State::Review)));
        let now = access.get("/_apis/wit/workitems/3").unwrap();
        assert_eq!((&now["fields"]["System.State"], &now["fields"]["System.Title"], &now["fields"][DATES[1]]), (&json!("Ready for check"), &json!("Load every visit"), &json!("2027-01-15T00:00:00Z")));

        // Somebody has changed the title since the last look, which only matters for the title.
        let old = seen("Load the visits", State::Review);
        assert_eq!(send(&access, &page(3), &old, &Edit { title: Some("Mine".into()), ..Default::default() }), Err(Fault::Changed));
        assert_eq!(send(&access, &page(3), &old, &Edit { state: Some(State::Done), ..Default::default() }), Ok(Some(State::Done)));
        // There is nothing between new and closed for a task, and an epic has no date yet.
        let task = seen("Write the code", State::ToDo);
        assert!(send(&access, &page(6), &task, &Edit { state: Some(State::Review), ..Default::default() }).unwrap_err().text(Service::Azure).contains("no state like Review"));
        assert_eq!(send(&access, &page(1), &marks(&Item { title: "Flu report".into(), due: NaiveDate::from_ymd_opt(2027, 1, 31), ..Default::default() }).join(" "), &Edit { due: Some(None), ..Default::default() }), Ok(None));
        assert!(access.get("/_apis/wit/workitems/1").unwrap()["fields"][DATES[0]].is_null());
        assert_eq!(send(&access, "https://dev.azure.com/other/p/_workitems/edit/3", &old, &edit), Err(Fault::Missing));
        let sent = asked.lock().unwrap().iter().filter(|a| a.line.starts_with("PATCH ")).count();
        assert_eq!(sent, 3);
    }

    #[test]
    fn a_new_item_lands_on_the_board_of_the_team() {
        let (url, _) = pretend(company());
        let access = Access::new(Service::Azure, &format!("{url}/x"), "right");
        let item = Item { title: "Draw a map".into(), text: "One for each county.\n\n- North & south".into(), points: vec![(false, "It has a legend".into())], ..Default::default() };
        let made = create(&access, "p-1|team|Data Team", &item, Some(&format!("{url}/x/Flu%20Watch/_workitems/edit/2"))).unwrap();
        assert_eq!(made, format!("{url}/x/Flu%20Watch/_workitems/edit/109"));
        let there = pull(&access, "p-1|team|Data Team", false, &[]).unwrap().into_iter().find(|r| r.url == made).unwrap();
        assert_eq!((there.title.as_str(), there.text.as_str(), there.parent.as_deref()), ("Draw a map", "One for each county.\n\n- North & south", Some("2")));
        assert_eq!(there.points, [(false, "It has a legend".to_owned())]);
        assert_eq!(access.get("/_apis/wit/workitems/109").unwrap()["fields"]["System.AreaPath"], "Flu Watch\\Ana's");
    }
}
