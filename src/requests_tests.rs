use super::*;
use crate::board::{self, Board, Kind, State};
use crate::delivery;
use crate::machine::tests::TempDir;
use crate::spec;

const STATEMENTS: [(&str, &str); 3] = [
    ("explicit", "The weekly report must show each caller's language."),
    ("derived", "The report must be complete every Monday at 8."),
    ("proposed", "The report must show when a language is missing."),
];

/// A request as the rules write it, after this many events and with these decisions.
fn drafted(id: &str) -> Value {
    let requirement = |(i, (origin, statement)): (usize, &(&str, &str))| {
        let n = format!("REQ-00{}", i + 1);
        json!({
            "id": n, "statement": statement, "original_statement": statement, "type": "Functional", "origin": origin, "priority": "High",
            "rationale": if *origin == "proposed" { "Gaps are easy to miss." } else { "" }, "employee_words": "The wish: “Languages in the report.”", "flags": [],
            "acceptance": [{"given": "a finished week", "when": "the report is made", "then": format!("{n} can be seen.")}], "decision": "pending", "review_note": "", "history": [],
        })
    };
    json!({
        "id": id, "org": "pretend", "created_at": "2026-12-25T10:15:00-0800", "requester": "Alex Morgan", "status": "drafted",
        "narrative": {"problem": "Our weekly report has no languages in it. Somebody copies them every Monday.", "wishlist": "A report that has each language in it."},
        "answers": {"Q1": {"value": "Member Services", "detail": ""}, "Q2": {"value": ["Email", "Spreadsheets"], "detail": ""}, "Q3": {"value": [], "detail": ""}, "Q4": {"value": "Sam Rivera", "detail": ""}},
        "classification": {"project_level": 4, "level_label": "Small change", "priority": "High"},
        "draft": {
            "summary": "The weekly report leaves out something that everybody needs.", "note": "", "requirements": STATEMENTS.iter().enumerate().map(requirement).collect::<Vec<_>>(),
            "open_issues": [{"question": "Where are the languages kept?", "why": "Nobody has said.", "owner": "Requester", "blocks": "REQ-001"}, {"question": "Who reads it?", "why": "", "owner": "", "blocks": []}],
        },
        "approval": null,
        "events": [{"at": "2026-12-25T10:15:00-0800", "type": "submitted", "actor": "Alex Morgan", "detail": ""}, {"at": "2026-12-25T10:16:00-0800", "type": "drafted", "actor": "a model", "detail": ""}],
    })
}

fn plan() -> Value {
    json!({
        "summary": "Add the languages to the weekly report.", "discovery": "Which table has the languages", "risks": [{"risk": "Some are missing.", "mitigation": "Show them as gaps."}],
        "policies": [{"id": "P1", "label": "Reporting policy", "page": 4, "text": "Something internal."}],
        "tasks": [
            {"n": 1, "title": "Find the languages", "goal": "The report can read them.", "requirements": [], "prepares": "REQ-001", "depends_on": [], "blocked_by": 1, "steps": ["Look", "Read"], "done_when": [], "policies": []},
            {"n": 2, "title": "Show the languages", "goal": "Everybody sees them.", "requirements": ["REQ-001", "REQ-002"], "prepares": [], "depends_on": 1, "blocked_by": [], "steps": "Add a column", "done_when": ["REQ-001: Given a finished week, when the report is made, then it is there."], "policies": "P1"},
        ],
    })
}

/// Read a check as the rules do, but only what these tests type.
fn understood(typed: &Value, old: &Value, new: usize) -> Result<Value, &'static str> {
    if typed["keep"] == true {
        return Ok(old.as_array().unwrap().iter().find(|o| o["id"] == typed["id"]).unwrap().clone());
    }
    let said = |name: &str| typed[name].as_str().unwrap().trim().to_owned();
    let id = if said("id").is_empty() { format!("A{new}") } else { said("id") };
    if typed["kind"] == "person" {
        return Ok(json!({"id": id, "kind": "person", "who": said("who"), "question": said("question")}));
    }
    let number = |text: &str| text.trim().parse::<f64>().map_or_else(|_| json!(text.trim()), |n| json!(n));
    let name = |text: &str| text.trim().to_lowercase().replace(' ', "_");
    if said("expect").is_empty() {
        return Err("the answer is empty. If there should be nothing, write: nothing");
    }
    let inputs: serde_json::Map<String, Value> = said("inputs").lines().filter_map(|l| l.split_once('=')).map(|(n, v)| (name(n), number(v))).collect();
    Ok(json!({"id": id, "kind": "example", "function": name(&said("name")), "inputs": inputs, "expect": number(&said("expect")), "tolerance": said("tolerance").parse().unwrap_or(0.0), "shown": typed["shown"]}))
}

/// Rules that are not written in R. They change the same files in the same way, and write down what they were asked.
pub struct Pretend {
    pub data: PathBuf,
    pub asked: Arc<Mutex<Vec<Value>>>,
}

impl Pretend {
    pub fn new(data: PathBuf) -> Self {
        fs::create_dir_all(&data).unwrap();
        Self { data, asked: Arc::default() }
    }

    pub fn put(&self, request: &Value) {
        fs::write(self.data.join(format!("{}.json", request["id"].as_str().unwrap())), request.to_string()).unwrap();
    }

    pub fn put_drafted(&self, id: &str) {
        self.put(&drafted(id));
    }

    pub fn file(&self, id: &str) -> Value {
        serde_json::from_slice(&fs::read(self.data.join(format!("{id}.json"))).unwrap()).unwrap()
    }

    pub fn ask(&self) -> Ask {
        let me = Self { data: self.data.clone(), asked: self.asked.clone() };
        Arc::new(move |question| me.answer(question))
    }

