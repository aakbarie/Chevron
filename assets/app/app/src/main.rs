//! What people see. The same page runs in a browser and in a window of its own, and the core computes for both.

// On Windows, the finished program opens without a console behind it.
#![cfg_attr(
    all(feature = "desktop", not(debug_assertions)),
    windows_subsystem = "windows"
)]

use dioxus::prelude::*;
use project_core::{Means, Week, difference, means};

const LEVELS: [f64; 3] = [0.90, 0.95, 0.99];

fn main() {
    #[cfg(feature = "desktop")]
    dioxus::LaunchBuilder::new().with_cfg(window()).launch(page);
    #[cfg(not(feature = "desktop"))]
    dioxus::launch(page);
}

#[cfg(feature = "desktop")]
fn window() -> dioxus::desktop::Config {
    use dioxus::desktop::{Config, WindowBuilder};
    let title = include_str!("../title.txt").trim();
    Config::new()
        .with_menu(None)
        .with_window(WindowBuilder::new().with_title(title))
}

/// A browser asks the server for the weeks.
#[cfg(feature = "web")]
async fn weeks() -> Result<Vec<Week>, String> {
    let answer = gloo_net::http::Request::get("/api/weeks")
        .send()
        .await
        .map_err(|_| "The server does not answer.")?;
    if !answer.ok() {
        return Err(answer.text().await.unwrap_or_default());
    }
    answer.json().await.map_err(|e| e.to_string())
}

/// A window reads the shared data by itself.
#[cfg(all(feature = "desktop", not(feature = "web")))]
async fn weeks() -> Result<Vec<Week>, String> {
    project_shared::weeks(&project_shared::root())
}

#[cfg(not(any(feature = "web", feature = "desktop")))]
async fn weeks() -> Result<Vec<Week>, String> {
    Err("Choose where to run: --features web or --features desktop.".into())
}

fn page() -> Element {
    let weeks = use_resource(weeks);
    let mut level = use_signal(|| 0.95);
    let found = use_memo(move || {
        let weeks = weeks.read();
        let weeks = weeks.as_ref()?.as_ref();
        Some(
            weeks
                .map_err(Clone::clone)
                .and_then(|weeks| Ok((difference(weeks, level())?, means(weeks)?))),
        )
    });
    rsx! {
        style { {include_str!("../style.css")} }
        main {
            h1 { {include_str!("../title.txt").trim()} }
            match found() {
                None => rsx! { p { class: "soft", "Reading…" } },
                Some(Err(trouble)) => rsx! { p { role: "alert", "{trouble}" } },
                Some(Ok((estimate, means))) => rsx! {
                    p {
                        "Where something changed, there were "
                        strong { "{estimate.effect.abs():.1} {more(estimate.effect)} visits a week" }
                        " than without the change. The confidence interval is {estimate.low:.1} to {estimate.high:.1}."
                    }
                    div { class: "levels", role: "group", aria_label: "Confidence level",
                        for choice in LEVELS {
                            button { aria_pressed: level() == choice, onclick: move |_| level.set(choice), "{choice * 100.0:.0}%" }
                        }
                    }
                    {plot(means)}
                    p { class: "soft", "Mean visits a week, before and after. From {estimate.weeks} weeks, by difference in differences." }
                },
            }
        }
    }
}

fn more(effect: f64) -> &'static str {
    if effect < 0.0 { "fewer" } else { "more" }
}

/// Two lines: the groups that changed and the ones that did not.
fn plot(means: Means) -> Element {
    let all = [means.changed, means.unchanged].concat();
    let (low, high) = all.iter().fold((f64::MAX, f64::MIN), |(low, high), v| {
        (low.min(*v), high.max(*v))
    });
    let y = move |value: f64| 160.0 - (value - low) / (high - low).max(1e-9) * 130.0;
    let groups = [
        ("unchanged", "Unchanged", means.unchanged),
        ("changed", "Changed", means.changed),
    ];
    rsx! {
        svg { view_box: "0 0 560 200", role: "img", "aria-label": "Mean visits before and after, for both groups",
            for (class, group, [before, after]) in groups {
                line { class, x1: "60", x2: "430", y1: "{y(before)}", y2: "{y(after)}" }
                for (x, value) in [(60, before), (430, after)] {
                    circle { class, cx: "{x}", cy: "{y(value)}", r: "5" }
                }
                text { x: "46", y: "{y(before) + 4.0}", text_anchor: "end", "{before:.0}" }
                text { x: "444", y: "{y(after) + 4.0}", "{after:.0}  {group}" }
            }
            text { x: "60", y: "192", text_anchor: "middle", "Before" }
            text { x: "430", y: "192", text_anchor: "middle", "After" }
        }
    }
}
