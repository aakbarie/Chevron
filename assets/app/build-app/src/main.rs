//! Puts together what others get.
//!
//! - `cargo run -p build-app -- web` compiles `app` to WebAssembly, and puts everything that browsers load into `web`.
//! - `cargo run -p build-app -- serve` does the same, and then starts the server.
//! - `cargo run -p build-app -- desktop` puts the program with its own window into `desktop`.

use std::error::Error;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::{env, fs};

use wasm_bindgen_cli_support::Bindgen;

type Outcome = Result<(), Box<dyn Error>>;

const TARGET: &str = "wasm32-unknown-unknown";
const PROGRAM: &str = "%slug%-app";

fn main() -> Outcome {
    match env::args().nth(1).as_deref() {
        Some("web") => web(),
        Some("serve") => {
            web().and_then(|()| cargo(&["run", "-p", "project-server"], "The server stopped."))
        }
        Some("desktop") => desktop(),
        _ => Err("Say what to build: web, serve or desktop.".into()),
    }
}

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("it is in the project's folder")
        .to_owned()
}

fn target() -> PathBuf {
    env::var_os("CARGO_TARGET_DIR").map_or_else(|| root().join("target"), PathBuf::from)
}

fn cargo(arguments: &[&str], problem: &str) -> Outcome {
    let cargo = env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let ended = Command::new(cargo)
        .current_dir(root())
        .args(arguments)
        .status()?;
    if ended.success() {
        Ok(())
    } else {
        Err(problem.into())
    }
}

/// An empty folder in the project.
fn fresh(name: &str) -> Result<PathBuf, Box<dyn Error>> {
    let folder = root().join(name);
    if folder.exists() {
        fs::remove_dir_all(&folder)?;
    }
    fs::create_dir(&folder)?;
    Ok(folder)
}

fn web() -> Outcome {
    let problem = format!(
        "The page could not be built. If the target {TARGET} is missing, add it with: rustup target add {TARGET}"
    );
    cargo(
        &[
            "build",
            "-p",
            "project-app",
            "--features",
            "web",
            "--profile",
            "web",
            "--target",
            TARGET,
        ],
        &problem,
    )?;
    let web = fresh("web")?;
    let mut glue = Bindgen::new();
    glue.input_path(
        target()
            .join(TARGET)
            .join("web")
            .join(format!("{PROGRAM}.wasm")),
    )
    .out_name("app");
    glue.web(true)?.typescript(false).generate(&web)?;

    let title = fs::read_to_string(root().join("app/title.txt"))?;
    let title = title.trim().replace('&', "&amp;").replace('<', "&lt;");
    let page = fs::read_to_string(root().join("app/index.html"))?.replace("{title}", &title);
    fs::write(web.join("index.html"), page)?;
    println!(
        "The page is in the folder web. Visitors load {} KB.",
        fs::metadata(web.join("app_bg.wasm"))?.len() / 1024
    );
    Ok(())
}

fn desktop() -> Outcome {
    cargo(
        &[
            "build",
            "-p",
            "project-app",
            "--features",
            "desktop",
            "--release",
        ],
        "The window could not be built.",
    )?;
    let built = target().join("release");
    let folder = fresh("desktop")?;
    let program = format!("{PROGRAM}{}", env::consts::EXE_SUFFIX);
    fs::copy(built.join(&program), folder.join(&program))?;
    // With the GNU tools, the program looks for this library next to itself. Otherwise it is a part of the program.
    if cfg!(all(windows, target_env = "gnu")) {
        let kind = if env::consts::ARCH == "aarch64" {
            "arm64"
        } else {
            "x64"
        };
        let library = Path::new(kind).join("WebView2Loader.dll");
        let found = find(&built.join("build"), &library)
            .ok_or("WebView2Loader.dll is missing. Run cargo clean, and try again.")?;
        fs::copy(found, folder.join("WebView2Loader.dll"))?;
    }
    println!(
        "{program} is in the folder desktop, with everything it needs next to it. It reads the shared data of this project."
    );
    Ok(())
}

/// The first file with this ending in a folder, however deep.
fn find(folder: &Path, ending: &Path) -> Option<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(folder)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .collect();
    paths.sort();
    paths
        .iter()
        .find(|p| p.is_file() && p.ends_with(ending))
        .cloned()
        .or_else(|| {
            paths
                .iter()
                .filter(|p| p.is_dir())
                .find_map(|p| find(p, ending))
        })
}
