//! Shared data: what this project takes from others, and what it relies on.
//!
//! Each file in `shared/products` describes one table: who keeps it, where it is, and which columns it has to have.
//! A table that does not fit is refused, so that a change somewhere else never turns into a wrong number here.

use std::fs::{self, File};
use std::io::Seek;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use arrow::array::{Array, ArrayRef, AsArray, RecordBatch};
use arrow::compute::{cast, concat_batches};
use arrow::csv::{ReaderBuilder, reader::Format};
use arrow::datatypes::{DataType, Field, Float64Type, Schema};
use parquet::arrow::arrow_reader::ParquetRecordBatchReaderBuilder;
use project_core::Week;
use serde::{Deserialize, Serialize};

pub const PRODUCTS: &str = "shared/products";

/// A table that somebody keeps for others.
#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Product {
    pub name: String,
    #[serde(default)]
    pub about: String,
    #[serde(default)]
    pub owner: String,
    /// How often there is a new one.
    #[serde(default)]
    pub renewed: String,
    pub file: String,
    pub columns: Vec<Column>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Column {
    pub name: String,
    pub kind: Kind,
    #[serde(default)]
    pub about: String,
    /// The only values that may occur, for a column with words.
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Text,
    Number,
    Date,
}

impl Kind {
    fn arrow(self) -> DataType {
        match self {
            Self::Text => DataType::Utf8,
            Self::Number => DataType::Float64,
            Self::Date => DataType::Date32,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::Text => "words",
            Self::Number => "numbers",
            Self::Date => "dates",
        }
    }
}

/// The project's folder: `PROJECT_FOLDER`, or the closest folder with descriptions around the place where the program
/// was started, or around the program itself.
pub fn root() -> PathBuf {
    if let Some(folder) = std::env::var_os("PROJECT_FOLDER") {
        return PathBuf::from(folder);
    }
    let around = |place: PathBuf| {
        place
            .ancestors()
            .find(|folder| folder.join(PRODUCTS).is_dir())
            .map(Path::to_owned)
    };
    let places = [std::env::current_dir(), std::env::current_exe()];
    places
        .into_iter()
        .flatten()
        .find_map(around)
        .unwrap_or_else(|| PathBuf::from("."))
}

/// Every description, by the name of its file.
pub fn products(root: &Path) -> Result<Vec<Product>, String> {
    let folder = root.join(PRODUCTS);
    let entries =
        fs::read_dir(&folder).map_err(|e| format!("{} cannot be read: {e}", folder.display()))?;
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .collect();
    files.sort();
    files.iter().map(|file| product(file)).collect()
}

fn product(file: &Path) -> Result<Product, String> {
    let text =
        fs::read_to_string(file).map_err(|e| format!("{} cannot be read: {e}", file.display()))?;
    toml::from_str(&text).map_err(|e| format!("{}: {e}", file.display()))
}

impl Product {
    /// The table, with exactly the columns of the description. Fails if the file does not fit.
    pub fn open(&self, root: &Path) -> Result<RecordBatch, String> {
        let path = root.join(&self.file);
        let table = read(&path)
            .map_err(|e| format!("{} cannot be read from {}: {e}", self.name, path.display()))?;
        self.fit(&table)
    }

    fn fit(&self, table: &RecordBatch) -> Result<RecordBatch, String> {
        let (mut fields, mut arrays): (Vec<Field>, Vec<ArrayRef>) = (Vec::new(), Vec::new());
        for column in &self.columns {
            let wrong = |why: &str| format!("{}: the column “{}” {why}.", self.name, column.name);
            let found = table
                .column_by_name(&column.name)
                .ok_or_else(|| wrong("is missing"))?;
            let array = cast(found, &column.kind.arrow())
                .map_err(|_| wrong(&format!("does not have {}", column.kind.name())))?;
            // What cannot be read as a number or a date turns into nothing on the way.
            if array.null_count() > found.null_count() {
                return Err(wrong(&format!("does not only have {}", column.kind.name())));
            }
            if array.null_count() > 0 {
                return Err(wrong("has empty cells"));
            }
            if column.kind == Kind::Text && !column.values.is_empty() {
                let odd = array
                    .as_string::<i32>()
                    .iter()
                    .flatten()
                    .find(|value| !column.values.iter().any(|v| v == value));
                if let Some(odd) = odd {
                    return Err(wrong(&format!(
                        "has “{odd}”, which is not in its description"
                    )));
                }
            }
            fields.push(Field::new(&column.name, column.kind.arrow(), false));
            arrays.push(array);
        }
        RecordBatch::try_new(Arc::new(Schema::new(fields)), arrays).map_err(|e| e.to_string())
    }
}

