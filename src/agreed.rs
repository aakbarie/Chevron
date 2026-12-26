//! How to tell that a requirement is met: examples with the right answer, and questions for a person.
//!
//! They are kept here in the way that somebody types them. What was typed is sent to the rules as it is, because only
//! they know what it means, and whether it is clear enough to be agreed on.

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::requests::{Decision, Request, Requests, Status, text};

/// Who answers a question if nobody says otherwise. The rules think so too.
pub const OWNER: &str = "Business owner";

#[derive(Serialize, Deserialize, Clone, PartialEq, Debug, Default)]
#[serde(default)]
pub struct Check {
    /// Such as `A2`. The rules give one to each new check.
    pub id: String,
    /// It has an answer that a program can compare. If not, it is a question for a person.
    pub example: bool,
    /// What is worked out.
    pub name: String,
    /// From which values, such as `Hours = 45`, one on each line.
    pub inputs: String,
    pub answer: String,
    /// How far the answer may be off.
    pub within: String,
    /// Agents may see this example.
    pub shown: bool,
    pub question: String,
    /// Who answers the question.
    pub who: String,
}

/// A value in the way that it can be typed. A text is in quotation marks, so that `12` stays a text if it was one.
fn typed(value: &Value) -> String {
    match value {
        Value::String(words) => format!("\"{words}\""),
        Value::Null => "nothing".into(),
        // R writes a hundred thousand as 1e+05, and nobody else does.
        Value::Number(n) if !n.is_i64() && !n.is_u64() => n.as_f64().map_or_else(|| n.to_string(), |n| n.to_string()),
        other => other.to_string(),
    }
}

/// `gross_pay` is what a program calls it, and `Gross pay` what people do.
fn plain(name: &str) -> String {
    let name = name.replace('_', " ");
    let mut letters = name.chars();
    letters.next().map_or(String::new(), |first| first.to_uppercase().chain(letters).collect())
}

impl Check {
    /// One that somebody has agreed on, or may still change.
    pub fn of(value: &Value) -> Self {
        let id = text(&value["id"]);
        if value["kind"] != "example" {
            return Self { id, question: text(&value["question"]), who: text(&value["who"]), ..Default::default() };
        }
        let inputs: Vec<String> = value["inputs"].as_object().into_iter().flatten().map(|(name, v)| format!("{} = {}", plain(name), typed(v))).collect();
        Self {
            id,
            example: true,
            name: plain(&text(&value["function"])),
            inputs: inputs.join("\n"),
            answer: typed(&value["expect"]),
            within: Some(&value["tolerance"]).filter(|t| t.as_f64().is_some_and(|t| t > 0.0)).map(typed).unwrap_or_default(),
            shown: value["shown"] != false,
            ..Default::default()
        }
    }

    /// What was drafted before there were checks. The rules read it as a question too, with the same ID.
    pub fn first(at: usize, one: &Value) -> Self {
        let question = format!("Given {}, when {}, then {}.", text(&one["given"]), text(&one["when"]), text(&one["then"]).trim_end_matches('.'));
        Self { id: format!("A{}", at + 1), question, ..Default::default() }
    }

    pub fn new(example: bool) -> Self {
        Self { example, shown: true, who: if example { String::new() } else { OWNER.into() }, ..Default::default() }
    }

    /// Nothing is in it, so it does not count.
    pub fn is_blank(&self) -> bool {
        let said = if self.example { [&self.name, &self.inputs, &self.answer] } else { [&self.question; 3] };
        said.iter().all(|words| words.trim().is_empty())
    }

    /// In one sentence.
    pub fn said(&self) -> String {
        if !self.example {
            return if self.who.is_empty() { self.question.clone() } else { format!("{} ({} answers this)", self.question.trim(), self.who) };
        }
        let value = |words: &str| match words.trim().strip_prefix('"').and_then(|w| w.strip_suffix('"')) {
            Some(words) => format!("“{words}”"),
            None => words.trim().to_owned(),
        };
        let given: Vec<String> = self.inputs.lines().filter(|l| !l.trim().is_empty()).map(|line| match line.split_once(['=', ':']) {
            Some((name, v)) => format!("{} {}", name.trim().to_lowercase(), value(v)),
            None => line.trim().to_owned(),
        }).collect();
        let given = if given.is_empty() { String::new() } else { format!("with {}, ", given.join(", ")) };
        let about = if self.within.trim().is_empty() { String::new() } else { format!(", give or take {}", self.within.trim()) };
        let secret = if self.shown { "" } else { " Agents don't get to see this example." };
        format!("Example for {}: {given}the answer is {}{about}.{secret}", self.name.trim().to_lowercase(), value(&self.answer))
    }

    /// For the rules. One that nobody has touched is only named, so that not even its last digit can change.
    pub fn sent(&self, saved: &[Self]) -> Value {
        if !self.id.is_empty() && saved.contains(self) {
            return json!({"id": self.id, "keep": true});
        }
        match self.example {
            true => json!({"id": self.id, "kind": "example", "name": self.name, "inputs": self.inputs, "expect": self.answer, "tolerance": self.within, "shown": self.shown}),
            false => json!({"id": self.id, "kind": "person", "question": self.question, "who": self.who}),
        }
    }
}

// ---- What was agreed on earlier

impl Requests {
    /// The approved requests that this one can change, the latest first. Of a request and the changes to it only the
    /// last one: the others are a part of it. The rules look again when it is saved.
    pub fn before(&self, request: &Request) -> Vec<&Arc<Request>> {
        let agreed: Vec<_> = self.shelf.all.iter().filter(|r| r.status == Status::Approved && r.seal.is_some() && r.id < request.id).collect();
        agreed.iter().filter(|r| !agreed.iter().any(|later| later.follows.as_ref() == Some(&r.id))).copied().collect()
    }

    /// The checks that still count if a request changes this one, each with its full name, such as
    /// `RQ-20261225-101500-3fa9/REQ-001/A2`.
    pub fn still_counts(&self, id: &str) -> Vec<(String, &Check)> {
        let (mut seen, mut ended): (Vec<&str>, Vec<&String>) = (Vec::new(), Vec::new());
        let mut out = Vec::new();
        let mut next = self.get(id);
        while let Some(one) = next.filter(|r| r.status == Status::Approved && !seen.contains(&r.id.as_str())) {
            seen.push(&one.id);
            let confirmed = one.requirements.iter().filter(|r| r.decision == Decision::Confirmed);
            out.extend(confirmed.flat_map(|r| r.checks.iter().map(move |c| (format!("{}/{}/{}", one.id, r.id, c.id), c))));
            ended.extend(&one.replaces);
            next = one.follows.as_ref().and_then(|id| self.get(id));
        }
        out.retain(|(name, _)| !ended.contains(&name));
        out
    }

    /// The check with a full name.
    pub fn check(&self, name: &str) -> Option<&Check> {
        let [request, requirement, check] = name.split('/').collect::<Vec<_>>()[..] else { return None };
        self.get(request)?.requirements.iter().find(|r| r.id == requirement)?.checks.iter().find(|c| c.id == check)
    }
}