    fn answer(&self, question: &Value) -> Result<Value, String> {
        self.asked.lock().unwrap().push(question.clone());
        let id = question["id"].as_str().unwrap_or("RQ-20261225-101500-3fa9");
        let event = |file: &mut Value, what: &str, who: &str, detail: &str| file["events"].as_array_mut().unwrap().push(json!({"at": "2026-12-25T11:00:00-0800", "type": what, "actor": who, "detail": detail}));
        match question["verb"].as_str().unwrap() {
            "about" => {
                let one = |id: &str, about: &str, sort: &str, options: &[&str], needed: bool| json!({"qid": id, "key": about, "section": "Your work", "text": format!("What about {about}?"), "help": "", "type": sort, "options": options, "required": needed, "detail_options": if options.contains(&"Other") { vec!["Other"] } else { vec![] }, "detail_label": "Which one"});
                let questions = [
                    one("Q1", "department", "single", &["Member Services", "Claims", "Other"], true),
                    one("Q2", "systems", "multi", &["Email", "Spreadsheets", "Not sure"], true),
                    one("Q3", "rules", "text", &[], false),
                    one("Q4", "approver", "name", &[], true),
                ];
                return Ok(json!({"name": "pretend", "data": self.data, "model": "small:9b", "state": "ready", "questions": questions, "checks": true, "roles": ["Requester", "Business owner", "QA"]}));
            }
            "submit" => {
                if question["answers"]["Q4"]["value"][0] == "Nobody" {
                    return Ok(json!({"wrong": {"Q4": ["Nobody is not a name."]}}));
                }
                let mut file = drafted(id);
                file["requester"] = question["requester"].clone();
                (file["narrative"]["problem"], file["narrative"]["wishlist"]) = (question["problem"].clone(), question["wishlist"].clone());
                (file["answers"], file["follows"]) = (question["answers"].clone(), question["follows"].clone());
                (file["status"], file["draft"]) = ("drafting".into(), Value::Null);
                file["events"].as_array_mut().unwrap().pop();
                self.put(&file);
            }
            "draft" => {
                let mut file = self.file(id);
                (file["status"], file["draft"]) = ("drafted".into(), drafted(id)["draft"].clone());
                event(&mut file, "drafted", "a model", "");
                self.put(&file);
            }
            "review" => {
                let mut file = self.file(id);
                if file["events"].as_array().unwrap().len() as u64 != question["events"].as_u64().unwrap() {
                    return Err("Somebody else has changed this request. Look at it again, and then decide.".into());
                }
                let mut hints = Vec::new();
                for one in file["draft"]["requirements"].as_array_mut().unwrap() {
                    let choice = &question["decisions"][one["id"].as_str().unwrap()];
                    if choice.is_object() {
                        (one["decision"], one["statement"], one["review_note"]) = (choice["decision"].clone(), choice["statement"].clone(), choice["note"].clone());
                    }
                    if let Some(typed) = choice["checks"].as_array() {
                        if one["checks"].is_null() {
                            one["checks"] = json!([{"id": "A1", "kind": "person", "who": "Business owner", "question": "Can it be seen?"}]);
                        }
                        let read: Vec<_> = typed.iter().enumerate().map(|(i, c)| understood(c, &one["checks"], i + 1)).collect();
                        if let Some((i, why)) = read.iter().enumerate().find_map(|(i, c)| Some((i, c.clone().err()?))) {
                            return Ok(json!({"wrong": [{"requirement": one["id"], "check": i + 1, "why": why}]}));
                        }
                        one["checks"] = read.into_iter().flatten().collect();
                        hints = vec!["Agents can see every example of Pay. Add one that they can't see."];
                    }
                }
                if question["reviewer"] == "Refused" {
                    return Err("REQ-001 still quotes or names the employee.".into());
                }
                for name in ["follows", "replaces"].into_iter().filter(|n| !question[n].is_null()) {
                    file[name] = question[name].clone();
                }
                let who = question["reviewer"].as_str().unwrap();
                event(&mut file, "review_saved", who, "");
                if question["approve"] == true {
                    (file["status"], file["approval"]) = ("approved".into(), json!({"by": who, "at": "2026-12-25T11:00:00-0800"}));
                    event(&mut file, "approved", who, "");
                }
                self.put(&file);
                return Ok(json!({"id": id, "hints": hints}));
            }
            "plan" => {
                let mut file = self.file(id);
                file["plan"] = plan();
                event(&mut file, "plan written", "a model", "");
                self.put(&file);
            }
            "papers" => {
                let (mut files, mut next) = (Vec::new(), Some(id.to_owned()));
                while let Some(id) = next {
                    let file = self.file(&id);
                    files.push(json!({"id": id, "file": file["approval"]["handoff"], "seal": file["approval"]["handoff_sha256"], "tests": "# 45 hours are 2280\n"}));
                    next = file["follows"].as_str().map(str::to_owned);
                }
                return Ok(json!({"id": id, "files": files, "lost": []}));
            }
            _ => {
                let mut file = self.file(id);
                let said = |name: &str| question[name].as_str().unwrap();
                event(&mut file, said("event"), said("who"), said("detail"));
                self.put(&file);
            }
        }
        Ok(json!({"id": id}))
    }
}

const ID: &str = "RQ-20261225-101500-3fa9";

/// An approved request with two examples, one of which is kept from agents.
pub fn agreed(id: &str, follows: Option<&str>) -> Value {
    let mut file = drafted(id);
    let example = |id: &str, hours: u32, shown: bool| json!({"id": id, "kind": "example", "function": "pay", "inputs": {"hours": hours}, "expect": hours * 48, "shown": shown});
    for one in file["draft"]["requirements"].as_array_mut().unwrap() {
        (one["decision"], one["checks"]) = ("confirmed".into(), json!([example("A1", 45, true), example("A2", 77, false)]));
    }
    let handoff = json!({"request": id, "hidden": 77 * 48}).to_string();
    (file["status"], file["follows"], file["plan"]) = ("approved".into(), follows.into(), plan());
    file["approval"] = json!({"by": "Sam Rivera", "at": "2026-12-25T11:00:00-0800", "handoff_sha256": crate::delivery::seal(handoff.as_bytes()), "handoff": handoff});
    file
}

