//! Plans and card walls in TeamDynamix.
//!
//! Its interface differs a little between versions, and not all of it could be looked up. So this reads
//! whatever is there under any of the likely names, and does without the rest.

use std::collections::{HashMap, HashSet};

use chrono::NaiveDate;
use serde_json::{Value, json};

use crate::board::State;
use crate::html;
use crate::source::{Access, Edit, Fault, Now, Place, Remote, Service, Sort, day, read, state_by_name, target};
use crate::web;

/// The address of the interface, from any page of TeamDynamix.
pub fn servers(typed: &str) -> Vec<String> {
    let (scheme, rest) = typed.split_once("://").unwrap_or(("https", typed));
    let mut parts = rest.split(['/', '?', '#']);
    let host = parts.next().unwrap_or_default().to_lowercase();
    // The place for trying things out has pages of its own.
    let sandbox = parts.next().is_some_and(|p| p.to_uppercase().starts_with("SBTD"));
    vec![format!("{}://{host}/{}TDWebApi", scheme.to_lowercase(), if sandbox { "SB" } else { "" })]
}

/// The page that shows the token of somebody who signs in with the company's account.
pub fn token_page(typed: &str) -> Option<String> {
    let page = format!("{}/api/auth/loginsso", servers(typed.trim()).pop()?);
    web::Address::new(&page).filter(|a| a.secure && a.host.contains('.')).map(|_| page)
}

/// Whether this is the number of an organisation, which signs in with a key instead of a password.
fn is_organisation(name: &str) -> bool {
    let parts: Vec<&str> = name.split('-').collect();
    parts.iter().map(|p| p.len()).eq([8, 4, 4, 4, 12]) && parts.iter().all(|p| p.chars().all(|c| c.is_ascii_hexdigit()))
}

/// Get in with a token, or get one for the name and the password of a service account. Tokens last for a day.
pub fn open(server: &str, key: &str) -> Result<Access, Fault> {
    let Some((name, secret)) = key.split_once('\n') else { return Ok(Access::new(Service::Tdx, server, key.trim())) };
    let (path, body) = if is_organisation(name) { ("loginadmin", json!({ "BEID": name, "WebServicesKey": secret })) } else { ("login", json!({ "UserName": name, "Password": secret })) };
    let reply = web::send("POST", &format!("{server}/api/auth/{path}"), &[("Content-Type", "application/json")], body.to_string().as_bytes(), 60);
    let reply = reply.map(|mut r| {
        // The answer is only the token, with or without quotes.
        let text = String::from_utf8_lossy(&r.body).trim().trim_matches('"').to_owned();
        r.body = Value::from(text).to_string().into_bytes();
        // A wrong password also counts as a question that makes no sense.
        r.status = if matches!(r.status, 400 | 403) { 401 } else { r.status };
        r
    });
    let token = read(Service::Tdx, reply)?;
    let token = token.as_str().filter(|t| t.split('.').count() == 3 && !t.contains(char::is_whitespace)).ok_or(Fault::SignIn)?;
    Ok(Access::new(Service::Tdx, server, token))
}

fn first<'a>(value: &'a Value, names: &[&str]) -> &'a Value {
    names.iter().map(|n| &value[n]).find(|v| !v.is_null()).unwrap_or(&Value::Null)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

pub fn user(access: &Access) -> Result<String, Fault> {
    match access.get("/api/auth/getuser") {
        Ok(who) => Ok(text(first(&who, &["FullName", "Name", "UserName"]))),
        // Older servers do not have this. The list of plans shows whether the token is good.
        Err(Fault::Missing) => access.get("/api/projects/list").map(|_| String::new()),
        Err(fault) => Err(fault),
    }
}

const WALL: i64 = 2;

fn is_card(task: &Value) -> bool {
    task["PlanType"].as_i64() == Some(WALL)
}

