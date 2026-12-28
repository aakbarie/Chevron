//! Answers browsers and other programs. The numbers come from the core, and the data from `shared`.
//!
//! - `/` is the page, once `cargo run -p build-app -- web` has built it.
//! - `/api/estimate?level=0.95` is what the core finds in the shared data.
//! - `/api/weeks` has the weeks for the page. They are sums, without anything about single people. Keep it that way.
//! - `/api/shared` says which shared data there is, and whether it still fits its description.
//!
//! Only programs on this computer can reach it. `HOST` and `PORT` change that. There is no sign-in, so put it behind
//! something that has one before others can reach it.

use axum::extract::Query;
use axum::http::StatusCode;
use axum::response::{Html, IntoResponse};
use axum::routing::get;
use axum::{Json, Router};
use project_core::{Estimate, Week, difference};
use serde::{Deserialize, Serialize};
use tower_http::services::ServeDir;

/// What went wrong, for whoever asked.
struct Trouble(StatusCode, String);

impl IntoResponse for Trouble {
    fn into_response(self) -> axum::response::Response {
        #[derive(Serialize)]
        struct Said {
            error: String,
        }
        (self.0, Json(Said { error: self.1 })).into_response()
    }
}

/// Reading files takes a while, so other questions go on meanwhile.
async fn weeks() -> Result<Vec<Week>, Trouble> {
    let read = tokio::task::spawn_blocking(|| project_shared::weeks(&project_shared::root())).await;
    let problem = |e: String| Trouble(StatusCode::SERVICE_UNAVAILABLE, e);
    read.map_err(|e| problem(e.to_string()))?.map_err(problem)
}

#[derive(Deserialize)]
struct Asked {
    #[serde(default = "usual")]
    level: f64,
}

fn usual() -> f64 {
    0.95
}

async fn estimate(Query(asked): Query<Asked>) -> Result<Json<Estimate>, Trouble> {
    let found = difference(&weeks().await?, asked.level);
    found
        .map(Json)
        .map_err(|e| Trouble(StatusCode::UNPROCESSABLE_ENTITY, e))
}

#[derive(Serialize)]
struct Shared {
    name: String,
    owner: String,
    renewed: String,
    /// Why it cannot be used. Nothing if it can.
    trouble: Option<String>,
}

async fn shared() -> Result<Json<Vec<Shared>>, Trouble> {
    let look = || {
        let root = project_shared::root();
        let all = project_shared::products(&root)?;
        Ok(all
            .into_iter()
            .map(|p| Shared {
                trouble: p.open(&root).err(),
                name: p.name,
                owner: p.owner,
                renewed: p.renewed,
            })
            .collect())
    };
    let problem = |e: String| Trouble(StatusCode::SERVICE_UNAVAILABLE, e);
    tokio::task::spawn_blocking(look)
        .await
        .map_err(|e| problem(e.to_string()))?
        .map(Json)
        .map_err(problem)
}

fn routes() -> Router {
    let web = project_shared::root().join("web");
    let page = if web.join("index.html").is_file() {
        Router::new().fallback_service(ServeDir::new(web))
    } else {
        Router::new().route("/", get(nothing_yet))
    };
    page.route("/api/estimate", get(estimate))
        .route("/api/weeks", get(async || weeks().await.map(Json)))
        .route("/api/shared", get(shared))
}

async fn nothing_yet() -> Html<&'static str> {
    Html("<p>The page is not built yet. Run <code>cargo run -p build-app -- serve</code>.</p>")
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    let host = std::env::var("HOST").unwrap_or_else(|_| "127.0.0.1".into());
    let port = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(3000);
    let listener = tokio::net::TcpListener::bind((host.as_str(), port))
        .await
        .map_err(|e| match e.kind() {
            std::io::ErrorKind::AddrInUse => format!(
                "Another program already uses port {port}. Choose a different one with PORT."
            ),
            _ => format!("{host}:{port} cannot be used: {e}"),
        })?;
    println!("Ready at http://{}", listener.local_addr()?);
    Ok(axum::serve(listener, routes()).await?)
}