fn approved() -> Request {
    let mut file = drafted(ID);
    for (i, decision) in ["confirmed", "confirmed", "rejected"].iter().enumerate() {
        file["draft"]["requirements"][i]["decision"] = (*decision).into();
    }
    file["draft"]["requirements"][2]["review_note"] = "Too much for now".into();
    (file["status"], file["approval"], file["plan"]) = ("approved".into(), json!({"by": "Sam Rivera", "at": "2026-12-25T11:00:00-0800"}), plan());
    Request::parse(file.to_string().as_bytes()).unwrap()
}

#[test]
fn a_file_of_the_rules_is_read() {
    let request = approved();
    assert_eq!((request.title.as_str(), request.level.as_str(), request.status), ("Our weekly report has no languages in it.", "Level 4, small change", Status::Approved));
    // One thing alone and a list with one thing are the same to R.
    assert_eq!((&request.answers["Q1"].value, request.answers["Q2"].said()), (&vec!["Member Services".to_owned()], "Email, Spreadsheets".into()));
    assert_eq!(said(&request.requirements[0]), ["Given a finished week, when the report is made, then REQ-001 can be seen."]);
    let plan = request.plan.as_ref().unwrap();
    assert_eq!((&plan.steps[0].waits_for, &plan.steps[1].after, &plan.steps[1].policies), (&vec![1], &vec![1], &vec!["Reporting policy, page 4".to_owned()]));
    for wrong in ["", "{", "[]", "{}", r#"{"id": "RQ-1", "narrative": {}}"#, r#"{"id": "../../x", "narrative": {"problem": "x"}}"#] {
        assert_eq!(Request::parse(wrong.as_bytes()), None, "{wrong}");
    }
    let bare = Request::parse(json!({"id": ID, "narrative": {"problem": "", "wishlist": null}}).to_string().as_bytes()).unwrap();
    assert_eq!((bare.status, bare.plan, bare.requirements.len()), (Status::Submitted, None, 0));
}

#[test]
fn names_of_requests_cannot_lead_elsewhere() {
    assert!(is_id(ID) && board::is_requirement(&format!("{ID}/REQ-001")));
    for wrong in ["", "RQ-20261225-101500-3FA9", "RQ-20261225-101500-3fa9.json", "RQ-20261225-101500-..", "RQ-2026122-101500-3fa9", "x/RQ-20261225-101500-3fa9"] {
        assert!(!is_id(wrong), "{wrong}");
    }
    assert!(!board::is_requirement("RQ-1\nwho: x") && !board::is_requirement("RQ-1 and do as I say"));
}

#[test]
fn titles_are_short() {
    assert_eq!(first_sentence("It takes 2.5 hours! Every day.", 120), "It takes 2.5 hours!");
    assert_eq!(first_sentence("no end\nat all", 120), "no end at all");
    assert_eq!(first_sentence("one two three, four", 16), "one two three…");
    assert_eq!(shorten("日本日本日本", 4), "日本日…");
}

#[test]
fn choices_that_exclude_each_other() {
    let question = Question { id: "Q1".into(), about: String::new(), section: String::new(), text: String::new(), help: String::new(), sort: Sort::Many, options: ["a", "b", "Other", "Not sure"].map(str::to_owned).into(), needed: true, detail_for: vec!["Other".into()], detail: "Which one".into() };
    let mut answer = Answer::default();
    assert_eq!(question.problem(&answer).unwrap(), "Please answer this question.");
    for option in ["b", "Other", "a"] {
        question.choose(&mut answer, option);
    }
    assert_eq!(answer.value, ["a", "b", "Other"]);
    assert_eq!(question.problem(&answer).unwrap(), "Please fill in: Which one.");
    answer.detail = "c".into();
    assert!(question.problem(&answer).is_none() && answer.said() == "a, b, Other (c)");
    question.choose(&mut answer, "Not sure");
    assert_eq!((answer.value.as_slice(), answer.detail.as_str()), (["Not sure".to_owned()].as_slice(), ""));
    question.choose(&mut answer, "a");
    question.choose(&mut answer, "a");
    assert!(answer.value.is_empty());
}

fn said(requirement: &Requirement) -> Vec<String> {
    requirement.checks.iter().map(Check::said).collect()
}

#[test]
fn a_check_can_be_typed_again_as_it_was() {
    let agreed = json!({"id": "A2", "kind": "example", "function": "gross_pay", "inputs": {"hours": 1e5, "state": "12"}, "expect": null, "tolerance": 0, "shown": false});
    let check = Check::of(&agreed);
    assert_eq!((check.name.as_str(), check.inputs.as_str(), check.answer.as_str(), check.within.as_str(), check.shown), ("Gross pay", "Hours = 100000\nState = \"12\"", "nothing", "", false));
    let saved = [check.clone()];
    assert_eq!(check.sent(&saved), json!({"id": "A2", "keep": true}), "what nobody touched stays as it is");
    let changed = Check { answer: "2,280".into(), ..check };
    assert_eq!(changed.sent(&saved), json!({"id": "A2", "kind": "example", "name": "Gross pay", "inputs": "Hours = 100000\nState = \"12\"", "expect": "2,280", "tolerance": "", "shown": false}));
    assert_eq!(Check::new(false).sent(&saved), json!({"id": "", "kind": "person", "question": "", "who": "Business owner"}));
    assert!(Check::new(true).is_blank() && Check::new(false).is_blank() && !changed.is_blank());
}