/// The plans of all projects that the account is a member of.
pub fn places(access: &Access) -> Result<Vec<Place>, Fault> {
    let answer = access.get("/api/projects/list")?;
    let plan = |p: &Value| {
        let (id, project) = (p["ID"].as_i64()?, p["ProjectID"].as_i64()?);
        let project_name = text(&p["ProjectName"]);
        let kind = if is_card(p) { "Card wall" } else { "Plan" };
        let about = if project_name.is_empty() { kind.to_owned() } else { format!("{project_name}  ·  {kind}") };
        Some(Place { id: format!("{project}/{id}"), name: text(first(p, &["Title", "Name"])), about, parts: false })
    };
    let all = answer.as_array().ok_or(Fault::Other("TeamDynamix did not answer with a list of plans.".into()))?;
    Ok(all.iter().filter_map(plan).collect())
}

/// What each list on a card wall means, from left to right: its name says it, or its place.
fn lists(answer: &Value) -> Vec<(i64, Option<State>)> {
    let mut all: Vec<&Value> = answer.as_array().into_iter().flatten().collect();
    all.sort_by_key(|l| first(l, &["Order", "SortOrder", "Position"]).as_i64().unwrap_or_default());
    let last = all.len().saturating_sub(1);
    let state = |i: usize, name: &str| state_by_name(name).unwrap_or(if i == 0 { State::ToDo } else if i == last { State::Done } else { State::Doing });
    all.iter().enumerate().filter_map(|(i, l)| Some((first(l, &["ID", "StatusID"]).as_i64()?, Some(state(i, first(l, &["Name", "Title"]).as_str().unwrap_or_default()))))).collect()
}

fn state_of(task: &Value, lists: &[(i64, Option<State>)]) -> State {
    let list = task["StatusID"].as_i64().filter(|_| is_card(task)).and_then(|s| lists.iter().find(|l| l.0 == s)?.1);
    // Without the lists, how far it is still says enough.
    list.unwrap_or(match task["PercentComplete"].as_f64().unwrap_or_default() {
        done if done >= 100.0 => State::Done,
        done if done > 0.0 => State::Doing,
        _ => State::ToDo,
    })
}

/// `Ana Reyes (100%); Bo Li (50%)`
fn people(task: &Value) -> Option<String> {
    let names: Vec<String> = match task["ResourcesNamesAndPercents"].as_str().filter(|n| !n.trim().is_empty()) {
        Some(all) => all.split(';').map(|n| n.rsplit_once('(').filter(|(_, end)| end.contains('%')).map_or(n, |p| p.0).trim().to_owned()).collect(),
        None => task["Resources"].as_array().into_iter().flatten().map(|r| text(first(r, &["Name", "FullName", "ItemTitle"]))).collect(),
    };
    Some(names.into_iter().filter(|n| !n.is_empty()).collect::<Vec<_>>().join(", ")).filter(|n| !n.is_empty())
}

/// What has to end before this starts, by number or by the place in the plan: `3, 5FS+2d, 7SS`.
fn before(task: &Value, by_place: &HashMap<String, i64>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for one in task["Predecessors"].as_array().into_iter().flatten() {
        out.extend(first(one, &["PredecessorTaskID", "PredecessorID"]).as_i64().map(|id| id.to_string()));
    }
    if out.is_empty() {
        for one in task["PredecessorsOutlineNumbersComplex"].as_str().unwrap_or_default().split([',', ';']).map(str::trim) {
            let place: String = one.chars().take_while(|c| c.is_ascii_digit() || *c == '.').collect();
            let kind = one[place.len()..].trim().to_uppercase();
            if !["SS", "FF", "SF"].iter().any(|k| kind.starts_with(k)) {
                out.extend(by_place.get(&place).map(|id| id.to_string()));
            }
        }
    }
    out
}

fn place_in_plan(task: &Value) -> Option<String> {
    let place = &task["OutlineNumber"];
    place.as_i64().map(|n| n.to_string()).or(place.as_str().map(str::to_owned)).filter(|p| !p.is_empty())
}

fn due_in(task: &Value) -> Option<NaiveDate> {
    day(first(task, &["EndDateUtc", "EndDate"]))
}

