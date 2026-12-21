//! Experience replay: a request that worked is kept as a recipe, and the
//! same request in the same place is done again from the recipe, with no
//! model call at all.
//!
//! Only steps that do not depend on where things are drawn are kept:
//! pressing or filling a control found by its name, keys, typing into the
//! focused field, scrolling, opening an app or address, and waiting. A
//! request that needed a click by position, a drag or anything risky is not
//! kept. When a control of the recipe cannot be found, the recipe is dropped
//! and the model carries on from where the replay stopped.
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// The most recipes kept; the least recently used goes first.
const KEEP: usize = 60;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Step {
    pub action: String,
    /// For "press" and "set": the kind and name of the control.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub label: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub keys: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub app: String,
    #[serde(default)]
    pub dy: f64,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
pub struct Recipe {
    /// The request, in the plain form `key` gives.
    pub task: String,
    /// Where it was done: the app in front and the site, if any.
    pub place: String,
    pub steps: Vec<Step>,
    pub uses: u32,
    /// Seconds since the Unix epoch.
    pub last: u64,
}

pub fn file(settings_file: &Path) -> PathBuf {
    settings_file.parent().unwrap_or(Path::new(".")).join("replay.json")
}

/// A request in a form where small differences do not matter: case,
/// punctuation and spacing. Works for any language.
pub fn key(task: &str) -> String {
    task.to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// The app in front and the site's host, which is what a recipe depends on.
pub fn place(app: &str, url: &str) -> String {
    let host = url.split("://").nth(1).unwrap_or("").split(['/', '?', '#']).next().unwrap_or("");
    let host = host.strip_prefix("www.").unwrap_or(host);
    if host.is_empty() { app.to_string() } else { format!("{app} {host}") }
}

fn now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn load(path: &Path) -> Vec<Recipe> {
    std::fs::read_to_string(path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

fn save(path: &Path, list: &[Recipe]) {
    if let Ok(text) = serde_json::to_string_pretty(list) {
        let _ = std::fs::write(path, text);
    }
}

pub fn find(path: &Path, task: &str, place: &str) -> Option<Recipe> {
    let task = key(task);
    load(path).into_iter().find(|r| r.task == task && r.place == place)
}

/// Keeps a request that worked, replacing any older recipe for it.
pub fn record(path: &Path, task: &str, place: &str, steps: Vec<Step>) {
    let task = key(task);
    if task.is_empty() || steps.is_empty() {
        return;
    }
    let mut list = load(path);
    list.retain(|r| !(r.task == task && r.place == place));
    list.push(Recipe { task, place: place.to_string(), steps, uses: 0, last: now() });
    list.sort_by_key(|r| std::cmp::Reverse(r.last));
    list.truncate(KEEP);
    save(path, &list);
}

pub fn used(path: &Path, task: &str, place: &str) {
    let task = key(task);
    let mut list = load(path);
    if let Some(r) = list.iter_mut().find(|r| r.task == task && r.place == place) {
        r.uses += 1;
        r.last = now();
        save(path, &list);
    }
}

/// Drops a recipe that no longer fits the screen.
pub fn forget(path: &Path, task: &str, place: &str) {
    let task = key(task);
    let mut list = load(path);
    let before = list.len();
    list.retain(|r| !(r.task == task && r.place == place));
    if list.len() != before {
        save(path, &list);
    }
}

/// Deletes every recipe.
pub fn clear(path: &Path) {
    let _ = std::fs::remove_file(path);
}

pub fn count(path: &Path) -> usize {
    load(path).len()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_differences_do_not_matter() {
        assert_eq!(key("Turn on  Dark Mode!"), key("turn on dark mode"));
        assert_eq!(key("Ouvre les Réglages."), "ouvre les réglages");
        assert_ne!(key("turn on dark mode"), key("turn off dark mode"));
    }

    #[test]
    fn place_is_app_and_site() {
        assert_eq!(place("Firefox", "https://www.bing.com/search?q=x"), "Firefox bing.com");
        assert_eq!(place("Finder", ""), "Finder");
    }

    #[test]
    fn kept_found_and_forgotten() {
        let dir = std::env::temp_dir().join(format!("nanodive-replay-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("replay.json");
        let step = Step { action: "press".into(), kind: "button".into(), label: "Dark".into(), text: String::new(), keys: String::new(), app: String::new(), dy: 0.0 };
        record(&path, "Turn on dark mode", "System Settings", vec![step.clone()]);
        let found = find(&path, "turn on dark mode.", "System Settings").unwrap();
        assert_eq!(found.steps, vec![step]);
        assert!(find(&path, "turn on dark mode", "Finder").is_none());
        forget(&path, "turn on dark mode", "System Settings");
        assert!(find(&path, "turn on dark mode", "System Settings").is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
