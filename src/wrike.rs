//! Projects in Wrike.

use std::collections::{HashMap, HashSet};

use serde_json::{Value, json};

use crate::board::{Item, State};
use crate::html;
use crate::source::{Access, Edit, Fault, Now, Place, Remote, Sort, day, escape, lately, state_by_name, target};
use crate::web::Address;

/// What the addresses of its items have in common.
pub const MARK: &str = ".wrike.com/";
const FOLDER: &str = "https://www.wrike.com/folder#";
/// Where Wrike keeps its customers. Nobody has to know their place.
const HOMES: [&str; 3] = ["www.wrike.com", "app-us2.wrike.com", "app-eu.wrike.com"];
/// More than this makes the address of a question too long.
const AT_ONCE: usize = 100;
const MAX: usize = 5_000;

/// Every place where the account may be. The likeliest comes first.
pub fn servers(typed: &str) -> Result<Vec<String>, String> {
    let (scheme, rest) = typed.split_once("://").unwrap_or(("https", typed));
    let place = rest.split(['/', '?', '#']).next().unwrap_or_default().to_lowercase();
    let url = format!("{}://{place}", scheme.to_lowercase());
    if Address::new(&url).is_some_and(|a| a.is_here()) {
        return Ok(vec![url]);
    }
    if !place.is_empty() && place != "wrike.com" && !place.ends_with(".wrike.com") {
        return Err("This is not an address of Wrike.".into());
    }
    let own = Some(place.as_str()).filter(|p| !matches!(*p, "" | "wrike.com" | "login.wrike.com"));
    let mut out: Vec<&str> = own.into_iter().collect();
    out.extend(HOMES.iter().filter(|h| Some(**h) != own));
    Ok(out.into_iter().map(|h| format!("https://{h}")).collect())
}

fn data(answer: &Value) -> impl Iterator<Item = &Value> {
    answer["data"].as_array().into_iter().flatten()
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

fn texts(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_owned).collect()
}

fn name(contact: &Value) -> String {
    format!("{} {}", text(&contact["firstName"]), text(&contact["lastName"])).trim().to_owned()
}

fn joined(ids: &[String]) -> String {
    ids.iter().map(|i| escape(i)).collect::<Vec<_>>().join(",")
}

pub fn user(access: &Access) -> Result<String, Fault> {
    let me = access.get("/api/v4/contacts?me=true")?;
    Ok(data(&me).next().map(name).unwrap_or_default())
}

/// All pages of an answer.
fn pages(access: &Access, path: &str, limit: usize) -> Result<Vec<Value>, Fault> {
    let mut out: Vec<Value> = Vec::new();
    let mut token = String::new();
    loop {
        let answer = access.get(&format!("/api/v4{path}&pageSize=1000{token}"))?;
        out.extend(data(&answer).cloned());
        if out.len() > limit {
            return Err(Fault::Other(format!("There are more than {limit} items. Choose a smaller project.")));
        }
        match answer["nextPageToken"].as_str() {
            Some(next) => token = format!("&nextPageToken={}", escape(next)),
            None => return Ok(out),
        }
    }
}

fn place(folder: &Value) -> Place {
    let about = if folder["project"].is_object() { "Project" } else { "Folder" };
    Place { id: format!("folders/{}", text(&folder["id"])), name: text(&folder["title"]), about: about.into(), parts: false }
}

/// Open projects, and the spaces that hold them.
pub fn places(access: &Access) -> Result<Vec<Place>, Fault> {
    let (projects, spaces) = std::thread::scope(|scope| {
        let spaces = scope.spawn(|| access.get("/api/v4/spaces"));
        (pages(access, "/folders?project=true", 100_000), spaces.join().unwrap_or(Err(Fault::Missing)))
    });
    let open = |p: &&Value| !matches!(p["project"]["status"].as_str(), Some("Completed" | "Cancelled"));
    let mut out: Vec<Place> = projects?.iter().filter(open).map(place).collect();
    // Some accounts have none.
    let spaces = spaces.unwrap_or_default();
    out.extend(data(&spaces).map(|s| Place { id: format!("spaces/{}", text(&s["id"])), name: text(&s["title"]), about: "Space".into(), parts: false }));
    Ok(out)
}