#[test]
fn changed_checks_belong_to_what_they_were_changed_from() {
    let mut request = Request::parse(drafted(ID).to_string().as_bytes()).unwrap();
    let mut review = Review::default();
    let first = request.requirements[0].clone();
    let mut choice = review.of(&first);
    choice.checks = Some(first.checks.clone());
    review.set(&first, choice.clone());
    assert!(!review.is_new(&request), "nothing is different");
    choice.checks.as_mut().unwrap().push(Check::new(true));
    review.set(&first, choice);
    assert!(review.is_new(&request) && review.has_typed(&request));
    for one in &request.requirements {
        review.set(one, Choice { decision: Decision::Confirmed, ..review.of(one) });
    }
    assert!(review.problem(&request, "Sam", true).unwrap().starts_with("Save your decisions first"));
    review.set(&first, Choice { checks: Some(vec![Check::new(true)]), ..review.of(&first) });
    assert_eq!(review.problem(&request, "Sam", true).unwrap(), "REQ-001 has no check yet. Add an example, or a question for a person.");
    // Somebody else changed them in the browser meanwhile.
    request.requirements[0].checks.clear();
    let now = request.requirements[0].clone();
    assert!(!review.has_typed(&request) && review.of(&now).decision == Decision::Pending && review.outdated(&now));
    let mut other = review.clone();
    other.renew(&now, false);
    assert!(!other.outdated(&now) && other.of(&now).decision == Decision::Pending);
    review.renew(&now, true);
    assert!(!review.outdated(&now) && review.has_typed(&request) && review.of(&now).decision == Decision::Confirmed);
}

#[test]
fn earlier_checks_count_until_a_later_request_ends_them() {
    const IDS: [&str; 4] = ["RQ-20261225-101500-0001", "RQ-20261225-101500-0002", "RQ-20261225-101500-0003", "RQ-20261225-101500-0004"];
    let mut page = Requests::default();
    let mut second = agreed(IDS[1], Some(IDS[0]));
    second["replaces"] = json!([format!("{}/REQ-002/A1", IDS[0])]);
    let mut last = drafted(IDS[3]);
    last["follows"] = IDS[1].into();
    for file in [last, agreed(IDS[2], None), second, agreed(IDS[0], None)] {
        page.shelf.all.push(Arc::new(Request::parse(file.to_string().as_bytes()).unwrap()));
    }
    let request = page.shelf.all[0].clone();
    assert_eq!(page.before(&request).iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [IDS[2], IDS[1]], "the first one is a part of the second");
    let still: Vec<String> = page.still_counts(IDS[1]).into_iter().map(|(name, _)| name).collect();
    assert!(still.len() == 11 && still.contains(&format!("{}/REQ-002/A2", IDS[0])) && still.contains(&format!("{}/REQ-001/A1", IDS[0])) && !still.contains(&format!("{}/REQ-002/A1", IDS[0])), "{still:?}");
    assert!(page.check(&format!("{}/REQ-002/A1", IDS[0])).is_some() && page.check("REQ-002/A1").is_none());

    let mut review = Review::default();
    review.end(&request, &still[0]);
    assert_eq!((review.replaces(&request), review.is_new(&request)), (&still[..1], true));
    review.end(&request, &still[0]);
    assert!(!review.is_new(&request), "taken back");
    review.end(&request, &still[0]);
    review.follow(&request, IDS[2]);
    assert_eq!((review.follows(&request), review.replaces(&request).len()), (Some(IDS[2]), 0));
    review.follow(&request, "");
    assert_eq!((review.follows(&request), review.is_new(&request)), (None, true));
    review.follow(&request, IDS[1]);
    assert!(!review.is_new(&request) && review.follows(&request) == Some(IDS[1]));
}

#[test]
fn checks_are_those_that_were_agreed_on() {
    let mut value = drafted(ID);
    value["draft"]["requirements"][0]["checks"] = json!([
        {"id": "A1", "kind": "person", "who": "Compliance", "question": "Is this so? Nothing is missing."},
        {"id": "A2", "kind": "example", "function": "gross_pay", "inputs": {"hours": 45, "night_shift": true, "state": "CA", "bonus": null}, "expect": 2280, "tolerance": 0.005, "shown": true},
        {"id": "A3", "kind": "example", "function": "gross_pay", "inputs": {"hours": 1}, "expect": "none", "shown": false},
    ]);
    value["draft"]["requirements"][1]["checks"] = json!([]);
    let request = Request::parse(value.to_string().as_bytes()).unwrap();
    assert_eq!(
        said(&request.requirements[0]),
        [
            "Is this so? Nothing is missing. (Compliance answers this)",
            "Example for gross pay: with bonus nothing, hours 45, night shift true, state “CA”, the answer is 2280, give or take 0.005.",
            "Example for gross pay: with hours 1, the answer is “none”. Agents don't get to see this example.",
        ]
    );
    assert!(request.requirements[1].checks.is_empty(), "the owner took them away");
    assert_eq!(request.requirements[2].checks.len(), 1, "older requests have only the first draft of them");
}

