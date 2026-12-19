//! The loop: look at the screen, ask the model for one action, do it, repeat.
use crate::{input, input::Act, providers, quick, screen, AppState};
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};

#[derive(Deserialize, Serialize, Clone, Default, Debug)]
#[serde(default)]
pub struct Action {
    pub thought: String,
    pub action: String,
    pub x: Option<f64>,
    pub y: Option<f64>,
    /// Where a drag ends.
    pub x2: Option<f64>,
    pub y2: Option<f64>,
    pub text: String,
    pub keys: String,
    pub dy: f64,
    pub app: String,
    pub say: String,
}

impl Action {
    /// A short label for the step list.
    pub fn label(&self) -> String {
        let at = match (self.x, self.y) {
            (Some(x), Some(y)) => format!(" at {x:.0}, {y:.0}"),
            _ => String::new(),
        };
        match self.action.as_str() {
            "click" => format!("Click{at}"),
            "double_click" => format!("Double-click{at}"),
            "right_click" => format!("Right-click{at}"),
            "type" => format!("Type \"{}\"", short(&self.text, 48)),
            "key" => format!("Press {}", self.keys),
            "scroll" => format!("Scroll {}", if self.dy < 0.0 { "up" } else { "down" }),
            "open" => format!("Open {}", self.app),
            "move" => format!("Point{at}"),
            "drag" => format!("Drag from{}", at.trim_start_matches(" at")),
            "wait" => "Wait".into(),
            other => other.to_string(),
        }
    }
}

/// One scroll unit from the model, in the units the system scrolls by
/// (lines on macOS, wheel notches elsewhere).
const SCROLL_SCALE: f64 = if cfg!(target_os = "macos") { 3.0 } else { 1.0 };

fn short(s: &str, max: usize) -> String {
    if s.chars().count() <= max { s.to_string() } else { format!("{}…", s.chars().take(max).collect::<String>()) }
}

/// Finds the JSON object in a model reply, which may be wrapped in prose or code fences.
pub fn parse_action(reply: &str) -> Result<Action, String> {
    let start = reply.find('{').ok_or("no JSON object in the reply")?;
    let end = reply.rfind('}').ok_or("no JSON object in the reply")?;
    if end < start {
        return Err("no JSON object in the reply".into());
    }
    let action: Action = serde_json::from_str(&reply[start..=end]).map_err(|e| e.to_string())?;
    if action.action.is_empty() {
        return Err("the reply has no \"action\"".into());
    }
    Ok(action)
}

fn system_prompt(w: u32, h: u32) -> String {
    format!(
        r#"You are Nanodive, an agent that operates the user's computer for them. Each turn you receive the task, the actions taken so far, and a screenshot of the screen as it is now ({w}x{h} pixels, origin at the top left).

Reply with one JSON object and nothing else, for example:
{{"thought":"The search field is at the top.","action":"click","x":640,"y":52}}

Actions:
- click, double_click, right_click: x, y (pixel coordinates in the screenshot)
- move: x, y (hover without clicking, to reveal a menu or tooltip)
- drag: x, y (start) and x2, y2 (end), for sliders, moving files or windows, and selecting
- type: text (typed into the focused field; add x, y to click a field first)
- key: keys (for example "enter", "cmd+t", "ctrl+shift+p")
- scroll: dy (positive scrolls down; 5 is about half a screen), optional x, y to scroll a specific panel
- open: app (an application name or a web address)
- wait: waits one second for the screen to settle
- done: say (one or two sentences for the user: the result, or the answer to their question)
- ask: say (a question for the user, when you cannot continue without them)

One action per reply. Prefer "open" and keyboard shortcuts to hunting for icons. Click the centre of a control, not its edge. Each past action says whether the screen changed afterwards: if it did not, the action missed, so do something different instead of repeating it. Look at the screenshot before deciding, and answer with "done" as soon as the task is complete or the answer is visible; do not keep exploring.
Never type passwords or payment details, and never confirm a purchase, a payment, sending a message, or deleting something unless the task explicitly says to; use "ask" instead.
Operating system: {os}."#,
        os = std::env::consts::OS
    )
}

pub fn emit(app: &AppHandle, payload: Value) {
    let _ = app.emit("agent", &payload);
    let _ = app.state::<AppState>().events.send(payload.to_string());
}