/// The project or folder on a page in the browser.
pub fn find(access: &Access, link: &str) -> Result<Place, Fault> {
    let digits = |from: &str| Some(from.chars().take_while(char::is_ascii_digit).collect::<String>()).filter(|n| !n.is_empty());
    let after = |mark: &str| link.split_once(mark).and_then(|p| digits(p.1));
    let number = ["open.htm?id=", "/folder/", "folderId=", "/space/"].iter().find_map(|m| after(m));
    let number = number.ok_or(Fault::Other("This address does not lead to a project. In Wrike, choose Copy Link on the project itself.".into()))?;
    let answer = access.get(&format!("/api/v4/folders?permalink={}", escape(&format!("https://www.wrike.com/open.htm?id={number}"))))?;
    data(&answer).next().map(place).ok_or(Fault::Missing)
}

/// The name that the interface uses lies at the end of our addresses.
fn id_in(url: &str) -> Option<&str> {
    url.split_once('#').map(|p| p.1).filter(|id| !id.is_empty() && !is_folder(url))
}

/// Folders do not have a page of their own in here, and nothing about them is sent.
pub fn is_folder(url: &str) -> bool {
    url.starts_with(FOLDER)
}

fn url_of(task: &Value) -> String {
    let link = task["permalink"].as_str().filter(|l| Address::new(l).is_some_and(|a| a.secure && a.host.ends_with(".wrike.com")));
    format!("{}#{}", link.and_then(|l| l.split('#').next()).unwrap_or("https://www.wrike.com/task"), text(&task["id"]))
}

/// The states of a workflow in their order, and what they mean.
fn meanings(workflow: &Value) -> Vec<(String, Option<State>)> {
    let mut first = true;
    let mut out = Vec::new();
    for one in workflow["customStatuses"].as_array().into_iter().flatten() {
        let state = match one["group"].as_str().unwrap_or_default() {
            "Active" => {
                let start = first && one["hidden"] != true;
                first &= !start;
                let review = state_by_name(one["name"].as_str().unwrap_or_default()) == Some(State::Review);
                Some(if review { State::Review } else if start { State::ToDo } else { State::Doing })
            }
            "Completed" => Some(State::Done),
            "Deferred" => Some(State::ToDo),
            _ => None,
        };
        out.push((text(&one["id"]), state));
    }
    out
}

fn state_of(task: &Value, states: &HashMap<String, Option<State>>) -> Option<State> {
    match task["status"].as_str().unwrap_or("Active") {
        // In the bin.
        _ if task["scope"].as_str().is_some_and(|s| s.starts_with("Rb")) => None,
        "Completed" => Some(State::Done),
        "Cancelled" => None,
        "Deferred" => Some(State::ToDo),
        _ => Some(task["customStatusId"].as_str().and_then(|s| states.get(s).copied()?).unwrap_or_default()),
    }
}

/// The folders inside one, without the others that the service adds to the answer.
fn inside<'a>(tree: &'a Value, own: &str) -> HashMap<String, &'a Value> {
    let all: HashMap<String, &Value> = data(tree).map(|f| (text(&f["id"]), f)).collect();
    let special = |f: &&&Value| !f["scope"].as_str().is_some_and(|s| s.starts_with("Rb") || s == "WsRoot");
    let Some(root) = all.get(own) else { return all.iter().filter(|(_, f)| special(f)).map(|(id, f)| (id.clone(), *f)).collect() };
    let mut out = HashMap::new();
    let mut next = texts(&root["childIds"]);
    while let Some(id) = next.pop() {
        if let Some(folder) = all.get(&id).filter(|_| id != own)
            && out.insert(id, *folder).is_none()
        {
            next.extend(texts(&folder["childIds"]));
        }
    }
    out
}