fn read(path: &Path) -> Result<RecordBatch, String> {
    let mut file = File::open(path).map_err(|e| e.to_string())?;
    if path
        .extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("parquet"))
    {
        let reader = ParquetRecordBatchReaderBuilder::try_new(file).map_err(|e| e.to_string())?;
        let schema = reader.schema().clone();
        let parts: Vec<RecordBatch> = reader
            .build()
            .map_err(|e| e.to_string())?
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?;
        return concat_batches(&schema, &parts).map_err(|e| e.to_string());
    }
    let (schema, _) = Format::default()
        .with_header(true)
        .infer_schema(&mut file, None)
        .map_err(|e| e.to_string())?;
    file.rewind().map_err(|e| e.to_string())?;
    let schema = Arc::new(schema);
    let reader = ReaderBuilder::new(schema.clone())
        .with_header(true)
        .build(file)
        .map_err(|e| e.to_string())?;
    let parts: Vec<RecordBatch> = reader
        .collect::<Result<_, _>>()
        .map_err(|e| e.to_string())?;
    concat_batches(&schema, &parts).map_err(|e| e.to_string())
}

/// The weeks for the core, from the first description. Change this together with what the core computes.
pub fn weeks(root: &Path) -> Result<Vec<Week>, String> {
    let product = products(root)?
        .into_iter()
        .next()
        .ok_or(format!("There is no description in {PRODUCTS}."))?;
    let table = product.open(root)?;
    let column = |name: &str| {
        table.column_by_name(name).ok_or(format!(
            "{} does not describe a column “{name}”.",
            product.name
        ))
    };
    let (group, period, visits) = (column("group")?, column("period")?, column("visits")?);
    let (group, period, visits) = (
        group.as_string::<i32>(),
        period.as_string::<i32>(),
        visits.as_primitive::<Float64Type>(),
    );
    (0..table.num_rows())
        .map(|row| project_core::week(group.value(row), period.value(row), visits.value(row)))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn described() -> Product {
        product(&Path::new(env!("CARGO_MANIFEST_DIR")).join("products/weekly-visits.toml")).unwrap()
    }

    fn table(text: &str) -> Result<RecordBatch, String> {
        let file = std::env::temp_dir().join(format!(
            "project shared {:?}.csv",
            std::thread::current().id()
        ));
        fs::write(&file, text).unwrap();
        let read = read(&file);
        _ = fs::remove_file(file);
        described().fit(&read?)
    }

    #[test]
    fn a_table_that_fits_is_read() {
        let read = table("week,visits,period,group\n1,12,before,changed\n2,14.5,after,unchanged\n")
            .unwrap();
        assert_eq!(
            (read.num_rows(), read.num_columns()),
            (2, 3),
            "other columns stay out of it"
        );
        assert_eq!(
            read.column_by_name("visits")
                .unwrap()
                .as_primitive::<Float64Type>()
                .value(1),
            14.5
        );
    }

    #[test]
    fn a_table_that_does_not_fit_is_refused() {
        for (text, why) in [
            ("group,period\nchanged,before\n", "“visits” is missing"),
            (
                "group,period,visits\nchanged,before,many\n",
                "“visits” does not only have numbers",
            ),
            (
                "group,period,visits\nchanged,before,\nchanged,after,3\n",
                "“visits” has empty cells",
            ),
            (
                "group,period,visits\nChanged,before,3\n",
                "“group” has “Changed”, which is not in its description",
            ),
        ] {
            assert!(
                table(text).unwrap_err().contains(why),
                "{text}: {:?}",
                table(text)
            );
        }
    }

    #[test]
    fn the_core_gets_its_weeks() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        // As long as the description is about the example, both ways lead to the same weeks.
        if described().file == "research/example.csv" {
            assert_eq!(
                weeks(root).unwrap(),
                project_core::read(include_str!("../../research/example.csv")).unwrap()
            );
        }
    }
}