/// All tasks of a plan, and what the lists mean if it is a card wall.
fn tasks(access: &Access, project: &str, plan: &str) -> Result<(Vec<Value>, Vec<(i64, Option<State>)>), Fault> {
    let answer = access.get(&format!("/api/projects/{project}/plans/{plan}/tasks"))?;
    let Value::Array(mut tasks) = answer else { return Err(Fault::Other("TeamDynamix did not answer with a list of tasks.".into())) };
    tasks.retain(|t| t["ID"].is_i64());
    let lists = if tasks.iter().any(is_card) { lists(&access.get(&format!("/api/projects/{project}/boards/{plan}/lists")).unwrap_or_default()) } else { Vec::new() };
    Ok((tasks, lists))
}

pub fn pull(access: &Access, id: &str, known: &[String]) -> Result<Vec<Remote>, Fault> {
    let Some((project, plan)) = id.split_once('/').filter(|(a, b)| [a, b].iter().all(|n| n.parse::<i64>().is_ok())) else { return Err(Fault::Missing) };
    let (mut tasks, lists) = tasks(access, project, plan)?;
    if tasks.iter().all(|t| t["OutlineNumber"].is_i64()) {
        tasks.sort_by_key(|t| t["OutlineNumber"].as_i64());
    }
    let number = |t: &Value| t["ID"].as_i64().unwrap_or_default();
    let above = |t: &Value| t["ParentID"].as_i64().filter(|p| *p > 0);
    let parents: HashSet<i64> = tasks.iter().filter_map(above).collect();
    let cards: HashSet<i64> = tasks.iter().filter(|t| is_card(t)).map(number).collect();
    let by_place: HashMap<String, i64> = tasks.iter().filter_map(|t| Some((place_in_plan(t)?, number(t)))).collect();
    let start = format!("{}/api/projects/{project}/plans/{plan}/tasks/", access.server);
    let mut out: Vec<Remote> = Vec::new();
    for task in &tasks {
        let id = number(task);
        let sort = match () {
            () if is_card(task) && above(task).is_some_and(|p| cards.contains(&p)) => Sort::Step,
            () if is_card(task) => Sort::Work,
            () if parents.contains(&id) || task["IsParent"] == true => Sort::Group,
            () if task["IsMilestone"] == true => Sort::Milestone,
            () => Sort::Work,
        };
        out.push(Remote {
            id: id.to_string(),
            url: format!("{start}{id}"),
            sort,
            title: text(first(task, &["Title", "Name"])),
            text: html::any(&text(&task["Description"])),
            state: Some(state_of(task, &lists)),
            who: people(task),
            due: due_in(task),
            parent: above(task).map(|p| p.to_string()),
            after: before(task, &by_place),
            ..Default::default()
        });
    }
    // The plan was read as a whole, so what is missing from it does not exist any more.
    let there: HashSet<String> = out.iter().map(|r| r.url.clone()).collect();
    let missing = known.iter().filter(|u| u.starts_with(&start) && !there.contains(*u));
    out.extend(missing.map(|u| Remote { id: u[start.len()..].to_owned(), url: u.clone(), ..Default::default() }));
    Ok(out)
}

/// How far a task is, for a state. A plan has nothing else to say it with.
pub fn percent(state: State) -> u8 {
    match state {
        State::ToDo => 0,
        State::Doing | State::Review => 50,
        State::Done => 100,
    }
}