pub fn pull(access: &Access, id: &str, everything: bool, known: &[String]) -> Result<Vec<Remote>, Fault> {
    let Some((kind @ ("folders" | "spaces"), own)) = id.split_once('/') else { return Err(Fault::Missing) };
    let root = escape(own);
    let fields = escape(&json!(["description", "responsibleIds", "parentIds", "superTaskIds", "subTaskIds", "dependencyIds"]).to_string());
    let path = |more: &str| format!("/{kind}/{root}/tasks?descendants=true&subTasks=true&fields={fields}{more}");
    let which = if everything {
        vec![path("")]
    } else {
        let lately = json!({ "start": format!("{}T00:00:00Z", lately()) }).to_string();
        vec![path(&format!("&status={}", escape(r#"["Active","Deferred"]"#))), path(&format!("&status={}&completedDate={}", escape(r#"["Completed"]"#), escape(&lately)))]
    };
    let (tasks, tree, workflows) = std::thread::scope(|scope| {
        let tree = scope.spawn(|| access.get(&format!("/api/v4/{kind}/{root}/folders")));
        let workflows = scope.spawn(|| access.get("/api/v4/workflows"));
        (access.all(&which, |path| pages(access, path, MAX)), tree.join().unwrap_or(Err(Fault::Missing)), workflows.join().unwrap_or(Err(Fault::Missing)))
    });
    let mut asked: HashSet<String> = HashSet::new();
    let mut tasks: Vec<Value> = tasks?.into_iter().flatten().filter(|t| asked.insert(text(&t["id"]))).collect();
    let tree = tree?;
    // Only the names of states need it.
    let states: HashMap<String, Option<State>> = data(&workflows.unwrap_or_default()).flat_map(meanings).collect();

    // What the board has already, and steps of open work that are finished.
    let mut next: Vec<String> = known.iter().filter(|u| u.contains(MARK)).filter_map(|u| id_in(u)).map(str::to_owned).collect();
    next.extend(tasks.iter().flat_map(|t| texts(&t["subTaskIds"])));
    for _ in 0..5 {
        next.retain(|id| asked.insert(id.clone()));
        if next.is_empty() {
            break;
        }
        let chunks: Vec<&[String]> = next.chunks(AT_ONCE).collect();
        let answers = access.all(&chunks, |ids| match access.get(&format!("/api/v4/tasks/{}", joined(ids))) {
            // One of them may not be seen any more. The others are not lost for that.
            Err(Fault::Missing | Fault::Other(_)) => Ok(Value::Null),
            other => other,
        })?;
        let more: Vec<Value> = answers.iter().flat_map(data).cloned().collect();
        next = more.iter().flat_map(|t| texts(&t["subTaskIds"])).collect();
        tasks.extend(more);
    }

    let unique = |name: &str| {
        let mut all: Vec<String> = tasks.iter().flat_map(|t| texts(&t[name])).collect();
        all.sort();
        all.dedup();
        all
    };
    let details = |path: &str, ids: Vec<String>| {
        let chunks: Vec<&[String]> = ids.chunks(AT_ONCE).collect();
        access.all(&chunks, |ids| access.get(&format!("/api/v4/{path}/{}", joined(ids))))
    };
    let people: HashMap<String, String> = details("contacts", unique("responsibleIds"))?.iter().flat_map(data).map(|c| (text(&c["id"]), name(c))).collect();
    let mut after: HashMap<String, Vec<String>> = HashMap::new();
    for one in details("dependencies", unique("dependencyIds"))?.iter().flat_map(data).filter(|d| d["relationType"] == "FinishToStart") {
        after.entry(text(&one["successorId"])).or_default().push(text(&one["predecessorId"]));
    }

    let folders = inside(&tree, own);
    let mut above: HashMap<String, String> = HashMap::new();
    for (id, folder) in &folders {
        for child in texts(&folder["childIds"]) {
            above.entry(child).or_insert_with(|| id.clone());
        }
    }
    let folder_of = |task: &Value| texts(&task["parentIds"]).into_iter().find(|p| folders.contains_key(p));
    // Only folders that hold something.
    let mut used: HashSet<String> = HashSet::new();
    for task in &tasks {
        let mut next = folder_of(task);
        while let Some(folder) = next.filter(|f| used.insert(f.clone())) {
            next = above.get(&folder).cloned();
        }
    }

    let mut out: Vec<Remote> = Vec::new();
    for folder in data(&tree).filter(|f| used.contains(f["id"].as_str().unwrap_or_default())) {
        let id = text(&folder["id"]);
        let state = Some(State::ToDo);
        out.push(Remote { url: format!("{FOLDER}{id}"), sort: Sort::Group, title: text(&folder["title"]), state, parent: above.get(&id).cloned(), id, ..Default::default() });
    }
    let steps: HashMap<String, String> = tasks.iter().flat_map(|t| texts(&t["subTaskIds"]).into_iter().map(|s| (s, text(&t["id"])))).collect();
    tasks.sort_by_key(|t| text(&t["priority"]));
    for task in &tasks {
        let id = text(&task["id"]);
        let work = texts(&task["superTaskIds"]).into_iter().next().or_else(|| steps.get(&id).cloned());
        let sort = match () {
            () if work.is_some() => Sort::Step,
            () if task["dates"]["type"] == "Milestone" => Sort::Milestone,
            () => Sort::Work,
        };
        let who: Vec<String> = texts(&task["responsibleIds"]).iter().filter_map(|p| people.get(p)).filter(|n| !n.is_empty()).cloned().collect();
        out.push(Remote {
            url: url_of(task),
            sort,
            title: text(&task["title"]),
            text: html::any(&text(&task["description"])),
            state: state_of(task, &states),
            who: Some(who.join(", ")).filter(|w| !w.is_empty()),
            due: day(&task["dates"]["due"]),
            parent: work.or_else(|| folder_of(task)),
            after: after.remove(&id).unwrap_or_default(),
            partial: task["description"].is_null(),
            id,
            ..Default::default()
        });
    }
    Ok(out)
}

// ---- Changes

/// Everything goes into the address, also for a change.
fn question(parts: &[(&str, String)]) -> String {
    parts.iter().map(|(name, value)| format!("{name}={}", escape(value))).collect::<Vec<_>>().join("&")
}

pub fn send(access: &Access, url: &str, seen: &str, edit: &Edit) -> Result<Option<State>, Fault> {
    let id = escape(id_in(url).filter(|_| url.contains(MARK)).ok_or(Fault::Missing)?);
    let answer = access.get(&format!("/api/v4/tasks/{id}"))?;
    let task = data(&answer).next().ok_or(Fault::Missing)?;
    let workflows = if edit.state.is_some() { access.get("/api/v4/workflows")? } else { Value::Null };
    let all: HashMap<String, Option<State>> = data(&workflows).flat_map(meanings).collect();
    let state = state_of(task, &all);
    Now { title: text(&task["title"]), state, due: day(&task["dates"]["due"]) }.check(seen, edit)?;

    let mut parts: Vec<(&str, String)> = Vec::new();
    parts.extend(edit.title.as_ref().map(|t| ("title", t.clone())));
    let mut counts = None;
    if let Some(wanted) = edit.state {
        // Only a state of the workflow that the task has.
        let fits = |w: &&Value| w["customStatuses"].as_array().into_iter().flatten().any(|s| s["id"] == task["customStatusId"]);
        let workflow = data(&workflows).find(fits).ok_or(Fault::Other("Wrike does not say which states this task can have.".into()))?;
        let usable = |id: &str| workflow["customStatuses"].as_array().into_iter().flatten().any(|s| s["id"] == id && s["hidden"] != true && s["group"] != "Deferred");
        let choice: Vec<(String, Option<State>)> = meanings(workflow).into_iter().filter(|s| usable(&s.0)).collect();
        let (to, means) = target(&choice, wanted).ok_or(Fault::Other(format!("This workflow in Wrike has no state like {}.", wanted.name())))?;
        counts = Some(means);
        parts.extend((state != Some(means)).then(|| ("customStatus", to.clone())));
    }
    if let Some(due) = edit.due {
        let old = &task["dates"];
        let dates = match due {
            None => json!({ "type": "Backlog" }),
            Some(due) => {
                let due = format!("{due}{}", old["due"].as_str().and_then(|d| d.get(10..)).unwrap_or_default());
                match old["start"].as_str() {
                    _ if old["type"] == "Milestone" => json!({ "type": "Milestone", "due": due }),
                    // It would be lost otherwise.
                    Some(start) => json!({ "type": "Planned", "start": start, "due": due }),
                    None => json!({ "type": "Planned", "due": due }),
                }
            }
        };
        parts.push(("dates", dates.to_string()));
    }
    if !parts.is_empty() {
        access.ask("PUT", &format!("/api/v4/tasks/{id}?{}", question(&parts)), None)?;
    }
    Ok(counts)
}

/// Create a new task in its first state. Returns its address.
pub fn create(access: &Access, source: &str, item: &Item, parent: Option<&str>) -> Result<String, Fault> {
    let own = source.split_once('/').map_or(source, |p| p.1);
    let folder = parent.and_then(|p| p.strip_prefix(FOLDER)).unwrap_or(own);
    let mut page = item.text.trim().to_owned();
    if !item.points.is_empty() {
        page += &format!("\n\nDone when\n\n{}", item.points.iter().map(|(_, p)| format!("- {p}\n")).collect::<String>());
    }
    let mut parts = vec![("title", item.title.clone())];
    if !page.trim().is_empty() {
        parts.push(("description", html::from_markdown(&page)));
    }
    if let Some(due) = item.due {
        parts.push(("dates", json!({ "type": "Planned", "due": due.to_string() }).to_string()));
    }
    let answer = access.ask("POST", &format!("/api/v4/folders/{}/tasks?{}", escape(folder), question(&parts)), None)?;
    data(&answer).next().map(url_of).ok_or(Fault::Other("Wrike did not say where the new task is.".into()))
}

#[cfg(test)]
pub mod tests {
    use std::sync::Mutex;

    use chrono::NaiveDate;

    use super::*;
    use crate::source::{Service, marks, unescape};
    use crate::web::tests::{Asked, pretend};

    fn task(id: &str, title: &str, status: &str, custom: &str, more: Value) -> Value {
        let number = id.trim_start_matches(|c: char| !c.is_ascii_digit());
        let mut task = json!({ "id": id, "title": title, "status": status, "customStatusId": custom, "permalink": format!("https://www.wrike.com/open.htm?id={number}"), "scope": "WsTask", "priority": id, "dates": { "type": "Backlog" }, "description": "", "parentIds": ["ROOT"], "superTaskIds": [], "subTaskIds": [], "responsibleIds": [], "dependencyIds": [] });
        task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        task
    }

    /// One project with folders inside it. Everything is made up, and changes are kept.
    pub fn company() -> impl Fn(&Asked) -> (u16, String) + Send + 'static {
        let all = Mutex::new(vec![
            task("T1", "Load the visits", "Active", "S2", json!({ "parentIds": ["F2"], "responsibleIds": ["U1", "U2"], "subTaskIds": ["T4"], "dates": { "type": "Planned", "start": "2027-01-11T09:00:00", "due": "2027-01-15T17:00:00" }, "description": "Read <b>both</b> files.<br>Twice." })),
            task("T2", "Plot every week", "Active", "S3", json!({ "parentIds": ["ROOT", "WS"], "dependencyIds": ["D1"] })),
            task("T3", "Report is out", "Active", "S1", json!({ "dates": { "type": "Milestone", "due": "2027-01-31T17:00:00" } })),
            task("T4", "Find the files", "Completed", "S4", json!({ "parentIds": [], "superTaskIds": ["T1"] })),
            task("T5", "Not wanted", "Cancelled", "S5", json!({})),
            task("T6", "Ask for the files", "Completed", "S4", json!({})),
        ]);
        move |asked| answer(asked, &mut all.lock().unwrap())
    }

    fn answer(asked: &Asked, all: &mut Vec<Value>) -> (u16, String) {
        if !asked.headers.contains(&"Authorization: Bearer right".to_owned()) {
            return (401, json!({ "error": "not_authorized", "errorDescription": "Access token is unknown or invalid" }).to_string());
        }
        let (method, line) = asked.line.split_once(' ').unwrap();
        let line = line.strip_prefix("/api/v4").unwrap();
        let (path, query) = line.split_once('?').unwrap_or((line, ""));
        let given: HashMap<String, String> = query.split('&').filter_map(|p| p.split_once('=')).map(|(n, v)| (n.to_owned(), unescape(v))).collect();
        if method != "GET" {
            let change = |at: &mut Value| {
                for (name, value) in &given {
                    match name.as_str() {
                        "customStatus" => {
                            at["customStatusId"] = json!(value);
                            at["status"] = json!(if value == "S4" { "Completed" } else { "Active" });
                        }
                        "dates" => at["dates"] = serde_json::from_str(value).unwrap(),
                        _ => at[name] = json!(value),
                    }
                }
                json!({ "data": [at] }).to_string()
            };
            if let (Some(id), "PUT") = (path.strip_prefix("/tasks/"), method) {
                return (200, change(all.iter_mut().find(|t| t["id"] == id).unwrap()));
            }
            let folder = path.strip_prefix("/folders/").and_then(|p| p.strip_suffix("/tasks")).filter(|_| method == "POST").unwrap();
            let mut new = task(&format!("T{}", all.len() + 1), "", "Active", "S1", json!({ "parentIds": [folder] }));
            let said = change(&mut new);
            all.push(new);
            return (200, said);
        }
        let some = |fits: &dyn Fn(&Value) -> bool| json!({ "kind": "tasks", "data": all.iter().filter(|t| fits(t)).collect::<Vec<_>>() });
        let answer = match (path, query) {
            ("/contacts", "me=true") => json!({ "data": [{ "id": "U1", "firstName": "Ana", "lastName": "Reyes", "me": true }] }),
            ("/contacts/U1,U2", _) => json!({ "data": [{ "id": "U1", "firstName": "Ana", "lastName": "Reyes" }, { "id": "U2", "firstName": "Bo", "lastName": "Li" }] }),
            ("/spaces", _) => json!({ "data": [{ "id": "SP1", "title": "Data Science" }] }),
            ("/folders", "permalink=https%3A%2F%2Fwww.wrike.com%2Fopen.htm%3Fid%3D55") => json!({ "data": [{ "id": "F9", "title": "Ideas" }] }),
            ("/folders", q) if q.contains("nextPageToken=two") => json!({ "data": [{ "id": "OLD", "title": "Old", "project": { "status": "Completed" } }] }),
            ("/folders", q) if q.contains("project=true") => json!({ "nextPageToken": "two", "data": [{ "id": "ROOT", "title": "Flu Watch", "project": { "status": "Green" } }] }),
            // It adds the top of the account and the bin.
            ("/folders/ROOT/folders", _) => json!({ "kind": "folderTree", "data": [{ "id": "WS", "title": "Root", "scope": "WsRoot", "childIds": ["ROOT", "F1"] }, { "id": "ROOT", "title": "Flu Watch", "childIds": ["F1", "F3"] }, { "id": "F1", "title": "Phase 1", "childIds": ["F2"] }, { "id": "F2", "title": "Data", "childIds": [] }, { "id": "F3", "title": "Empty", "childIds": [] }, { "id": "RB", "title": "Recycle Bin", "scope": "RbRoot", "childIds": [] }] }),
            ("/folders/ROOT/tasks", _) => match given.get("status").map(String::as_str) {
                Some(r#"["Completed"]"#) => {
                    assert_eq!(given["completedDate"], format!("{{\"start\":\"{}T00:00:00Z\"}}", lately()));
                    some(&|t| t["id"] == "T6")
                }
                Some(_) => some(&|t| t["status"] == "Active"),
                None => some(&|_| true),
            },
            ("/workflows", _) => json!({ "data": [{ "customStatuses": [{ "id": "S0", "name": "Old", "group": "Active", "hidden": true }, { "id": "S1", "name": "New", "group": "Active", "hidden": false }, { "id": "S2", "name": "Cooking", "group": "Active" }, { "id": "S3", "name": "In Review", "group": "Active" }, { "id": "S4", "name": "Completed", "group": "Completed" }] }] }),
            ("/dependencies/D1", _) => json!({ "data": [{ "id": "D1", "predecessorId": "T1", "successorId": "T2", "relationType": "FinishToStart" }] }),
            (one, _) if one.starts_with("/tasks/") => some(&|t| one["/tasks/".len()..].split(',').any(|i| t["id"] == i)),
            _ => return (404, json!({ "error": "resource_not_found", "errorDescription": "Nothing here" }).to_string()),
        };
        (200, answer.to_string())
    }

    #[test]
    fn a_project_is_read_with_its_folders() {
        let (url, asked) = pretend(company());
        let access = Access::new(Service::Wrike, &url, "right");
        assert_eq!(user(&access).unwrap(), "Ana Reyes");
        let all = places(&access).unwrap();
        assert_eq!(all.iter().map(|p| (p.id.as_str(), p.about.as_str())).collect::<Vec<_>>(), [("folders/ROOT", "Project"), ("spaces/SP1", "Space")]);
        assert_eq!(find(&access, "https://www.wrike.com/workspace.htm?acc=1#/folder/55/list").unwrap().name, "Ideas");
        assert!(find(&access, "https://www.wrike.com/dashboard").is_err());

        let known = ["https://www.wrike.com/open.htm?id=5#T5".to_owned(), "https://www.wrike.com/folder#F3".into()];
        let all = pull(&access, "folders/ROOT", false, &known).unwrap();
        let line = |r: &Remote| (r.title.clone(), r.sort, r.state, r.parent.clone().unwrap_or_default());
        assert_eq!(all.iter().map(line).collect::<Vec<_>>(), [
            ("Phase 1".to_owned(), Sort::Group, Some(State::ToDo), String::new()),
            ("Data".into(), Sort::Group, Some(State::ToDo), "F1".into()),
            ("Load the visits".into(), Sort::Work, Some(State::Doing), "F2".into()),
            ("Plot every week".into(), Sort::Work, Some(State::Review), String::new()),
            ("Report is out".into(), Sort::Milestone, Some(State::ToDo), String::new()),
            ("Find the files".into(), Sort::Step, Some(State::Done), "T1".into()),
            ("Not wanted".into(), Sort::Work, None, String::new()),
            ("Ask for the files".into(), Sort::Work, Some(State::Done), String::new()),
        ]);
        let one = &all[2];
        assert_eq!((one.who.as_deref(), one.text.as_str(), one.due.unwrap().to_string()), (Some("Ana Reyes, Bo Li"), "Read both files.\nTwice.", "2027-01-15".into()));
        assert_eq!((one.url.as_str(), &all[3].after[..]), ("https://www.wrike.com/open.htm?id=1#T1", &["T1".to_owned()][..]));
        assert!(asked.lock().unwrap().iter().all(|a| a.line.starts_with("GET ")), "reading changes nothing");
        assert_eq!(places(&Access::new(Service::Wrike, &url, "wrong")).unwrap_err(), Fault::SignIn);
    }

    #[test]
    fn changes_keep_what_the_user_did_not_touch() {
        let (url, asked) = pretend(company());
        let access = Access::new(Service::Wrike, &url, "right");
        let mut item = Item { title: "Load the visits".into(), state: State::Doing, due: NaiveDate::from_ymd_opt(2027, 1, 15), ..Default::default() };
        let page = "https://www.wrike.com/open.htm?id=1#T1";
        let edit = Edit { title: Some("Load & check".into()), state: Some(State::Done), due: Some(NaiveDate::from_ymd_opt(2027, 1, 20)) };
        assert_eq!(send(&access, page, &marks(&item).join(" "), &edit), Ok(Some(State::Done)));
        let now = access.get("/api/v4/tasks/T1").unwrap()["data"][0].clone();
        assert_eq!((&now["title"], &now["customStatusId"], &now["dates"]), (&json!("Load & check"), &json!("S4"), &json!({ "type": "Planned", "start": "2027-01-11T09:00:00", "due": "2027-01-20T17:00:00" })));
        // Someone else was faster.
        assert_eq!(send(&access, page, &marks(&item).join(" "), &Edit { state: Some(State::Review), ..Default::default() }), Err(Fault::Changed));
        item.title = "Plot every week".into();
        assert_eq!(send(&access, "https://www.wrike.com/open.htm?id=2#T2", &marks(&item).join(" "), &Edit { title: Some("Plot".into()), ..Default::default() }), Ok(None));

        let new = Item { title: "Draw a map".into(), text: "One for *each* county".into(), points: vec![(false, "It has a legend".into())], ..Default::default() };
        let made = create(&access, "folders/ROOT", &new, Some("https://www.wrike.com/folder#F2")).unwrap();
        let there = pull(&access, "folders/ROOT", false, &[]).unwrap().into_iter().find(|r| r.url == made).unwrap();
        assert_eq!((there.title.as_str(), there.parent.as_deref(), there.state), ("Draw a map", Some("F2"), Some(State::ToDo)));
        assert!(there.text.contains("One for *each* county") && there.text.contains("- It has a legend"), "{}", there.text);
        assert_eq!(asked.lock().unwrap().iter().filter(|a| !a.line.starts_with("GET ")).count(), 3);
    }

    #[test]
    fn a_key_only_goes_to_wrike() {
        assert_eq!(servers("").unwrap(), ["https://www.wrike.com", "https://app-us2.wrike.com", "https://app-eu.wrike.com"]);
        assert_eq!(servers("https://app-eu.wrike.com/workspace.htm#x").unwrap()[0], "https://app-eu.wrike.com");
        assert_eq!(servers("login.wrike.com").unwrap()[0], "https://www.wrike.com");
        for wrong in ["wrike.example.org", "https://evilwrike.com/", "https://www.wrike.com.example.org"] {
            assert!(servers(wrong).is_err(), "{wrong}");
        }
    }
}
