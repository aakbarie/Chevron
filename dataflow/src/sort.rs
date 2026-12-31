//! What a file is, judged by its name. When in doubt, it is data.

use std::fs;
use std::path::Path;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Sort {
    /// Code and prose that someone wrote.
    Code,
    /// Belongs to a project and holds no data, such as a licence or the logo of an app.
    Part,
    /// Code together with its results.
    Notebook,
    /// It may hold data or results.
    Data,
    /// It holds passwords or keys.
    Secret,
}

fn file_and_ending(lower: &str) -> (&str, &str) {
    let file = lower.rsplit('/').next().unwrap_or(lower);
    (file, file.rsplit_once('.').map_or("", |f| f.1))
}

/// What a file is. The name is a path with forward slashes.
pub fn sort(name: &str) -> Sort {
    let lower = name.replace('\\', "/").to_lowercase();
    let (file, ending) = file_and_ending(&lower);
    if is_secret(file, ending) {
        return Sort::Secret;
    }
    if ending == "ipynb" {
        return if speaks_of_passwords(file) { Sort::Data } else { Sort::Notebook };
    }
    if is_code(file, ending) {
        // It may hold the passwords itself, or only ask for one.
        return if speaks_of_passwords(file) { Sort::Data } else { Sort::Code };
    }
    if is_part(&lower, file, ending) { Sort::Part } else { Sort::Data }
}

fn speaks_of_passwords(file: &str) -> bool {
    ["secret", "credential", "password", "passwd"].iter().any(|word| file.contains(word))
}

fn is_secret(file: &str, ending: &str) -> bool {
    // Made to be shared, with nothing filled in. What has no known kind still counts as data.
    if matches!(ending, "example" | "sample" | "template") {
        return false;
    }
    let settings = matches!(ending, "yaml" | "yml" | "toml") || !is_code(file, ending) && ending != "ipynb";
    file.starts_with(".env")
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].iter().any(|key| file.starts_with(key))
        || matches!(file, ".renviron" | ".netrc" | "_netrc" | ".pgpass" | "pgpass.conf" | ".pypirc" | ".git-credentials")
        || matches!(ending, "pem" | "key" | "pfx" | "p12" | "ppk" | "jks" | "keystore" | "kdbx")
        || settings && (speaks_of_passwords(file) || file.contains("token"))
}

fn is_code(file: &str, ending: &str) -> bool {
    if matches!(file, "dockerfile" | "makefile" | "description" | "readme" | "readme.txt" | "requirements.txt" | "package.json") {
        return true;
    }
    // Not here on purpose: csv, tsv, json, xml, txt, log and html, which often are data or reports made from it.
    matches!(
        ending,
        "md" | "markdown" | "rmd" | "qmd" | "tex" | "r" | "py" | "jl" | "sql" | "sas" | "do" | "rs" | "toml" | "js" | "mjs" | "jsx"
            | "ts" | "tsx" | "vue" | "svelte" | "css" | "scss" | "sh" | "bash" | "ps1" | "psm1" | "bat" | "yaml" | "yml" | "java" | "kt"
            | "scala" | "c" | "h" | "cc" | "cpp" | "hpp" | "cs" | "go" | "rb" | "php" | "swift" | "lua" | "pl" | "tf" | "cmake"
            | "gradle" | "proto" | "graphql"
    )
}

fn is_part(lower: &str, file: &str, ending: &str) -> bool {
    let folder = lower.strip_suffix(file).unwrap_or("");
    let for_web = folder.split('/').any(|f| matches!(f, "www" | "assets" | "static" | "public" | "templates"));
    // The pictures of a user guide, which somebody has looked at before they went in.
    let for_guide = format!("/{folder}").contains("/docs/images/");
    matches!(
        file,
        ".gitignore" | ".gitattributes" | ".editorconfig" | ".lintr" | ".rprofile" | ".python-version" | "namespace" | "license"
            | "license.txt" | "runtime.txt" | "uv.lock"
    ) || matches!(ending, "bib" | "csl" | "rd" | "ico" | "woff" | "woff2")
        || for_web && matches!(ending, "html" | "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp" | "ttf")
        || for_guide && matches!(ending, "png" | "jpg" | "jpeg" | "gif" | "svg" | "webp")
}

pub(crate) fn is_notebook(name: &str) -> bool {
    file_and_ending(&name.to_lowercase()).1 == "ipynb"
}

/// Whether a notebook still holds what its code printed and drew. If that is not certain, it does.
pub fn has_results(notebook: &str) -> bool {
    let Ok(all) = serde_json::from_str::<serde_json::Value>(notebook) else { return true };
    let Some(cells) = all["cells"].as_array() else { return true };
    cells.iter().any(|cell| cell["outputs"].as_array().is_some_and(|o| !o.is_empty()) || cell["attachments"].as_object().is_some_and(|a| !a.is_empty()))
}

/// What someone wrote in a file: its text, and from a notebook only the cells without their results.
pub fn written(path: &Path) -> Option<String> {
    written_in(&path.to_string_lossy(), &fs::read(path).ok()?)
}

/// The same for a file with this name that somebody else has read, for example on a server.
pub fn written_in(name: &str, bytes: &[u8]) -> Option<String> {
    if bytes.contains(&0) {
        return None;
    }
    let text = String::from_utf8_lossy(bytes).replace("\r\n", "\n");
    if !is_notebook(name) {
        return Some(text.strip_prefix('\u{feff}').map(str::to_owned).unwrap_or(text));
    }
    let notebook: serde_json::Value = serde_json::from_str(&text).ok()?;
    let mut out = String::new();
    for cell in notebook["cells"].as_array()? {
        match &cell["source"] {
            serde_json::Value::Array(lines) => out.extend(lines.iter().filter_map(|l| l.as_str())),
            serde_json::Value::String(all) => out.push_str(all),
            _ => {}
        }
        out.push_str("\n\n");
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_tells_what_a_file_is() {
        for (sorted, names) in [
            (Sort::Code, "a.R b/c.py README Dockerfile notes/x.md token.R id_lookup.R design-tokens.css _quarto.yml requirements.txt A\\B.SQL"),
            (Sort::Part, "LICENSE .gitignore refs.bib www/logo.png app/static/index.html .Rprofile docs/images/start.png x/Docs/Images/a.PNG"),
            (Sort::Notebook, "a.ipynb x/B.IPYNB"),
            (Sort::Data, "patients.csv a.json a.xlsx a.rds a.parquet report.html a.log dump.txt logo.png noext db_credentials.py passwords.ipynb id_map.csv www/a.csv data docs/images/a.csv docs/a.png olddocs/images/a.png"),
            (Sort::Secret, ".env .env.local .Renviron id_rsa key.pem secrets.yaml tokens.json passwords.txt x/credentials.toml a.kdbx passwords"),
        ] {
            for name in names.split(' ') {
                assert_eq!(sort(name), sorted, "{name}");
            }
        }
    }

    #[test]
    fn a_notebook_has_results_unless_it_certainly_has_none() {
        assert!(!has_results(r#"{"cells":[{"cell_type":"code","source":["1"],"outputs":[]},{"source":"text"}]}"#));
        assert!(has_results(r#"{"cells":[{"source":["1"],"outputs":[{"output_type":"stream","text":["x"]}]}]}"#));
        assert!(has_results(r#"{"cells":[{"source":"![](attachment:a.png)","attachments":{"a.png":{"image/png":"x"}}}]}"#));
        for unknown in ["", "{}", "[]", "{\"worksheets\":[]}"] {
            assert!(has_results(unknown), "{unknown}");
        }
    }
}
