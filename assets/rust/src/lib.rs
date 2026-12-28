//! Does the work: it adds up the visits of each clinic. Put your own calculation in its place.

/// One line of the table.
#[derive(Clone, PartialEq, Debug)]
pub struct Visits {
    pub clinic: String,
    pub number: u64,
}

/// Read a table with the columns `clinic` and `visits`. A mistake is told with its line.
pub fn read(table: &str) -> Result<Vec<Visits>, String> {
    let mut lines = table.lines().enumerate();
    if lines.next().map(|(_, names)| names.trim()) != Some("clinic,visits") {
        return Err("The first line has to be: clinic,visits".into());
    }
    let mut all = Vec::new();
    for (i, line) in lines.filter(|(_, line)| !line.trim().is_empty()) {
        let (clinic, number) = line
            .split_once(',')
            .ok_or(format!("Line {} has only one column.", i + 1))?;
        let number = number
            .trim()
            .parse()
            .map_err(|_| format!("Line {} has no whole number after the comma.", i + 1))?;
        all.push(Visits {
            clinic: clinic.trim().to_owned(),
            number,
        });
    }
    Ok(all)
}

/// The sum for each clinic, with the largest first.
pub fn totals(all: &[Visits]) -> Vec<Visits> {
    let mut sums: Vec<Visits> = Vec::new();
    for visits in all {
        match sums.iter_mut().find(|sum| sum.clinic == visits.clinic) {
            Some(sum) => sum.number += visits.number,
            None => sums.push(visits.clone()),
        }
    }
    sums.sort_by(|a, b| {
        b.number
            .cmp(&a.number)
            .then_with(|| a.clinic.cmp(&b.clinic))
    });
    sums
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_in_the_table_is_told_with_its_line() {
        assert_eq!(
            read("clinic,visits\nHarbour,12\nHill,many\n"),
            Err("Line 3 has no whole number after the comma.".into())
        );
        assert_eq!(
            read("clinic,visits\nHarbour\n"),
            Err("Line 2 has only one column.".into())
        );
        assert!(read("").is_err());
    }
}
