//! The program: it reads a file, and prints what the library finds in it.

use std::process::ExitCode;
use std::{env, fs};

use %crate%::{read, totals};

/// Used if nobody names a file.
const EXAMPLE: &str = "tests/example.csv";

fn main() -> ExitCode {
    let file = env::args().nth(1).unwrap_or_else(|| EXAMPLE.into());
    match report(&file) {
        Ok(text) => {
            print!("{text}");
            ExitCode::SUCCESS
        }
        Err(why) => {
            eprintln!("{file}: {why}");
            ExitCode::FAILURE
        }
    }
}

fn report(file: &str) -> Result<String, String> {
    let table = fs::read_to_string(file).map_err(|e| e.to_string())?;
    let sums = totals(&read(&table)?);
    Ok(sums
        .iter()
        .map(|sum| format!("{:>6}  {}\n", sum.number, sum.clinic))
        .collect())
}