pub fn send(access: &Access, url: &str, seen: &str, edit: &Edit) -> Result<Option<State>, Fault> {
    // …/api/projects/7/plans/20/tasks/103
    let path = url.strip_prefix(&access.server).ok_or(Fault::Missing)?;
    let parts: Vec<&str> = path.split('/').collect();
    let ["", "api", "projects", project, "plans", plan, "tasks", id] = parts[..] else { return Err(Fault::Missing) };
    let (tasks, lists) = tasks(access, project, plan)?;
    let mut task = tasks.into_iter().find(|t| t["ID"].to_string() == id).ok_or(Fault::Missing)?;
    let state = state_of(&task, &lists);
    Now { title: text(first(&task, &["Title", "Name"])), state: Some(state), due: due_in(&task) }.check(seen, edit)?;

    let mut counts = None;
    let mut progress = None;
    let before = task.clone();
    if let Some(wanted) = edit.state {
        if is_card(&task) {
            let (list, means) = target(&lists, wanted).ok_or(Fault::Other(format!("This card wall has no list like {}.", wanted.name())))?;
            counts = Some(means);
            if means != state {
                task["StatusID"] = json!(list);
            }
        } else {
            let means = if wanted == State::Review { State::Doing } else { wanted };
            counts = Some(means);
            progress = (means != state).then(|| percent(means));
        }
    }
    if let Some(title) = &edit.title {
        task["Title"] = json!(title);
    }
    match edit.due {
        Some(Some(due)) => {
            // Only the day changes, and not the time, which may stand for another time zone.
            let name = if task["EndDateUtc"].is_null() && !task["EndDate"].is_null() { "EndDate" } else { "EndDateUtc" };
            let time = task[name].as_str().and_then(|d| d.get(10..)).unwrap_or("T00:00:00Z").to_owned();
            task[name] = json!(format!("{due}{time}"));
        }
        Some(None) => return Err(Fault::Other("TeamDynamix needs a day on which this ends.".into())),
        None => {}
    }
    if task != before {
        // The service checks the plan out for this, and in again.
        access.ask("POST", &format!("{path}/edit?notifyNewResources=false"), Some(&task))?;
    }
    if let Some(percent) = progress {
        let number = |text: &str| text.parse::<i64>().unwrap_or_default();
        let body = json!({ "ProjectId": number(project), "PlanId": number(plan), "TaskId": number(id), "PercentComplete": percent, "Comments": "" });
        access.ask("POST", &format!("{path}/feed"), Some(&body))?;
    }
    Ok(counts)
}

#[cfg(test)]
pub mod tests {
    use std::sync::Mutex;

    use super::*;
    use crate::board::Item;
    use crate::source::marks;
    use crate::web::tests::{Asked, pretend};

    const TOKEN: &str = "aaa.bbb.ccc";
    pub const ORGANISATION: &str = "0a1b2c3d-0000-1111-2222-333344445555";

    fn with(mut task: Value, more: Value) -> Value {
        task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        task
    }