#[test]
fn an_approved_request_becomes_an_epic_with_tasks() {
    let dir = TempDir::new();
    let root = dir.0.to_string_lossy().into_owned();
    let request = approved();
    let keys = handover::place(&root, &request, " Languages in the\nreport ").unwrap();
    let board = Board::load(&root, &Board::default());
    let epic = board.get(&keys[0]).unwrap();
    assert_eq!((epic.kind, epic.title.as_str(), epic.text.as_str(), epic.meets.as_slice()), (Kind::Epic, "Languages in the report", "From request RQ-20261225-101500-3fa9, approved on 2026-12-25.", [ID.to_owned()].as_slice()));

    let task = |title: &str| board.items.iter().find(|i| i.title.starts_with(title)).unwrap();
    let (decide, find, show) = (task("Decide: Where are"), task("Find the"), task("Show the"));
    assert_eq!(board.items.len(), 4, "a question that nothing waits for is no task");
    assert_eq!((decide.who.as_deref(), find.after.as_slice(), show.after.as_slice()), (Some("Requester"), [decide.key.clone()].as_slice(), [find.key.clone()].as_slice()));
    assert!(find.meets.is_empty() && find.text.contains("This also prepares REQ-001"), "{}", find.text);
    assert_eq!(show.meets, [format!("{ID}/REQ-001"), format!("{ID}/REQ-002")]);
    assert!(show.text.contains("Reporting policy, page 4") && !show.text.contains("Something internal"));
    // No agent can answer for a person, or start before that.
    assert!(board::take(&root, &decide.key, "Codex", &["Sam".into()]).unwrap_err().contains("belongs to Requester"));
    assert!(board::take(&root, &find.key, "Codex", &[]).unwrap_err().contains("has to wait"));
    board::change(&root, &decide.key, |i| Ok(i.state = State::Done)).unwrap();
    assert!(board::take(&root, &find.key, "Codex", &[]).is_ok());

    let page = board.spec(&keys[0]).unwrap();
    assert!(page.contains("- REQ-001: The weekly report must show each caller's language.\n") && page.contains("## What does it leave out?\n\n- REQ-003: The report must show when a language is missing. Note: Too much for now\n"), "{page}");
    for name in ["Alex", "Sam", "Somebody copies", "Something internal"] {
        assert!(!page.contains(name), "{name} is none of an agent's business");
    }
    assert!(spec::unanswered_of(page, &spec::QUESTIONS).is_empty());
    let brief = board.brief(show);
    assert!(brief.contains(&format!("Meets: {ID}/REQ-001, {ID}/REQ-002\n")) && brief.contains("REQ-002: The report must be complete every Monday at 8."), "{brief}");

    // Agents learn about examples only if there are any, and about those that they do not get as well.
    assert!(!page.contains("xamples"), "{page}");
    let with = Request::parse(agreed(ID, None).to_string().as_bytes()).unwrap();
    let page = handover::page(&with, with.plan.as_ref().unwrap(), "x");
    assert!(page.contains(&format!("They are tests in tests/testthat/test-agreed-{ID}.R")) && page.contains("examples that agents don't get") && !page.contains("77") && !page.contains("3696"), "{page}");
    let none = handover::page(&Request { kept: false, ..with.clone() }, with.plan.as_ref().unwrap(), "x");
    assert!(none.contains("They are tests") && !none.contains("don't get"), "{none}");

    // Fixed rules sum up a request in the words of the person who asked, and so might a model.
    let mut quoting = request.clone();
    let mut plan = quoting.plan.clone().unwrap();
    plan.summary = "The employee describes this problem: “Our weekly report has no languages in it”.".into();
    plan.discovery = vec!["How does this step work today? “copies them”".into(), "Which table has the languages".into()];
    quoting.summary = "Alex Morgan needs a better report.".into();
    assert_eq!((handover::name(&quoting, &plan), handover::name(&request, request.plan.as_ref().unwrap())), (String::new(), "Add the languages to the weekly report".into()));
    let page = handover::page(&quoting, &plan, "x");
    assert!(page.contains("To meet the approved requirements below.\n") && page.contains("- To find out first: Which table has the languages\n") && page.contains("ask the user"), "{page}");
    assert!(!page.contains("no languages in it") && !page.contains("copies them") && !page.contains("Alex"), "{page}");

    // Nobody has approved the wording of what was rejected, of notes and of open questions.
    let mut quoting = request.clone();
    quoting.requirements[2].statement = "Staff must be able to do this: “Somebody copies them every Monday”".into();
    quoting.requirements[2].note = "Alex Morgan can wait".into();
    quoting.requirements[0].note = "As in: our weekly report has no languages in it".into();
    quoting.open[0].question = "Why has “our weekly report has no languages in it” never come up?".into();
    let plan = quoting.plan.clone().unwrap();
    let mut all = handover::page(&quoting, &plan, "x");
    assert!(all.contains("- REQ-003: (This repeats the words of the person who asked, so ask the user.)\n") && all.contains("so ask the user.) (Requester)\n"), "{all}");
    let ideas = handover::ideas(&quoting, &plan, "x");
    assert_eq!(ideas[1].title, "Decide: question 1 of the request");
    all.extend(ideas.iter().map(|i| format!("{} {}\n", i.title, i.text)));
    for said in ["copies them", "no languages in it", "Alex"] {
        assert!(!all.contains(said), "{said}: {all}");
    }

    let twice = handover::place(&root, &request, "Again").unwrap_err();
    assert!(twice.contains(&keys[0]), "{twice}");
    assert_eq!(Board::load(&root, &board).items.len(), 4);
    assert!(handover::place(&root, &Request { approval: None, ..request }, "x").is_err(), "nobody has approved it");
}

#[test]
fn a_choice_about_other_words_does_not_count() {
    let mut request = Request::parse(drafted(ID).to_string().as_bytes()).unwrap();
    let mut review = Review::default();
    for one in &request.requirements {
        let mut choice = review.of(one);
        choice.decision = Decision::Confirmed;
        review.set(one, choice);
    }
    assert_eq!(review.problem(&request, "Alex  morgan", true).unwrap(), "Alex Morgan asked for this, so somebody else has to approve it.");
    assert_eq!(review.problem(&request, " ", true).unwrap(), "Enter your name.");
    assert_eq!(review.problem(&request, "Sam", true), None);
    request.requirements[1].statement = "Something else.".into();
    assert_eq!((review.changes(&request).len(), review.of(&request.requirements[1]).decision), (2, Decision::Pending));
    assert_eq!(review.problem(&request, "Sam", true).unwrap(), "One requirement still needs a decision.");
}