/// Runs `f` on the main thread and waits for its result.
pub async fn on_main<T: Send + 'static>(app: &AppHandle, f: impl FnOnce() -> T + Send + 'static) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let _ = tx.send(f());
    })
    .map_err(|e| e.to_string())?;
    rx.await.map_err(|e| e.to_string())
}

async fn execute(app: &AppHandle, a: &Action, map: Option<screen::Map>) -> Result<(), String> {
    let at = match (a.x, a.y, map) {
        (Some(x), Some(y), Some(m)) => Some(m.to_screen(x, y)),
        _ => None,
    };
    let need_point = |name: &str| -> Result<(), String> {
        // Without a screenshot (instant commands) a click lands where the pointer is.
        if map.is_some() && at.is_none() { Err(format!("{name} needs x and y")) } else { Ok(()) }
    };
    let act = match a.action.as_str() {
        "click" => { need_point("click")?; Act::Click { at, button: 1, count: 1 } }
        "double_click" => { need_point("double_click")?; Act::Click { at, button: 1, count: 2 } }
        "right_click" => { need_point("right_click")?; Act::Click { at, button: 2, count: 1 } }
        "move" => Act::Move { at: at.ok_or("move needs x and y")? },
        "drag" => {
            let to = match (a.x2, a.y2, map) {
                (Some(x), Some(y), Some(m)) => m.to_screen(x, y),
                _ => return Err("drag needs x, y, x2 and y2".into()),
            };
            Act::Drag { from: at.ok_or("drag needs x, y, x2 and y2")?, to }
        }
        "type" => Act::Type { at, text: a.text.clone() },
        "key" => Act::Keys(a.keys.clone()),
        "scroll" => {
            let notches = if a.dy == 0.0 { 5.0 } else { a.dy.clamp(-30.0, 30.0) };
            Act::Scroll { at, dy: (notches * SCROLL_SCALE).round() as i32 }
        }
        "open" => {
            let target = if a.app.is_empty() { a.text.clone() } else { a.app.clone() };
            return tokio::task::spawn_blocking(move || input::open(&target)).await.map_err(|e| e.to_string())?;
        }
        "wait" => {
            tokio::time::sleep(Duration::from_secs(1)).await;
            return Ok(());
        }
        other => return Err(format!("unknown action \"{other}\"")),
    };
    // The bar floats above everything but is hidden from screenshots, so the
    // model may aim at something underneath it. Let the pointer pass through.
    let uses_pointer = !matches!(act, Act::Keys(_) | Act::Type { at: None, .. });
    if uses_pointer {
        // Show where the action will land a moment before it happens.
        if let Some((x, y)) = at {
            let _ = app.emit("pointer", json!({"x": x, "y": y, "action": a.action}));
            tokio::time::sleep(Duration::from_millis(170)).await;
        }
        crate::bubble_passthrough(app, true);
    }
    let result = on_main(app, move || input::perform(&act)).await;
    if uses_pointer {
        tokio::time::sleep(Duration::from_millis(60)).await;
        crate::bubble_passthrough(app, false);
    }
    result?
}

/// Runs one task to the end. `source` is "local" or "remote".
pub async fn run(app: AppHandle, task: String, source: &'static str) {
    let state = app.state::<AppState>();
    if state.running.swap(true, Ordering::SeqCst) {
        emit(&app, json!({"kind": "error", "message": "Already working on something. Stop it first."}));
        return;
    }
    state.stop.store(false, Ordering::SeqCst);
    crate::hush(&state);
    emit(&app, json!({"kind": "start", "task": task, "source": source}));
    let result = run_inner(&app, &task, source).await;
    state.running.store(false, Ordering::SeqCst);
    match result {
        Ok(message) => {
            if state.cfg.lock().unwrap().ui.speak {
                crate::speak(&state, &message);
            }
            emit(&app, json!({"kind": "done", "message": message}))
        }
        Err(message) => emit(&app, json!({"kind": "error", "message": message})),
    }
}