    /// Two plans, made up from the names in the documentation. Changes are kept.
    pub fn company() -> impl Fn(&Asked) -> (u16, String) + Send + 'static {
        let task = |id: i64, place: i64, parent: i64, title: &str, percent: f64| json!({ "ID": id, "OutlineNumber": place, "ParentID": parent, "Title": title, "PercentComplete": percent, "PlanType": 1, "IsParent": false, "IsMilestone": false, "Description": null, "EndDateUtc": "0001-01-01T00:00:00" });
        let card = |id: i64, list: i64, parent: i64, title: &str| with(task(id, id, parent, title, 0.0), json!({ "PlanType": 2, "StatusID": list }));
        let plan = vec![
            with(task(103, 3, 101, "Clean", 0.0), json!({ "PredecessorsOutlineNumbersComplex": "2FS+2d, 9SS", "ResourcesNamesAndPercents": "Ana Reyes (100%); Bo Li (50%)" })),
            with(task(101, 1, 0, "Data", 40.0), json!({ "IsParent": true })),
            with(task(102, 2, 101, "Load", 100.0), json!({ "EndDateUtc": "2027-01-15T00:00:00Z", "Description": "Two files.\nBoth from Monday." })),
            with(task(104, 4, 0, "Report is out", 0.0), json!({ "IsMilestone": true, "EndDateUtc": "2027-01-31T00:00:00Z" })),
        ];
        let wall = vec![card(201, 31, 0, "A map"), card(202, 32, 0, "A letter"), card(203, 33, 0, "A page"), card(204, 34, 202, "Write it")];
        let all = Mutex::new([plan, wall]);
        move |asked| answer(asked, &mut all.lock().unwrap())
    }

    fn answer(asked: &Asked, plans: &mut [Vec<Value>; 2]) -> (u16, String) {
        let (method, path) = asked.line.split_once(' ').unwrap();
        let body: Value = serde_json::from_slice(&asked.body).unwrap_or_default();
        if path.starts_with("/TDWebApi/api/auth/login") {
            return match path {
                "/TDWebApi/api/auth/loginadmin" if body == json!({ "BEID": ORGANISATION, "WebServicesKey": "right" }) => (200, TOKEN.into()),
                "/TDWebApi/api/auth/login" if body == json!({ "UserName": "robot", "Password": "right" }) => (200, format!("\"{TOKEN}\"")),
                _ => (400, "Invalid username or password.".into()),
            };
        }
        if !asked.headers.contains(&format!("Authorization: Bearer {TOKEN}")) {
            return (401, String::new());
        }
        if method == "POST" {
            let (task, act) = path.rsplit_once('/').unwrap();
            let at = plans.iter_mut().flatten().find(|t| task.ends_with(&format!("/tasks/{}", t["ID"]))).unwrap();
            match act {
                "feed" => {
                    assert!(body["TaskId"] == at["ID"] && body["PlanId"] == 20);
                    at["PercentComplete"] = body["PercentComplete"].clone();
                }
                "edit?notifyNewResources=false" => *at = body,
                _ => return (404, String::new()),
            }
            return (200, at.to_string());
        }
        let answer = match path {
            "/TDWebApi/api/auth/getuser" => json!({ "FullName": "Ana Reyes" }),
            "/TDWebApi/api/projects/list" => json!([
                { "ID": 20, "ProjectID": 7, "ProjectName": "Flu Watch", "Title": "Main plan", "PlanType": 1 },
                { "ID": 21, "ProjectID": 7, "ProjectName": "Flu Watch", "Title": "Ideas", "PlanType": 2 }
            ]),
            "/TDWebApi/api/projects/7/plans/20/tasks" => json!(plans[0]),
            "/TDWebApi/api/projects/7/plans/21/tasks" => json!(plans[1]),
            "/TDWebApi/api/projects/7/boards/21/lists" => json!([{ "ID": 34, "Name": "Shipped", "Order": 4 }, { "ID": 31, "Name": "Ideas", "Order": 1 }, { "ID": 32, "Name": "Kitchen", "Order": 2 }, { "ID": 33, "Name": "In Review", "Order": 3 }]),
            _ => return (404, String::new()),
        };
        (200, answer.to_string())
    }

    fn line(r: &Remote) -> (String, Sort, Option<State>) {
        (r.title.clone(), r.sort, r.state)
    }

    #[test]
    fn a_plan_and_a_card_wall_are_read() {
        let (url, asked) = pretend(company());
        let server = format!("{url}/TDWebApi");
        let access = open(&server, &format!("{ORGANISATION}\nright")).unwrap();
        assert_eq!(user(&access).unwrap(), "Ana Reyes");
        let places = places(&access).unwrap();
        assert_eq!((places[0].id.as_str(), places[0].name.as_str(), places[1].about.as_str()), ("7/20", "Main plan", "Flu Watch  ·  Card wall"));

        let gone = format!("{server}/api/projects/7/plans/20/tasks/99");
        let other = format!("{server}/api/projects/7/plans/21/tasks/201");
        let all = pull(&access, "7/20", &[gone.clone(), other]).unwrap();
        assert_eq!(all.iter().map(line).collect::<Vec<_>>(), [
            ("Data".to_owned(), Sort::Group, Some(State::Doing)),
            ("Load".into(), Sort::Work, Some(State::Done)),
            ("Clean".into(), Sort::Work, Some(State::ToDo)),
            ("Report is out".into(), Sort::Milestone, Some(State::ToDo)),
            (String::new(), Sort::Work, None),
        ]);
        assert_eq!((all[1].due.unwrap().to_string(), all[1].text.as_str(), all[0].due), ("2027-01-15".into(), "Two files.\nBoth from Monday.", None));
        assert_eq!((all[2].who.as_deref(), &all[2].after[..], all[2].parent.as_deref()), (Some("Ana Reyes, Bo Li"), &["102".to_owned()][..], Some("101")));
        assert_eq!(all[4].url, gone);

        let all = pull(&access, "7/21", &[]).unwrap();
        assert_eq!(all.iter().map(line).collect::<Vec<_>>(), [
            ("A map".to_owned(), Sort::Work, Some(State::ToDo)),
            ("A letter".into(), Sort::Work, Some(State::Doing)),
            ("A page".into(), Sort::Work, Some(State::Review)),
            ("Write it".into(), Sort::Step, Some(State::Done)),
        ]);
        assert!(asked.lock().unwrap().iter().all(|a| a.line.starts_with("GET ") || a.line.starts_with("POST /TDWebApi/api/auth/")), "reading changes nothing");
    }

    #[test]
    fn progress_and_lists_are_changed_there() {
        let (url, asked) = pretend(company());
        let server = format!("{url}/TDWebApi");
        let access = open(&server, TOKEN).unwrap();
        let page = |plan: i64, id: i64| format!("{server}/api/projects/7/plans/{plan}/tasks/{id}");
        let seen = |title: &str, state: State| marks(&Item { title: title.into(), state, ..Default::default() }).join(" ");
        let to = |state: State| Edit { state: Some(state), ..Default::default() };
        // A plan only knows how far something is, so a review counts as work.
        assert_eq!(send(&access, &page(20, 103), &seen("Clean", State::ToDo), &to(State::Review)), Ok(Some(State::Doing)));
        assert_eq!(pull(&access, "7/20", &[]).unwrap()[2].state, Some(State::Doing));
        assert_eq!(send(&access, &page(20, 103), &seen("Clean", State::ToDo), &to(State::Done)), Err(Fault::Changed));
        assert_eq!(send(&access, &page(20, 103), &seen("Clean", State::Doing), &to(State::Done)), Ok(Some(State::Done)));
        let edit = Edit { title: Some("A big map".into()), state: Some(State::Review), due: Some(NaiveDate::from_ymd_opt(2027, 2, 1)) };
        assert_eq!(send(&access, &page(21, 201), &seen("A map", State::ToDo), &edit), Ok(Some(State::Review)));
        let map = pull(&access, "7/21", &[]).unwrap().remove(0);
        assert_eq!((map.title.as_str(), map.state, map.due), ("A big map", Some(State::Review), NaiveDate::from_ymd_opt(2027, 2, 1)));
        assert_eq!(send(&access, &page(21, 999), "", &edit), Err(Fault::Missing));
        assert_eq!(send(&access, "https://other.example.org/TDWebApi/api/projects/7/plans/21/tasks/201", "", &edit), Err(Fault::Missing));
        assert_eq!(asked.lock().unwrap().iter().filter(|a| a.line.starts_with("POST ")).count(), 3);
    }

    #[test]
    fn every_way_in_is_tried_as_it_should_be() {
        let (url, _) = pretend(company());
        let server = format!("{url}/TDWebApi");
        for good in ["robot\nright", TOKEN] {
            assert!(open(&server, good).and_then(|a| user(&a)).is_ok(), "{good}");
        }
        for bad in ["robot\nwrong", "old.old.old"] {
            assert_eq!(open(&server, bad).and_then(|a| user(&a)).unwrap_err(), Fault::SignIn, "{bad}");
        }
        assert_eq!(servers("https://Example.teamdynamix.com/TDNext/Home/Desktop/Default.aspx"), ["https://example.teamdynamix.com/TDWebApi"]);
        assert_eq!(servers("help.example.org/SBTDNext/"), ["https://help.example.org/SBTDWebApi"]);
        assert_eq!(token_page("help.example.org").as_deref(), Some("https://help.example.org/TDWebApi/api/auth/loginsso"));
        assert_eq!((token_page(""), token_page("http://help.example.org")), (None, None));
    }
}