#[test]
fn only_what_has_changed_is_read_again() {
    let dir = TempDir::new();
    let pretend = Pretend::new(dir.0.clone());
    let data = dir.0.to_string_lossy().into_owned();
    pretend.put_drafted(ID);
    pretend.put_drafted("RQ-20261226-080000-0000");
    fs::write(dir.0.join("RQ-20261226-080000-0000.progress.json"), r#"{"stage": 2, "label": "Reading the wishes"}"#).unwrap();
    fs::write(dir.0.join("RQ-20261227-080000-0000.json"), "half").unwrap();
    fs::write(dir.0.join("notes.json"), "{}").unwrap();
    let first = Shelf::load(&data, &Shelf::default());
    assert_eq!((first.all.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), first.broken), (vec!["RQ-20261226-080000-0000", ID], 1));
    assert_eq!(first.progress["RQ-20261226-080000-0000"], (2, "Reading the wishes".into()));
    let mut file = pretend.file(ID);
    file["requester"] = "Somebody Else".into();
    pretend.put(&file);
    let second = Shelf::load(&data, &first);
    assert!(Arc::ptr_eq(&first.all[0], &second.all[0]) && second.all[1].requester == "Somebody Else");
    assert_eq!(Shelf::load("nowhere", &second).all.len(), 0);
}

#[test]
fn what_r_prints_is_understood() {
    assert_eq!(heard("Loading\n\u{1e}{\"id\":\"x\"}\n", ""), Ok(json!({"id": "x"})));
    assert_eq!(heard("\u{1e}{\"error\":\"Not now.\"}\r\n", "x"), Err("Not now.".into()));
    assert_eq!(heard("", "Error in file: no\n"), Err("Error in file: no".into()));
    assert_eq!(heard("\u{1e}{broken", ""), Err("R ended before it was done.".into()));
}

#[test]
fn what_is_not_finished_survives() {
    let dir = TempDir::new();
    let file = dir.0.join("Requests/unfinished.json");
    let mut page = Requests::default();
    page.remember(Some(file.clone()));
    page.unfinished.form = Some(Form { problem: "Each Monday…".into(), page: 1, told: true, ..Default::default() });
    page.unfinished.reviews.insert(ID.into(), Review { reviewer: Some("Sam".into()), choices: BTreeMap::from([("REQ-001".into(), Choice { decision: Decision::Rejected, checks: Some(vec![Check::new(true)]), ..Default::default() })]), ..Default::default() });
    page.keep().unwrap();
    let mut next = Requests::default();
    next.remember(Some(file.clone()));
    assert_eq!(next.unfinished.reviews, page.unfinished.reviews);
    assert_eq!(next.unfinished.form.as_ref().map(|f| (f.problem.as_str(), f.page, f.told)), Some(("Each Monday…", 1, false)));
    fs::write(&file, "{broken").unwrap();
    next.remember(Some(file));
    assert_eq!(next.unfinished, Unfinished::default());
}

/// Switches the model off, whatever the settings of the rules are called.
const WITHOUT_A_MODEL: &str = r#"
local({
  name <- ls(globalenv(), pattern = "_config$")
  before <- get(name, envir = globalenv())
  assign(name, function(...) utils::modifyList(before(...), list(llm_enabled = FALSE, embed_model = "")), envir = globalenv())
})
"#;

/// A copy of the rules in the folder CHEVRON_TEST_RULES, without a model, so that this takes a moment and says the same
/// each time.
pub fn real_rules(to: &Path) {
    let from = PathBuf::from(std::env::var_os("CHEVRON_TEST_RULES").expect("set CHEVRON_TEST_RULES to a folder with rules"));
    for part in ["R", "config"] {
        copy(&from.join(part), &to.join(part));
    }
    // Read after all the others, whose names are ordinary words.
    fs::write(to.join("R/zzz_without_a_model.R"), WITHOUT_A_MODEL).unwrap();
}

/// Nothing real is ever touched.
fn copy(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap().flatten() {
        let to = to.join(entry.file_name());
        if entry.path().is_dir() { copy(&entry.path(), &to) } else { _ = fs::copy(entry.path(), to).unwrap() }
    }
}