async fn run_inner(app: &AppHandle, task: &str, source: &str) -> Result<String, String> {
    let state = app.state::<AppState>();
    let cfg = state.cfg.lock().unwrap().clone();
    let stopped = || state.stop.load(Ordering::SeqCst);

    // The bubble holds keyboard focus after the user presses Enter in it;
    // hand focus back so typing reaches the app underneath.
    if source == "local" && !cfg.dry_run {
        crate::yield_focus(app).await;
    }

    if let Some(action) = quick::parse(task) {
        emit(app, json!({"kind": "step", "n": 1, "label": action.label(), "thought": "", "instant": true}));
        if cfg.dry_run {
            return Ok(format!("Dry run: would {}.", action.label().to_lowercase()));
        }
        execute(app, &action, None).await?;
        return Ok("Done.".into());
    }

    let provider = providers::resolve(&cfg, &cfg.provider)?;
    let mut history: Vec<String> = Vec::new();
    // What the screen looked like before the last action, and how often the
    // same action has now failed to change it.
    let mut before: Option<(Vec<u8>, String)> = None;
    let mut stuck = 0;

    for n in 1..=cfg.max_steps {
        if stopped() {
            return Ok("Stopped.".into());
        }
        emit(app, json!({"kind": "status", "state": "looking"}));
        let shot = tokio::task::spawn_blocking(|| screen::capture(1280, 60)).await.map_err(|e| e.to_string())??;
        if let Some((sig, label)) = before.take() {
            let moved = screen::changed(&sig, &shot.sig);
            if let Some(last) = history.last_mut() {
                last.push_str(if moved { " (the screen changed)" } else { " (the screen did NOT change)" });
            }
            stuck = if moved { 0 } else { stuck + 1 };
            if stuck >= 4 {
                return Err(format!(
                    "Stopped: the last {stuck} actions did nothing (last tried: {label}). Try saying it differently, or pick a stronger model in Settings."
                ));
            }
        }
        let b64 = base64::engine::general_purpose::STANDARD.encode(&shot.jpeg);
        let past = if history.is_empty() { "none yet".to_string() } else { history.join("\n") };
        let user = format!("Task: {task}\n\nActions so far:\n{past}\n\nWhat is the next action?");

        emit(app, json!({"kind": "status", "state": "thinking"}));
        let system = system_prompt(shot.w, shot.h);
        let reply = tokio::select! {
            r = providers::chat(&state.http, &provider, &system, &user, Some(&b64)) => r?,
            _ = state.stop_signal.notified() => return Ok("Stopped.".into()),
        };
        if stopped() {
            return Ok("Stopped.".into());
        }

        let action = match parse_action(&reply) {
            Ok(a) => a,
            Err(e) => {
                history.push(format!("{n}. (your reply was not valid: {e}. Reply with one JSON object.)"));
                continue;
            }
        };
        match action.action.as_str() {
            "done" | "ask" => {
                let say = if action.say.is_empty() { action.thought.clone() } else { action.say.clone() };
                return Ok(if say.is_empty() { "Done.".into() } else { say });
            }
            _ => {}
        }
        emit(app, json!({"kind": "step", "n": n, "label": action.label(), "thought": action.thought}));

        if cfg.dry_run {
            return Ok(format!("Dry run: would {}.", action.label().to_lowercase()));
        }
        let outcome = match execute(app, &action, Some(shot.map)).await {
            Ok(()) => "ok".to_string(),
            Err(e) => {
                // Shown to the user, and told to the model so it can try something else.
                emit(app, json!({"kind": "note", "message": e}));
                format!("failed: {e}")
            }
        };
        history.push(format!("{n}. {} -> {outcome}", action.label()));
        if action.action != "wait" {
            before = Some((shot.sig, action.label()));
        }
        tokio::time::sleep(Duration::from_millis(550)).await;
    }
    Ok(format!("Stopped after {} steps without finishing. Raise the limit in Settings or give a smaller task.", cfg.max_steps))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_plain_and_fenced_json() {
        let a = parse_action(r#"{"thought":"t","action":"click","x":10,"y":20.5}"#).unwrap();
        assert_eq!((a.action.as_str(), a.x, a.y), ("click", Some(10.0), Some(20.5)));
        let b = parse_action("Sure!\n```json\n{\"action\":\"key\",\"keys\":\"cmd+t\"}\n```").unwrap();
        assert_eq!(b.keys, "cmd+t");
    }

    #[test]
    fn rejects_replies_without_an_action() {
        assert!(parse_action("I clicked it").is_err());
        assert!(parse_action(r#"{"thought":"hmm"}"#).is_err());
    }

    #[test]
    fn labels() {
        let a = Action { action: "scroll".into(), dy: -3.0, ..Default::default() };
        assert_eq!(a.label(), "Scroll up");
    }
}
