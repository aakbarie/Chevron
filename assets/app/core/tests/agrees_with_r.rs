//! Holds the core to what R finds. `research/estimate.R` writes `from_r.csv`. Never change that file by hand.

use project_core::{difference, read};

/// How far apart two numbers may be, in relation to their size. The rest is rounding.
const CLOSE: f64 = 1e-9;

#[test]
fn the_core_finds_the_same_as_r() {
    let weeks = read(include_str!("../../research/example.csv")).unwrap();
    let expected = include_str!("from_r.csv");
    let mut checked = 0;
    for line in expected.lines().skip(1) {
        let r: Vec<f64> = line
            .split(',')
            .map(|value| value.parse().unwrap())
            .collect();
        let found = difference(&weeks, r[0]).unwrap();
        for (what, ours, theirs) in [
            ("effect", found.effect, r[1]),
            ("standard_error", found.standard_error, r[2]),
            ("low", found.low, r[3]),
            ("high", found.high, r[4]),
        ] {
            assert!(
                (ours - theirs).abs() <= CLOSE * theirs.abs().max(1.0),
                "{what} at level {}: the core has {ours}, R has {theirs}",
                r[0]
            );
            checked += 1;
        }
    }
    assert!(
        checked > 0,
        "from_r.csv is empty. Run research/estimate.R first."
    );
}
