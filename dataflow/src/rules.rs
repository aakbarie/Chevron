//! Who may get what. The rules that are built in can be made stricter from outside, but never looser.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::sort::Sort;

/// The strictest comes first.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub enum Answer {
    Never,
    /// Only what the user chose for this occasion.
    Ask,
    Yes,
}

/// Somewhere outside this computer.
#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// An AI agent, and the company that runs it.
    Agent,
    /// The folder that a team shares.
    Team,
    /// A server that runs apps and reports, such as Posit Connect.
    Server,
    /// Another computer over SSH.
    Remote,
    /// A server that keeps the history of projects, such as GitHub.
    Repository,
    /// A service with plans, such as Azure DevOps.
    Planner,
    /// This computer, for files that come from another one over SSH.
    Here,
}

impl Kind {
    pub const ALL: [Self; 7] = [Self::Agent, Self::Team, Self::Server, Self::Remote, Self::Repository, Self::Planner, Self::Here];

    /// What a file with rules calls it.
    fn key(self) -> &'static str {
        ["agents", "team", "connect", "ssh", "github", "plans", "downloads"][self as usize]
    }

    /// Everything of this kind, as in “sent to agents”.
    pub fn plural(self) -> &'static str {
        ["agents", "the team's folder", "app servers", "other computers", "GitHub", "services with plans", "this computer"][self as usize]
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Rules {
    code: [Answer; Kind::ALL.len()],
    data: [Answer; Kind::ALL.len()],
    /// Why the rules from outside could not be understood. Nothing leaves until they can be.
    pub broken: Option<String>,
}

impl Default for Rules {
    fn default() -> Self {
        // In the order of `Kind`.
        Self { code: [Answer::Yes; _], data: [Answer::Never, Answer::Ask, Answer::Ask, Answer::Ask, Answer::Ask, Answer::Never, Answer::Ask], broken: None }
    }
}

impl Rules {
    /// Rules that could not even be read. Nothing leaves.
    pub fn unreadable(why: impl Into<String>) -> Self {
        Self { code: [Answer::Never; _], data: [Answer::Never; _], broken: Some(why.into()) }
    }

    /// Add rules from outside, such as `{"agents": "never", "connect": {"data": "never"}}`.
    ///
    /// A mistake in them must not open a door that someone meant to close. So then everything stays here.
    pub fn stricter(mut self, given: &Value) -> Self {
        if let Err(text) = self.add(given) {
            self = Self::unreadable(text);
        }
        self
    }

    fn add(&mut self, given: &Value) -> Result<(), String> {
        let answer = |kind: Kind, value: &Value| match value.as_str() {
            Some("never") => Ok(Answer::Never),
            // Nobody could choose every passage that an agent looks up.
            Some("ask") if kind != Kind::Agent => Ok(Answer::Ask),
            Some("yes") => Ok(Answer::Yes),
            _ => Err(format!("“{}” is not a rule for {}", value.as_str().map_or(value.to_string(), str::to_owned), kind.key())),
        };
        for (place, rule) in given.as_object().ok_or("the rules are not a list of names and values")? {
            let kind = Kind::ALL.into_iter().find(|k| k.key() == place).ok_or(format!("“{place}” is not a place that rules can be about"))?;
            let i = kind as usize;
            let Some(parts) = rule.as_object() else {
                let all = answer(kind, rule)?;
                (self.code[i], self.data[i]) = (self.code[i].min(all), self.data[i].min(all));
                continue;
            };
            for (sort, rule) in parts {
                let mine = match sort.as_str() {
                    "code" => &mut self.code[i],
                    "data" => &mut self.data[i],
                    _ => return Err(format!("“{sort}” is neither code nor data")),
                };
                *mine = (*mine).min(answer(kind, rule)?);
            }
        }
        Ok(())
    }

    pub fn answer(&self, to: Kind, sort: Sort) -> Answer {
        match sort {
            Sort::Secret => Answer::Never,
            Sort::Code | Sort::Part => self.code[to as usize],
            // Agents only get what was typed into it.
            Sort::Notebook if to == Kind::Agent => self.code[to as usize],
            Sort::Notebook | Sort::Data => self.data[to as usize],
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn data_never_goes_to_agents_and_secrets_never_go_anywhere() {
        // Whatever anybody writes into a file with rules.
        for given in [json!({}), json!({"agents": "yes", "team": "yes", "connect": "yes", "ssh": "yes", "github": "yes", "downloads": "yes"}), json!({"agents": {"data": "yes"}})] {
            let rules = Rules::default().stricter(&given);
            assert_eq!(rules.broken, None);
            assert_eq!(rules.answer(Kind::Agent, Sort::Data), Answer::Never);
            for kind in Kind::ALL {
                assert_eq!(rules.answer(kind, Sort::Secret), Answer::Never);
                assert_ne!(rules.answer(kind, Sort::Data), Answer::Yes, "nobody gets data without being chosen");
            }
        }
    }

    #[test]
    fn rules_from_outside_only_make_it_stricter() {
        let rules = Rules::default().stricter(&json!({"agents": "never", "connect": {"data": "never"}, "ssh": "ask", "github": {"data": "never"}}));
        assert_eq!(rules.answer(Kind::Repository, Sort::Data), Answer::Never);
        assert_eq!(rules.answer(Kind::Repository, Sort::Code), Answer::Yes);
        assert_eq!(rules.answer(Kind::Agent, Sort::Code), Answer::Never);
        assert_eq!(rules.answer(Kind::Server, Sort::Data), Answer::Never);
        assert_eq!(rules.answer(Kind::Server, Sort::Notebook), Answer::Never);
        assert_eq!(rules.answer(Kind::Server, Sort::Code), Answer::Yes);
        assert_eq!(rules.answer(Kind::Remote, Sort::Code), Answer::Ask);
        assert_eq!(rules.answer(Kind::Team, Sort::Data), Answer::Ask);
        assert_eq!(rules.answer(Kind::Here, Sort::Data), Answer::Ask);
        assert_eq!(Rules::default().stricter(&json!({"downloads": {"data": "never"}})).answer(Kind::Here, Sort::Data), Answer::Never);
    }

    #[test]
    fn a_mistake_in_the_rules_keeps_everything_here() {
        for given in [json!([]), json!({"agent": "never"}), json!({"connect": {"date": "never"}}), json!({"team": "nver"}), json!({"agents": "ask"}), json!({"team": true})] {
            let rules = Rules::default().stricter(&given);
            assert!(rules.broken.is_some(), "{given}");
            assert!(Kind::ALL.into_iter().all(|k| rules.answer(k, Sort::Code) == Answer::Never));
        }
    }
}
