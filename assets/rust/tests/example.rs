//! Uses the library as others would, with the example in this folder.

use %crate%::{read, totals};

#[test]
fn the_example_is_added_up() {
    let all = read(include_str!("example.csv")).unwrap();
    let sums: Vec<_> = totals(&all)
        .into_iter()
        .map(|sum| (sum.clinic, sum.number))
        .collect();
    assert_eq!(
        sums,
        [
            ("Harbour".to_owned(), 31),
            ("Hill".to_owned(), 24),
            ("Market".to_owned(), 9)
        ]
    );
}
