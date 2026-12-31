//! What the project computes. It knows nothing of files, networks and screens, so it runs everywhere.
//!
//! The example answers a common question: did a change make a difference? It compares groups that changed with
//! groups that did not, before and after (difference in differences). `tests/agrees_with_r.rs` holds it to what R finds.

use serde::{Deserialize, Serialize};
use statrs::distribution::{ContinuousCDF, StudentsT};

/// One week in one group.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Week {
    /// Whether the group is the one where something changed.
    pub changed: bool,
    /// Whether it is after the change.
    pub after: bool,
    pub visits: f64,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    /// How much the change added to each week.
    pub effect: f64,
    pub standard_error: f64,
    /// The confidence interval.
    pub low: f64,
    pub high: f64,
    pub weeks: usize,
}

/// The mean of each group, before and after.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Means {
    pub changed: [f64; 2],
    pub unchanged: [f64; 2],
}

/// The weeks of one group at one time.
fn part(weeks: &[Week], changed: bool, after: bool) -> impl Iterator<Item = f64> + Clone {
    weeks
        .iter()
        .filter(move |w| w.changed == changed && w.after == after)
        .map(|w| w.visits)
}

pub fn means(weeks: &[Week]) -> Result<Means, String> {
    let mean = |changed, after| {
        let all = part(weeks, changed, after);
        let count = all.clone().count();
        if count == 0 {
            Err("Every group needs weeks before and after the change.".to_owned())
        } else {
            Ok(all.sum::<f64>() / count as f64)
        }
    };
    Ok(Means {
        changed: [mean(true, false)?, mean(true, true)?],
        unchanged: [mean(false, false)?, mean(false, true)?],
    })
}

/// Difference in differences, with a confidence interval such as 0.95. The same as `lm(visits ~ group * period)` in R.
pub fn difference(weeks: &[Week], level: f64) -> Result<Estimate, String> {
    if !(level > 0.0 && level < 1.0) {
        return Err("A confidence level is between 0 and 1.".into());
    }
    if weeks.iter().any(|w| !w.visits.is_finite()) {
        return Err("Some weeks have no number.".into());
    }
    let means = means(weeks)?;
    let freedom = weeks.len() as f64 - 4.0;
    if freedom < 1.0 {
        return Err("There are too few weeks to say how sure this is.".into());
    }
    let (mut squares, mut shares) = (0.0, 0.0);
    for (changed, group) in [(true, means.changed), (false, means.unchanged)] {
        for (after, mean) in [(false, group[0]), (true, group[1])] {
            squares += part(weeks, changed, after)
                .map(|visits| (visits - mean).powi(2))
                .sum::<f64>();
            shares += 1.0 / part(weeks, changed, after).count() as f64;
        }
    }
    let effect = (means.changed[1] - means.changed[0]) - (means.unchanged[1] - means.unchanged[0]);
    let standard_error = (squares / freedom * shares).sqrt();
    let students = StudentsT::new(0.0, 1.0, freedom).map_err(|e| e.to_string())?;
    let reach = students.inverse_cdf(0.5 + level / 2.0) * standard_error;
    Ok(Estimate {
        effect,
        standard_error,
        low: effect - reach,
        high: effect + reach,
        weeks: weeks.len(),
    })
}

/// Read weeks from a table with the columns group, period and visits.
pub fn read(table: &str) -> Result<Vec<Week>, String> {
    #[derive(Deserialize)]
    struct Row {
        group: String,
        period: String,
        visits: f64,
    }
    let rows = csv::Reader::from_reader(table.as_bytes()).into_deserialize::<Row>();
    rows.map(|row| {
        let row = row.map_err(|e| e.to_string())?;
        week(&row.group, &row.period, row.visits)
    })
    .collect()
}

/// A week, from the words that tables use.
pub fn week(group: &str, period: &str, visits: f64) -> Result<Week, String> {
    let changed = match group {
        "changed" => true,
        "unchanged" => false,
        other => return Err(format!("A group is changed or unchanged, not “{other}”.")),
    };
    let after = match period {
        "after" => true,
        "before" => false,
        other => return Err(format!("A period is before or after, not “{other}”.")),
    };
    Ok(Week {
        changed,
        after,
        visits,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clear_change_is_found() {
        let table = "group,period,visits\nchanged,before,10\nchanged,before,12\nchanged,after,20\nchanged,after,22\nunchanged,before,10\nunchanged,before,12\nunchanged,after,11\nunchanged,after,13\n";
        let found = difference(&read(table).unwrap(), 0.95).unwrap();
        assert!(
            (found.effect - 9.0).abs() < 1e-12 && found.low < 9.0 && found.high > 9.0,
            "{found:?}"
        );
    }

    #[test]
    fn what_cannot_be_computed_says_why() {
        assert!(
            difference(&[], 0.95)
                .unwrap_err()
                .contains("before and after")
        );
        assert!(
            difference(&read("group,period,visits\n").unwrap(), 2.0)
                .unwrap_err()
                .contains("between 0 and 1")
        );
        assert!(
            read("group,period,visits\nother,before,1\n")
                .unwrap_err()
                .contains("other")
        );
        assert!(read("group,period\nchanged,before\n").is_err());
    }
}
