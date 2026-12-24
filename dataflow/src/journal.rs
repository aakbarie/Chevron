//! A record of what left this computer: when, where to, and which files. Never what was in them.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::rules::Kind;

/// Names in one entry. More than that are only counted.
const MAX_NAMES: usize = 200;

#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Entry {
    /// The local time, such as `2026-12-23T21:40:05-08:00`.
    pub when: String,
    pub kind: Kind,
    pub to: String,
    pub project: String,
    /// Files, or what else it was.
    pub what: Vec<String>,
    /// How many there were, even if not all are named.
    pub count: usize,
    pub size: u64,
    /// What was taken out before, and how often.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left_out: BTreeMap<String, usize>,
    /// Why it did not leave after all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// One file for every month, with one line for every entry. Nothing is ever deleted from it.
#[derive(Clone, Debug, PartialEq)]
pub struct Journal {
    pub folder: PathBuf,
}

impl Journal {
    pub(crate) fn write(&self, entry: &mut Entry) -> Result<(), String> {
        let now = chrono::Local::now();
        entry.when = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, false);
        entry.what.truncate(MAX_NAMES);
        let mut line = serde_json::to_string(entry).map_err(|e| e.to_string())?;
        line.push('\n');
        let write = || -> std::io::Result<()> {
            fs::create_dir_all(&self.folder)?;
            let path = self.folder.join(format!("{}.jsonl", now.format("%Y-%m")));
            // In one piece, as several windows may be writing at once.
            fs::OpenOptions::new().create(true).append(true).open(path)?.write_all(line.as_bytes())
        };
        write().map_err(|e| e.to_string())
    }

    /// The last entries, newest first.
    pub fn recent(&self, most: usize) -> Vec<Entry> {
        let mut months: Vec<PathBuf> = fs::read_dir(&self.folder).into_iter().flatten().flatten().map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jsonl")).collect();
        months.sort();
        let mut out = Vec::new();
        for month in months.into_iter().rev() {
            let text = fs::read(month).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
            out.extend(text.lines().rev().filter_map(|l| serde_json::from_str(l).ok()).take(most - out.len()));
            if out.len() >= most {
                break;
            }
        }
        out
    }
}