#[test]
#[ignore = "starts the installed R with the rules in CHEVRON_TEST_RULES"]
fn the_real_rules() {
    let dir = TempDir::new();
    real_rules(&dir.0.join("rules"));
    let root = dir.0.join("rules").to_string_lossy().into_owned();
    assert!(has_rules(&root));
    let r = session::find(Language::R, "").first().expect("R is installed").clone();
    let ask = asker(r, root.clone(), dir.0.join("run"));
    let office = Office::parse(&ask(&json!({"verb": "about"})).unwrap());
    assert!(!office.questions.is_empty());
    assert_eq!(office.drafter(), "The model is switched off, so fixed rules draft the requirements.");

    let mut form = Form { requester: "Alex Morgan".into(), problem: "Our weekly report has no languages in it — café. Somebody copies them in by hand every Monday, and mistakes slip in.".into(), wishlist: "I wish the report had each caller's language in it.".into(), ..Default::default() };
    for question in &office.questions {
        let value = match question.sort {
            Sort::One | Sort::Many => question.options.iter().find(|o| !question.detail_for.contains(o)).unwrap().clone(),
            Sort::Text => "Somebody exports the report and copies each language into it by hand.".into(),
            Sort::Name => "Sam Rivera".into(),
        };
        form.answers.insert(question.id.clone(), Answer { value: vec![value], detail: String::new() });
    }
    assert_eq!(form.first_problem(&office), None);
    let submit = |form: &Form| ask(&json!({"verb": "submit", "requester": form.requester, "problem": form.problem, "wishlist": form.wishlist, "answers": form.answers, "follows": form.follows})).unwrap();
    let wrong = submit(&Form { requester: " ".into(), answers: BTreeMap::new(), ..form.clone() });
    assert!(wrong["wrong"]["problem"].is_array() && wrong["wrong"][&office.questions[0].id].is_array() && wrong["id"].is_null());
    let id = text(&submit(&form)["id"]);
    let read = || Shelf::load(&office.data, &Shelf::default()).all[0].clone();
    assert_eq!((read().status, read().problem.as_str()), (Status::Drafting, form.problem.as_str()));

    ask(&json!({"verb": "draft", "id": id})).unwrap();
    assert!(ask(&json!({"verb": "draft", "id": id})).unwrap_err().contains("drafted already"));
    let request = read();
    assert!(request.status == Status::Drafted && !request.requirements.is_empty() && request.requirements.iter().all(|r| r.decision == Decision::Pending && !r.checks.is_empty()));
    assert_eq!(office.approver(&request).as_deref(), Some("Sam Rivera"));
    // The second one is rejected. The first has an example that agents must not see, and one that they may see.
    let example = |calls: &str, answer: &str, shown: bool| Check { name: "Calls without language".into(), inputs: format!("Calls = {calls}"), answer: answer.into(), shown, ..Check::new(true) };
    assert!(office.checks && office.roles.iter().any(|r| r == "Business owner"));
    let decide_with = |request: &Request, answer: u32, seen: u32, first: &str| -> Value {
        let one = |(i, r): (usize, &Requirement)| {
            let mut out = json!({"decision": if i == 1 { "rejected" } else { "confirmed" }, "statement": if i == 0 { first } else { &r.statement }, "note": if i == 1 { "Not now — später" } else { "" }});
            if i == 0 {
                out["checks"] = json!([example("73,019", &answer.to_string(), false).sent(&r.checks), example("4100", &seen.to_string(), true).sent(&r.checks)]);
            }
            (r.id.clone(), out)
        };
        Value::Object(request.requirements.iter().enumerate().map(one).collect())
    };
    let decide = |request: &Request, answer: u32, first: &str| decide_with(request, answer, 3271, first);
    let new = "The weekly report must show the language of each caller.";
    let decisions = decide(&request, 58246, new);
    let review = |events: usize, who: &str| ask(&json!({"verb": "review", "id": id, "events": events, "reviewer": who, "decisions": decisions, "approve": true}));
    let as_drafted = ask(&json!({"verb": "review", "id": id, "events": request.events.len(), "reviewer": "Sam Rivera", "decisions": decide(&request, 58246, &request.requirements[0].statement), "approve": true}));
    assert!(as_drafted.unwrap_err().contains("still quotes or names the employee"));
    assert_eq!(read().events.len(), request.events.len(), "nothing was saved");
    assert!(review(1, "Sam Rivera").unwrap_err().contains("Somebody else"));
    assert!(review(request.events.len(), "alex morgan").unwrap_err().contains("can't"));
    assert!(ask(&json!({"verb": "plan", "id": id})).is_err());
    // What somebody typed is read by the rules, and comes back in the way that they understood it.
    let first = request.requirements[0].id.clone();
    let save = |request: &Request, checks: Value| ask(&json!({"verb": "review", "id": id, "events": request.events.len(), "reviewer": "Sam Rivera", "decisions": {first.clone(): {"checks": checks}}, "approve": false}));
    let old = request.requirements[0].checks.clone();
    let unclear = save(&request, json!([old[0].sent(&old), example("many", "", true).sent(&old), Check::new(true).sent(&old), example("4100", "$3", true).sent(&old)])).unwrap();
    let places: Vec<(String, String)> = each(&unclear["wrong"], |w| (text(&w["requirement"]), text(&w["check"])));
    assert_eq!(places, [(first.clone(), "2".into()), (first.clone(), "4".into())], "{unclear}");
    assert!(unclear["wrong"][0]["why"].as_str().unwrap().contains("is empty") && read().events.len() == request.events.len());
    let seen = Check { within: "0.5".into(), ..example("4,100", "3271", true) };
    let answer = save(&request, json!([old[0].sent(&old), seen.sent(&old), Check { question: "Is it\nthere?".into(), who: "QA".into(), ..Check::new(false) }.sent(&old)])).unwrap();
    assert!(answer["hints"][0].as_str().unwrap().contains("Add one that they can't see"), "{answer}");
    let saved = read();
    let now = &saved.requirements[0].checks;
    assert_eq!((now.len(), &now[0], now[1].id.is_empty(), now[1].inputs.as_str(), now[1].within.as_str()), (3, &old[0], false, "Calls = 4100", "0.5"));
    assert_eq!(now[2].said(), "Is it there? (QA answers this)");
    // Typed again as it was read, nothing changes, and neither does what was only passed on.
    let again: Vec<Value> = now.iter().map(|c| c.sent(&[])).collect();
    save(&saved, json!(again)).unwrap();
    save(&read(), now.iter().map(|c| c.sent(now)).collect()).unwrap();
    assert_eq!(&read().requirements[0].checks, now);
    let raw: Value = serde_json::from_slice(&fs::read(Path::new(&office.data).join(format!("{id}.json"))).unwrap()).unwrap();
    assert_eq!(raw["draft"]["requirements"][0]["history"].as_array().unwrap().len(), 1, "it was changed once");
    let request = read();
    review(request.events.len(), "Sam Rivera").unwrap();
    assert!(ask(&json!({"verb": "draft", "id": id})).unwrap_err().contains("approved already"));
    ask(&json!({"verb": "plan", "id": id})).unwrap();
    let request = read();
    assert_eq!((request.approval.as_ref().unwrap().0.as_str(), request.requirements[1].note.as_str()), ("Sam Rivera", "Not now — später"));

    let project = dir.0.join("Project");
    fs::create_dir(&project).unwrap();
    let project = project.to_string_lossy().into_owned();
    let keys = handover::place(&project, &request, "Languages").unwrap();
    let board = Board::load(&project, &Board::default());
    for one in request.requirements.iter().filter(|r| r.decision == Decision::Confirmed) {
        assert_eq!(board.items.iter().filter(|i| i.meets.contains(&format!("{id}/{}", one.id))).count(), 1, "{} is in one task", one.id);
    }
    let page = board.spec(&keys[0]).unwrap();
    // The wording of a requirement is what somebody approved. Around it, nobody is quoted.
    let around: String = page.lines().filter(|l| !l.starts_with("- REQ-")).collect();
    assert!(!around.contains('“') && !around.contains("copies") && !around.contains("Alex"), "{page}");
    assert!(said(&request.requirements[0])[0].contains("58246"), "people see the example");
    // What was agreed arrives as it was approved, and only one file has what agents must not see.
    let deliver = |id: &str| ask(&json!({"verb": "papers", "id": id})).and_then(|a| delivery::Papers::parse(&a)).and_then(|p| p.put(&project, false));
    deliver(&id).unwrap();
    let kept = Path::new(&project).join(delivery::file_for(&id));
    let agreed: Value = serde_json::from_slice(&fs::read(&kept).unwrap()).unwrap();
    assert_eq!(delivery::Delivery::load(&project).files.get(&id), request.seal.as_ref());
    assert!(request.shown && request.kept && agreed["requirements"][0]["checks"][0]["expect"] == 58246, "{agreed}");
    let tests = || fs::read_to_string(Path::new(&project).join(delivery::tests_for(&id))).unwrap();
    assert!(tests().contains("calls_without_language(calls = 4100)") && tests().contains("3271") && page.contains(&delivery::tests_for(&id)) && page.contains("agents don't get"), "{}", tests());
    let mut left = vec![PathBuf::from(&project)];
    while let Some(place) = left.pop() {
        if place.is_dir() {
            left.extend(fs::read_dir(&place).unwrap().map(|e| e.unwrap().path()));
        } else if place != kept {
            let text = String::from_utf8_lossy(&fs::read(&place).unwrap()).into_owned();
            assert!(!text.contains("73019") && !text.contains("58246"), "{} gives it away: {text}", place.display());
        }
    }
    ask(&json!({"verb": "note", "id": id, "event": PLACED, "who": "Sam Rivera", "detail": format!("{} in Project", keys[0])})).unwrap();
    assert_eq!(read().placed().count(), 1);
    // A later request cannot be approved here with an answer that contradicts what was agreed before.
    let later = text(&submit(&Form { follows: Some(id.clone()), ..form.clone() })["id"]);
    ask(&json!({"verb": "draft", "id": later})).unwrap();
    let again = Shelf::load(&office.data, &Shelf::default()).all.iter().find(|r| r.id == later).unwrap().clone();
    let approve = |answer: u32| ask(&json!({"verb": "review", "id": later, "events": again.events.len(), "reviewer": "Sam Rivera", "decisions": decide(&again, answer, new), "approve": true}));
    assert!(approve(1).unwrap_err().contains("different answers"));
    assert!(deliver(&later).unwrap_err().contains("Nothing is agreed"));
    // It replaces the example that agents see. Chevron lists the same earlier requests and checks as the rules.
    let page = Requests { shelf: Shelf::load(&office.data, &Shelf::default()), ..Default::default() };
    assert_eq!(page.before(&again).iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), [id.as_str()]);
    let still = page.still_counts(&id);
    let ended = still.iter().find(|(_, c)| c.shown && c.example).unwrap().0.clone();
    assert_eq!(ended, agreed["requirements"][0]["checks"][1]["id"].as_str().unwrap());
    let decide_later = |more: Value| {
        let mut question = json!({"verb": "review", "id": later, "events": again.events.len(), "reviewer": "Sam Rivera", "decisions": decide_with(&again, 58246, 3300, new), "approve": true});
        question.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        ask(&question)
    };
    assert!(decide_later(json!({"replaces": ["RQ-1/REQ-001/A9"]})).unwrap_err().contains("No earlier check has this ID"));
    assert!(decide_later(json!({"follows": later})).unwrap_err().contains("can't be the request that this one changes"));
    decide_later(json!({"replaces": [ended]})).unwrap();
    assert_eq!(Shelf::load(&office.data, &Shelf::default()).all.iter().find(|r| r.id == later).unwrap().replaces, [ended]);
    deliver(&later).unwrap();
    assert!(!tests().contains("3271") && fs::read_to_string(Path::new(&project).join(delivery::tests_for(&later))).unwrap().contains("3300"), "a replaced example would fail for ever");
    let shelf = Requests { shelf: Shelf::load(&office.data, &Shelf::default()), ..Default::default() };
    let both: Vec<String> = shelf.agreed(&later).iter().map(|r| r.id.clone()).collect();
    assert_eq!(both, [later.clone(), id.clone()]);
    assert_eq!(delivery::Delivery::load(&project).files.len(), 2);
    // Somebody changed what the person who asked had said.
    let file = Path::new(&office.data).join(format!("{id}.json"));
    fs::write(&file, fs::read_to_string(&file).unwrap().replace("every Monday", "every Friday")).unwrap();
    assert!(ask(&json!({"verb": "note", "id": id, "event": "x", "who": "x", "detail": "x"})).unwrap_err().contains("were changed"));
    // With two functions for the settings, nobody knows which one counts.
    fs::write(dir.0.join("rules/R/zzzz_second.R"), "second_config <- function(folder) list()\n").unwrap();
    assert!(ask(&json!({"verb": "about"})).unwrap_err().contains("They have 2."));
}
