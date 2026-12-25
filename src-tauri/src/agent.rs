//! The loop: look at the screen, ask the model for one action, do it, repeat.
use crate::ax;
use crate::memory;
use crate::replay;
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
    /// Set by the model when the action sends, deletes, pays or enters a secret.
    pub risk: String,
    /// The number of a listed control, for "press" and "set".
    pub id: Option<usize>,
    /// The name of that control, filled in from the list for display.
    #[serde(skip_deserializing)]
    pub target: String,
    /// The kind of that control ("button", "field" and so on).
    #[serde(skip_deserializing)]
    pub target_kind: String,
}

impl Action {
    /// A short label for the step list.
    pub fn label(&self) -> String {
        let at = match (self.x, self.y) {
            (Some(x), Some(y)) => format!(" at {x:.0}, {y:.0}"),
            _ => String::new(),
        };
        match self.action.as_str() {
            "press" => format!("Press \"{}\"", self.target),
            "set" => format!("Fill \"{}\" with \"{}\"", self.target, short(&self.text, 40)),
            "click" => format!("Click{at}"),
            "double_click" => format!("Double-click{at}"),
            "right_click" => format!("Right-click{at}"),
            "type" => format!("Type \"{}\"", short(&self.text, 48)),
            "key" => format!("Press {}", self.keys),
            "scroll" => format!("Scroll {}", if self.dy < 0.0 { "up" } else { "down" }),
            "open" => format!("Open {}", self.app),
            "move" => format!("Point{at}"),
            "drag" => match (self.x2, self.y2) {
                (Some(x2), Some(y2)) => format!("Drag from{} to {x2:.0}, {y2:.0}", at.trim_start_matches(" at")),
                _ => "Drag".into(),
            },
            "wait" => "Wait".into(),
            "lookup" => format!("Look up \"{}\"", short(&self.text, 48)),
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

/// The most actions taken from one reply.
const MAX_BATCH: usize = 6;

/// Finds the JSON object in a model reply, which may be wrapped in prose or
/// code fences. A reply is one action, or `{"thought": ..., "actions": [...]}`.
pub fn parse_actions(reply: &str) -> Result<Vec<Action>, String> {
    let start = reply.find('{').ok_or("no JSON object in the reply")?;
    let end = reply.rfind('}').ok_or("no JSON object in the reply")?;
    if end < start {
        return Err("no JSON object in the reply".into());
    }
    let value: Value = serde_json::from_str(&reply[start..=end]).map_err(|e| e.to_string())?;
    let mut list: Vec<Action> = match value.get("actions") {
        Some(Value::Array(items)) => items.iter().take(MAX_BATCH).map(|v| serde_json::from_value(v.clone())).collect::<Result<_, _>>().map_err(|e| e.to_string())?,
        _ => vec![serde_json::from_value(value.clone()).map_err(|e| e.to_string())?],
    };
    // A thought written once for the whole list belongs to its first action.
    if let (Some(first), Some(thought)) = (list.first_mut(), value["thought"].as_str()) {
        if first.thought.is_empty() {
            first.thought = thought.to_string();
        }
    }
    if list.is_empty() || list.iter().any(|a| a.action.is_empty()) {
        return Err("the reply has no \"action\"".into());
    }
    Ok(list)
}

/// Picks finished actions out of a reply that is still being written, so
/// each can run while the model writes the next. Only replies with an
/// "actions" list are read this way; a single action waits for the end.
#[derive(Default)]
pub struct Unfolding {
    /// How many actions have been handed out.
    taken: usize,
    thought: Option<String>,
}

impl Unfolding {
    /// The actions completed since the last call, given the whole reply so far.
    pub fn feed(&mut self, reply: &str) -> Vec<Action> {
        let Some(key) = reply.find("\"actions\"") else { return Vec::new() };
        if self.thought.is_none() {
            // The thought is written before the list.
            self.thought = Some(
                reply[..key]
                    .find("\"thought\"")
                    .and_then(|t| string_after(&reply[t + 9..key]))
                    .unwrap_or_default(),
            );
        }
        let Some(open) = reply[key..].find('[').map(|i| key + i) else { return Vec::new() };
        let mut found = Vec::new();
        let (mut depth, mut start, mut in_str, mut escaped) = (0usize, 0usize, false, false);
        for (i, c) in reply[open + 1..].char_indices() {
            let at = open + 1 + i;
            if in_str {
                match (escaped, c) {
                    (true, _) => escaped = false,
                    (false, '\\') => escaped = true,
                    (false, '"') => in_str = false,
                    _ => {}
                }
                continue;
            }
            match c {
                '"' => in_str = true,
                '{' => {
                    if depth == 0 {
                        start = at;
                    }
                    depth += 1;
                }
                '}' => {
                    depth = depth.saturating_sub(1);
                    if depth == 0 {
                        found.push(&reply[start..=at]);
                    }
                }
                ']' if depth == 0 => break,
                _ => {}
            }
        }
        let mut out = Vec::new();
        for text in found.iter().skip(self.taken).take(MAX_BATCH.saturating_sub(self.taken)) {
            self.taken += 1;
            let Ok(mut action) = serde_json::from_str::<Action>(text) else { continue };
            if self.taken == 1 && action.thought.is_empty() {
                action.thought = self.thought.clone().unwrap_or_default();
            }
            if !action.action.is_empty() {
                out.push(action);
            }
        }
        out
    }

    /// Whether any action came out of the list.
    pub fn started(&self) -> bool {
        self.taken > 0
    }
}

/// The JSON string that follows a key, such as `: "text"`, once it is complete.
fn string_after(rest: &str) -> Option<String> {
    let open = rest.find('"')?;
    let mut escaped = false;
    for (i, c) in rest[open + 1..].char_indices() {
        match (escaped, c) {
            (true, _) => escaped = false,
            (false, '\\') => escaped = true,
            (false, '"') => return serde_json::from_str(&rest[open..=open + 1 + i]).ok(),
            _ => {}
        }
    }
    None
}

#[cfg(test)]
pub fn parse_action(reply: &str) -> Result<Action, String> {
    parse_actions(reply).map(|mut list| list.remove(0))
}

/// Models differ in how they name a point. Most use the pixels of the image
/// they were sent; Gemini models answer on a grid of 0 to 1000 each way.
fn uses_grid(provider: &providers::Resolved) -> bool {
    provider.spec.id == "gemini" || provider.model.to_lowercase().contains("gemini")
}

/// What `run_inner` returns when speech from an open microphone turned out
/// not to be meant for Nanodive.
const IGNORED: &str = "\u{0}ignored";

fn system_prompt(w: u32, h: u32, grid: bool, ambient: bool, learn: bool, lookup: bool) -> String {
    let overheard = if ambient {
        "\nThis request was picked up by an always-on microphone, in whatever language the user speaks. It may be an instruction for you, or it may be someone talking to another person, a video, or a misheard noise. If it is not clearly something to do on the computer or a question for you, reply only {\"action\":\"ignore\"} and do nothing."
    } else {
        ""
    };
    let remember = if learn {
        "\n- remember: text (saves one lasting fact about the user or how they want things done, when they tell you something worth keeping for next time; put it in a list with the rest of your actions)"
    } else {
        ""
    };
    let lookup = if lookup {
        "\n- lookup: text (searches the web and gives you the best pages with short extracts, without touching the screen. Use it for questions about facts, news, prices or how to do something, and to find the right address to open. Then answer with done, or open the page. Not for what is on the user's own screen or accounts)"
    } else {
        ""
    };
    let space = if grid {
        "a screenshot of the screen as it is now. Give every x and y on a grid that runs from 0 to 1000 across the screenshot and 0 to 1000 down it, with the origin at the top left".to_string()
    } else {
        format!("a screenshot of the screen as it is now ({w}x{h} pixels, origin at the top left)")
    };
    let unit = if grid { "on the 0 to 1000 grid" } else { "pixel coordinates in the screenshot" };
    format!(
        r#"You are Nanodive, an agent that operates the user's computer for them. Each turn you receive the task, the actions taken so far, and {space}.

Reply with one JSON object and nothing else, for example:
{{"thought":"The search field is at the top.","action":"click","x":640,"y":52}}

Actions:
- press: id (presses a control from the numbered list, when one is given: exact, and the fastest way to act)
- set: id, text (replaces the text of a listed field; use it for every field of a form, one "set" per field)
- click, double_click, right_click: x, y ({unit}; for things that are not in the list)
- move: x, y (hover without clicking, to reveal a menu or tooltip)
- drag: x, y (start) and x2, y2 (end), for sliders, moving files or windows, and selecting
- type: text (typed into the focused field; add x, y to click a field first, always when a form has more than one field)
- key: keys (for example "enter", "cmd+t", "ctrl+shift+p")
- scroll: dy (positive scrolls down; 5 is about half a screen), optional x, y to scroll a specific panel
- open: app (an application name or a web address)
- wait: waits one second for the screen to settle
- done: say (one or two sentences for the user: the result, or the answer to their question)
- ask: say (a question for the user, when you cannot continue without them){remember}{lookup}

To save time, when the next few actions do not depend on seeing the result of the one before (pressing several listed controls, clicking a field then typing then pressing enter), reply with several at once:
{{"thought":"Enter the sum.","actions":[{{"action":"press","id":3}},{{"action":"press","id":7}},{{"action":"key","keys":"enter"}}]}}
At most 6. When the request is one direct thing ("click the third result", "open the menu", "press play") or a form to fill in from details the user gave, do it and end the same list with "done", so the user is not kept waiting for a second look:
{{"thought":"The third result is the Wikipedia link.","actions":[{{"action":"click","x":350,"y":575}},{{"action":"done","say":"Opened the third result."}}]}}
Leave "done" out only when you must see the result to know what to do next. Otherwise reply with one action.
Prefer listed controls, "open" and keyboard shortcuts to hunting for icons by pixel. Click the centre of a control, not its edge. Each past action says whether the screen changed afterwards: if it did not, the action missed, so do something different instead of repeating it. Look at the screenshot before deciding, and answer with "done" as soon as the task is complete or the answer is visible; do not keep exploring.
The user talks to you in a running conversation: a new request usually continues the earlier ones and is about what is in front now ("search for X" on a site means that site's own search; "click login" means the login on this page). Never start over somewhere else unless asked.
Never invent or look for passwords or payment details. Type one only when the user gave it to you in the task itself, and mark that action "risk":"password". Never confirm a purchase, a payment, sending a message, or deleting something unless the task explicitly says to; use "ask" instead.
When the task does say to, add "risk" to that action: "send" (sends or posts something, submits a form), "delete" (removes something), "pay" (spends money) or "password" (types a secret). The user gets a few seconds to cancel it.
Reply to the user in the language they used. Requests may come in any language.{overheard}
Operating system: {os}."#,
        os = std::env::consts::OS
    )
}

/// What kind of harm an action could do, if any: "send", "delete", "pay" or
/// "password". The model's own flag counts, and so do the words it used and
/// the keys it wants to press, so a model that forgets the flag is still caught.
#[cfg(test)]
pub fn risk_of(a: &Action) -> Option<&'static str> {
    risk_in(a, true)
}

/// `whole_reply` says the thought describes this action alone. In a list of
/// actions the thought covers all of them, so it cannot be held against one.
pub fn risk_in(a: &Action, whole_reply: bool) -> Option<&'static str> {
    const KINDS: [&str; 4] = ["send", "delete", "pay", "password"];
    if let Some(kind) = KINDS.iter().find(|k| a.risk.eq_ignore_ascii_case(k)) {
        return Some(kind);
    }
    if !matches!(a.action.as_str(), "click" | "double_click" | "key" | "type" | "press" | "set") {
        return None;
    }
    if a.action == "key" {
        let keys: Vec<String> = a.keys.to_lowercase().split('+').map(|k| k.trim().to_string()).collect();
        let has = |names: &[&str]| keys.iter().any(|k| names.contains(&k.as_str()));
        let modified = has(&["cmd", "command", "meta", "super", "win", "ctrl", "control"]);
        if modified && has(&["enter", "return"]) {
            return Some("send");
        }
        if (modified || has(&["shift"])) && has(&["backspace", "delete", "del"]) {
            return Some("delete");
        }
    }
    let said = format!("{} {}", if whole_reply { a.thought.as_str() } else { "" }, a.target).to_lowercase();
    let words: Vec<&str> = said.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).collect();
    let any = |list: &[&str]| words.iter().any(|w| list.contains(w));
    if any(&["password", "passcode", "passphrase"]) {
        Some("password")
    } else if any(&["pay", "buy", "purchase", "checkout", "order"]) {
        Some("pay")
    } else if any(&["delete", "remove", "trash", "erase", "discard"]) {
        Some("delete")
    } else if any(&["send", "submit", "post", "publish", "reply"]) {
        Some("send")
    } else {
        None
    }
}

/// Waits for the user's answer to a question the bar is showing. None means
/// the time ran out; stopping the task counts as "no".
async fn decision(state: &AppState, limit: Option<Duration>) -> Option<bool> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    *state.decision.lock().unwrap() = Some(tx);
    let timer = async {
        match limit {
            Some(d) => tokio::time::sleep(d).await,
            None => std::future::pending().await,
        }
    };
    let answer = tokio::select! {
        a = rx => Some(a.unwrap_or(false)),
        _ = state.stop_signal.notified() => Some(false),
        _ = timer => None,
    };
    state.decision.lock().unwrap().take();
    answer
}

/// True while the user is moving the mouse themselves.
async fn user_is_moving(app: &AppHandle) -> bool {
    let first = on_main(app, input::pointer).await.ok().flatten();
    tokio::time::sleep(Duration::from_millis(70)).await;
    let second = on_main(app, input::pointer).await.ok().flatten();
    match (first, second) {
        (Some(a), Some(b)) => (a.0 - b.0).abs() + (a.1 - b.1).abs() > 4,
        _ => false,
    }
}

const CONFIRM_SECONDS: u64 = 5;

pub fn emit(app: &AppHandle, payload: Value) {
    crate::trace(format_args!("agent: {}", payload.to_string().chars().take(160).collect::<String>()));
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

async fn execute(app: &AppHandle, a: &Action, map: Option<screen::Map>, tree: Option<&ax::Tree>) -> Result<(), String> {
    // A listed control is pressed or filled in directly: the pointer stays where the user left it.
    if matches!(a.action.as_str(), "press" | "set") {
        let element = a.id.and_then(|id| tree?.get(id)).ok_or("that control is not in the list; use click with x and y instead")?;
        let _ = app.emit("pointer", json!({"x": element.cx, "y": element.cy, "action": "click", "points": true}));
        tokio::time::sleep(Duration::from_millis(90)).await;
        return if a.action == "press" { element.press() } else { element.set_text(&a.text) };
    }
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
            tokio::task::spawn_blocking(move || input::open(&target)).await.map_err(|e| e.to_string())??;
            // An app needs a moment to come to the front and draw its window.
            tokio::time::sleep(Duration::from_millis(800)).await;
            return Ok(());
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
            tokio::time::sleep(Duration::from_millis(110)).await;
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

/// Notices a task going in circles: round after round of the same kind of
/// thing, with the screen each time back to nearly what it was. A small
/// detail that did change must not pass for progress.
#[derive(Default)]
struct Circles {
    /// Each round's screen before it acted, and the kinds of things it did.
    rounds: Vec<(Vec<u8>, String)>,
    /// Rounds that looked like repeats since the screen last moved on.
    repeats: usize,
}

impl Circles {
    /// Takes the screen as it is now. True when this looks like going round.
    fn look(&mut self, sig: &[u8]) -> bool {
        let same = match self.rounds.last() {
            Some((_, last)) => self.rounds.iter().rev().take(6).filter(|(s, did)| did == last && screen::nearly_same(s, sig)).count(),
            None => 0,
        };
        // One round done a little differently does not start the count again;
        // a screen that has really moved on does.
        if same >= 2 {
            self.repeats += 1;
        } else if same == 0 {
            self.repeats = 0;
        }
        same >= 2
    }

    /// Adds a finished round. What was typed counts, where it was clicked
    /// does not: missing by a little less each time is still going round.
    fn acted(&mut self, sig: Vec<u8>, did: String) {
        self.rounds.push((sig, did));
        if self.rounds.len() > 12 {
            self.rounds.remove(0);
        }
    }
}

/// After this many repeated rounds the task is given up, not paid for further.
const MAX_REPEATS: usize = 6;

/// Whether another window came in front of the page or app being worked on.
/// Moving to another page is not that, and neither is opening something.
fn covered(app: &str, url: &str, app_now: &str, url_now: &str, opened: bool) -> bool {
    !opened && (app != app_now || (!url.is_empty() && url_now.is_empty()))
}

/// A step that worked, as a recipe keeps it. None when it depends on where
/// something was drawn, which may be elsewhere next time.
fn to_step(a: &Action) -> Option<replay::Step> {
    let mut step = replay::Step { action: a.action.clone(), kind: String::new(), label: String::new(), text: String::new(), keys: String::new(), app: String::new(), dy: 0.0 };
    match a.action.as_str() {
        "press" | "set" if !a.target.trim().is_empty() => {
            step.kind = a.target_kind.clone();
            step.label = a.target.clone();
            step.text = a.text.clone();
        }
        "key" => step.keys = a.keys.clone(),
        "open" => step.app = a.app.clone(),
        "type" if a.x.is_none() => step.text = a.text.clone(),
        "scroll" if a.x.is_none() => step.dy = a.dy,
        "wait" => {}
        _ => return None,
    }
    Some(step)
}

/// Does a saved recipe again. On failure, says how many steps were done and why it stopped.
async fn replay_recipe(app: &AppHandle, cfg: &crate::config::Config, recipe: &replay::Recipe) -> Result<(), (usize, String)> {
    let state = app.state::<AppState>();
    for (k, step) in recipe.steps.iter().enumerate() {
        if state.stop.load(Ordering::SeqCst) {
            return Err((k, "the user stopped it".into()));
        }
        let action = Action {
            action: step.action.clone(),
            text: step.text.clone(),
            keys: step.keys.clone(),
            app: step.app.clone(),
            dy: step.dy,
            target: step.label.clone(),
            target_kind: step.kind.clone(),
            ..Default::default()
        };
        emit(app, json!({"kind": "step", "n": k + 1, "label": action.label(), "thought": "", "replay": true}));
        if cfg.pause_on_input && user_is_moving(app).await {
            return Err((k, "the user took the mouse".into()));
        }
        let done = if matches!(step.action.as_str(), "press" | "set") {
            // The control may take a moment to appear after the step before.
            let mut result = Err(format!("\"{}\" was not on screen", step.label));
            for _ in 0..8 {
                let tree = tokio::task::spawn_blocking(ax::snapshot).await.ok().flatten();
                if let Some(element) = tree.as_ref().and_then(|t| t.items.iter().find(|e| e.kind == step.kind && e.label == step.label)) {
                    result = if step.action == "press" { element.press() } else { element.set_text(&step.text) };
                    break;
                }
                tokio::time::sleep(Duration::from_millis(200)).await;
            }
            result
        } else {
            execute(app, &action, None, None).await
        };
        if let Err(e) = done {
            return Err((k, e));
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    Ok(())
}

/// Escape pressed twice within this long stops the task, from any app.
const DOUBLE_ESCAPE: Duration = Duration::from_millis(700);

/// While a task runs, Escape pressed twice in a row stops it, wherever the
/// focus is. The key is only read, never taken: Escape still reaches the app.
fn watch_escape(app: &AppHandle) {
    let app = app.clone();
    tokio::spawn(async move {
        let state = app.state::<AppState>();
        let (mut was_down, mut last_press) = (input::escape_down(), None::<std::time::Instant>);
        while state.running.load(Ordering::SeqCst) {
            let down = input::escape_down();
            if down && !was_down {
                let now = std::time::Instant::now();
                if last_press.is_some_and(|t| now - t < DOUBLE_ESCAPE) {
                    crate::stop_now(&state);
                    emit(&app, json!({"kind": "note", "message": "Stopped: Escape pressed twice.", "tone": "info"}));
                    return;
                }
                last_press = Some(now);
            }
            was_down = down;
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    });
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
    watch_escape(&app);
    let started = std::time::Instant::now();
    let result = run_inner(&app, &task, source).await;
    let seconds = (started.elapsed().as_secs_f64() * 10.0).round() / 10.0;
    {
        // Remember this request for a few minutes, for follow-ups.
        let mut recent = state.recent.lock().unwrap();
        let outcome = match &result { Ok(m) => m.clone(), Err(e) => format!("failed: {e}") };
        if outcome != IGNORED {
            recent.push((std::time::Instant::now(), task.clone(), outcome.chars().take(160).collect()));
            if state.cfg.lock().unwrap().memory {
                memory::log(&memory::folder(&state.cfg_path), &task, &outcome);
            }
        }
        let keep = recent.len().saturating_sub(6);
        recent.drain(..keep);
    }
    state.running.store(false, Ordering::SeqCst);
    match result {
        Ok(message) if message == IGNORED => emit(&app, json!({"kind": "ignored"})),
        Ok(message) => {
            if state.cfg.lock().unwrap().ui.speak {
                crate::speak(&state, &message);
            }
            // Once, after a few successful requests, mention that the phone can do this too.
            let tip = {
                let mut cfg = state.cfg.lock().unwrap();
                cfg.ui.tasks_done = cfg.ui.tasks_done.saturating_add(1);
                let due = cfg.ui.tasks_done == 5 && !cfg.ui.phone_tip_seen && cfg.remote.account_token.is_empty() && source != "remote";
                if cfg.ui.tasks_done <= 5 {
                    let _ = cfg.save(&state.cfg_path);
                }
                due
            };
            emit(&app, json!({"kind": "done", "message": message, "seconds": seconds, "tip": if tip { "phone" } else { "" }}))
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

    // Where the user is right now decides what a short request means.
    let front = tokio::task::spawn_blocking(ax::front_page).await.ok().flatten();
    let page = front.as_ref().map(|(_, _, url)| url.as_str()).filter(|u| !u.is_empty());
    if let Some(action) = quick::parse_in(task, page) {
        if std::env::var("NANODIVE_TRACE").is_ok() {
            eprintln!("TRACE instant: {} (page in front: {:?})", action.label(), page);
        }
        emit(app, json!({"kind": "step", "n": 1, "label": action.label(), "thought": "", "instant": true}));
        if cfg.dry_run {
            return Ok(format!("Dry run: would {}.", action.label().to_lowercase()));
        }
        match execute(app, &action, None, None).await {
            Ok(()) => return Ok("Done.".into()),
            // "open register" is not an app: let the model find it on screen instead.
            Err(_) if action.action == "open" => {}
            Err(e) => return Err(e),
        }
    }

    // The same request in the same place as one that worked before is done
    // again from its recipe, with no model call.
    let recipe_place = front.as_ref().map(|(app, _, url)| replay::place(app, url)).unwrap_or_default();
    let recipes = replay::file(&state.cfg_path);
    let mut replayed = String::new();
    if cfg.replay && cfg.background && !cfg.dry_run && !recipe_place.is_empty() {
        if let Some(recipe) = replay::find(&recipes, task, &recipe_place) {
            emit(app, json!({"kind": "note", "message": "Doing it the way that worked last time.", "tone": "info"}));
            match replay_recipe(app, &cfg, &recipe).await {
                Ok(()) => {
                    replay::used(&recipes, task, &recipe_place);
                    return Ok("Done, the same way as last time.".into());
                }
                Err((done, why)) => {
                    if stopped() {
                        return Ok("Stopped.".into());
                    }
                    // The screen is not what the recipe expects any more.
                    replay::forget(&recipes, task, &recipe_place);
                    replayed = format!("(the first {done} steps were already done from a saved recipe; then {why}. Look at the screen and finish the task)");
                }
            }
        }
    }
    // The steps of this request, kept if it works and none of them depended on
    // where something was drawn.
    let mut recipe: Option<Vec<replay::Step>> = (cfg.replay && cfg.background && !cfg.dry_run && !recipe_place.is_empty() && replayed.is_empty()).then(Vec::new);

    let provider = providers::resolve(&cfg, &cfg.provider)?;
    // People talk in follow-ups ("now click the third one"). What they asked
    // in the last few minutes tells the model what "the third one" is about.
    let earlier = {
        let recent = state.recent.lock().unwrap();
        let lines: Vec<String> = recent.iter().filter(|(at, _, _)| at.elapsed() < Duration::from_secs(900)).map(|(_, asked, ended)| format!("- \"{asked}\" -> {ended}")).collect();
        let dir = memory::folder(&state.cfg_path);
        let notes = if cfg.memory { memory::for_prompt(&dir) } else { String::new() };
        let earlier = if !lines.is_empty() {
            format!("Earlier requests in this conversation, already handled (when the task asks for one of them again, do it again from the start; never answer that it was done before):\n{}\n\n", lines.join("\n"))
        } else if cfg.memory {
            // A fresh start: the last things asked before, from the history note.
            let past = memory::recent_history(&dir, 4);
            if past.is_empty() { String::new() } else { format!("The last requests before this session:\n{}\n\n", past.join("\n")) }
        } else {
            String::new()
        };
        format!("{notes}{earlier}")
    };
    let grid = uses_grid(&provider);
    let mut history: Vec<String> = Vec::new();
    if !replayed.is_empty() {
        history.push(replayed);
    }
    // What the screen looked like before the last action, and how often the
    // same action has now failed to change it.
    let mut before: Option<(Vec<u8>, String)> = None;
    let mut stuck = 0;
    let mut circles = Circles::default();
    let mut n = 0;
    let capture = || async { tokio::task::spawn_blocking(|| screen::capture(1280, 60)).await.map_err(|e| e.to_string())? };

    'turn: for _turn in 1..=cfg.max_steps {
        if stopped() {
            return Ok("Stopped.".into());
        }
        emit(app, json!({"kind": "status", "state": "looking"}));
        let look = std::time::Instant::now();
        // The controls of the front app are read while the screenshot is taken.
        let controls = cfg.background.then(|| tokio::task::spawn_blocking(ax::snapshot));
        let mut shot = capture().await?;
        if let Some((sig, _)) = &before {
            // Nothing moved yet? Slow apps need a moment: look once more before judging.
            if !screen::changed(sig, &shot.sig) {
                tokio::time::sleep(Duration::from_millis(350)).await;
                shot = capture().await?;
            }
        }
        let tree = match controls {
            Some(task) => task.await.ok().flatten(),
            None => None,
        };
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
        if circles.look(&shot.sig) {
            if circles.repeats >= MAX_REPEATS {
                return Err("Stopped: the same thing was tried again and again with no result on screen. Try saying it differently, or pick a stronger model in Settings.".into());
            }
            history.push("(STOP repeating this. The last rounds did the same kind of thing and the screen is still almost the same as before them, so they had no visible result, whatever changed in a detail. The approach itself is wrong: perhaps a tool option, a colour that cannot be seen on this background, or the wrong tool. Look closely at what is selected, undo or reset it, and use a clearly different way)".into());
        }
        let look_ms = look.elapsed().as_millis() as u64;
        let b64 = base64::engine::general_purpose::STANDARD.encode(&shot.jpeg);
        let past = if history.is_empty() { "none yet".to_string() } else { history.join("\n") };
        // A window that describes only a button or two (many browsers) is not worth listing.
        let listed = match tree.as_ref().filter(|t| !t.items.is_empty() && (t.web || t.items.len() >= 3)) {
            Some(t) => format!("\n\nControls of {} you can use by number with \"press\" and \"set\":\n{}", t.app, t.describe()),
            None => String::new(),
        };
        // What is in front right now: the app, its window, and the page if it is a browser.
        let in_front = match &tree {
            Some(t) if !t.url.is_empty() => format!("In front now: {}, page \"{}\" at {}\n\n", t.app, t.title, t.url.chars().take(160).collect::<String>()),
            Some(t) => format!("In front now: {}, window \"{}\"\n\n", t.app, t.title),
            None => String::new(),
        };
        let user = format!("{earlier}{in_front}Task: {task}\n\nActions so far:\n{past}{listed}\n\nWhat is next?");

        emit(app, json!({"kind": "status", "state": "thinking"}));
        let think = std::time::Instant::now();
        let system = system_prompt(shot.w, shot.h, grid, source == "ambient", cfg.memory && cfg.memory_learn, !cfg.exa_key.trim().is_empty());
        // Turn grid answers into the same units as pixel answers.
        let map = if grid { screen::Map { sx: shot.map.sx * shot.w as f64 / 1000.0, sy: shot.map.sy * shot.h as f64 / 1000.0, ..shot.map } } else { shot.map };

        // The reply is read while it is written: each finished action in a
        // list arrives here and runs while the model writes the next one.
        let (found_tx, mut found) = tokio::sync::mpsc::unbounded_channel::<Action>();
        let mut writer = {
            let (http, provider, user, b64) = (state.http.clone(), provider.clone(), user.clone(), b64.clone());
            tokio::spawn(async move {
                let mut unfolding = Unfolding::default();
                let mut reply = Err(String::new());
                // Now and then a provider answers with nothing at all: ask once more.
                for _ in 0..2 {
                    reply = providers::chat_stream(&http, &provider, &system, &user, Some(&b64), |so_far| {
                        for a in unfolding.feed(so_far) {
                            let _ = found_tx.send(a);
                        }
                    })
                    .await;
                    if !matches!(&reply, Err(e) if e.contains("returned an empty reply")) {
                        break;
                    }
                }
                reply.map(|text| (text, unfolding.started()))
            })
        };
        // However this turn ends, a reply still being written is dropped.
        struct Abandon(tokio::task::AbortHandle);
        impl Drop for Abandon {
            fn drop(&mut self) {
                self.0.abort();
            }
        }
        let _abandon = Abandon(writer.abort_handle());
        let mut writing = true;
        let mut queue: std::collections::VecDeque<Action> = Default::default();
        // Actions taken from the reply before it was finished.
        let mut streamed = false;
        let mut think_ms = 0u64;
        let mut batch = 0usize;
        let mut i = 0usize;
        let mut last_label = String::new();
        // This reply opened an app or address, or switched windows with the keyboard.
        let mut opened = false;
        let mut did = String::new();
        // A look-up in this reply: its results must be read before anything is answered.
        let mut looked = false;
        loop {
            let mut action = if let Some(a) = queue.pop_front() {
                a
            } else if writing {
                tokio::select! {
                    biased;
                    Some(a) = found.recv() => {
                        streamed = true;
                        a
                    }
                    finished = &mut writer => {
                        writing = false;
                        let (reply, started) = finished.map_err(|e| e.to_string())??;
                        // For development: NANODIVE_TRACE=<folder> keeps what the model saw and said.
                        if let Ok(dir) = std::env::var("NANODIVE_TRACE") {
                            let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
                            let _ = std::fs::write(format!("{dir}/{stamp}.jpg"), &shot.jpeg);
                            let _ = std::fs::write(format!("{dir}/{stamp}.txt"), format!("{} ms\n--- asked ---\n{user}\n--- answered ---\n{reply}\n", think.elapsed().as_millis()));
                        }
                        while let Ok(a) = found.try_recv() {
                            queue.push_back(a);
                        }
                        if !started {
                            match parse_actions(&reply) {
                                Ok(list) => {
                                    batch = list.len();
                                    queue.extend(list);
                                }
                                Err(e) => {
                                    history.push(format!("(your reply was not valid: {e}. Reply with one JSON object.)"));
                                    continue 'turn;
                                }
                            }
                        }
                        continue;
                    }
                    _ = state.stop_signal.notified() => return Ok("Stopped.".into()),
                }
            } else {
                break;
            };
            if think_ms == 0 {
                think_ms = think.elapsed().as_millis() as u64;
            }
            if stopped() {
                return Ok("Stopped.".into());
            }
            if let Some(element) = action.id.and_then(|id| tree.as_ref()?.get(id)) {
                action.target = element.label.clone();
                action.target_kind = element.kind.to_string();
            }
            let action = &action;
            if action.action == "ignore" {
                return Ok(IGNORED.into());
            }
            if action.action == "lookup" {
                // Not on screen: the result goes to the model, which reads it next round.
                n += 1;
                emit(app, json!({"kind": "step", "n": n, "label": action.label(), "thought": action.thought}));
                let found = tokio::select! {
                    r = crate::exa::look_up(&state.http, &cfg.exa_key, &action.text) => r,
                    _ = state.stop_signal.notified() => return Ok("Stopped.".into()),
                };
                match found {
                    Ok(text) => history.push(format!("{n}. {} -> found:\n{text}", action.label())),
                    Err(e) => {
                        emit(app, json!({"kind": "note", "message": e}));
                        history.push(format!("{n}. {} -> failed: {e}", action.label()));
                    }
                }
                // Not kept for repeating: the answer may be different next time.
                recipe = None;
                did.push_str("lookup|");
                looked = true;
                continue;
            }
            if action.action == "remember" {
                if cfg.memory && cfg.memory_learn {
                    let _ = memory::remember(&memory::folder(&state.cfg_path), &action.text);
                    emit(app, json!({"kind": "note", "message": format!("Remembered: {}", action.text.chars().take(120).collect::<String>()), "tone": "info"}));
                }
                continue;
            }
            if looked && matches!(action.action.as_str(), "done" | "ask") {
                // Written before the results came back: read them first.
                break;
            }
            if matches!(action.action.as_str(), "done" | "ask") {
                // "Done" in the same reply as the action was a guess made before
                // seeing the result. If nothing on screen moved, the action missed.
                if i > 0 && action.action == "done" && !last_label.is_empty() {
                    tokio::time::sleep(Duration::from_millis(450)).await;
                    let after = capture().await?;
                    if !screen::changed(&shot.sig, &after.sig) {
                        history.push("(you said done, but the screen did NOT change after that action, so it missed; look again and try another way)".into());
                        break;
                    }
                    // A window nobody asked for (a colour picker, a save question, an
                    // alert) may now cover the work: look again before believing "done".
                    let now = tokio::task::spawn_blocking(ax::front_page).await.ok().flatten();
                    if let (Some(t), Some((app_now, title, url))) = (&tree, &now) {
                        if covered(&t.app, &t.url, app_now, url, opened) {
                            history.push(format!("(you said done, but a window \"{title}\" of {app_now} is now in front that was not there before; look at it, deal with it if it was not wanted, and only then say done)"));
                            break;
                        }
                    }
                }
                if action.action == "done" {
                    if let Some(steps) = recipe.take().filter(|r| !r.is_empty()) {
                        replay::record(&recipes, task, &recipe_place, steps);
                    }
                }
                let say = if action.say.is_empty() { action.thought.clone() } else { action.say.clone() };
                return Ok(if say.is_empty() { "Done.".into() } else { say });
            }
            if i > 0 {
                tokio::time::sleep(Duration::from_millis(120)).await;
            }
            n += 1;
            // The time spent looking and thinking belongs to the first action of the reply.
            let timing = if i == 0 { json!({"look": look_ms, "think": think_ms, "batch": batch, "streamed": streamed}) } else { Value::Null };
            i += 1;
            emit(app, json!({"kind": "step", "n": n, "label": action.label(), "thought": action.thought, "ms": timing}));
            if cfg.dry_run {
                return Ok(format!("Dry run: would {}.", action.label().to_lowercase()));
            }
            if stopped() {
                return Ok("Stopped.".into());
            }
            // The user has taken the mouse: hold everything until they say go.
            if cfg.pause_on_input && user_is_moving(app).await {
                emit(app, json!({"kind": "paused"}));
                if decision(&state, None).await != Some(true) {
                    return Ok("Stopped.".into());
                }
                recipe = None;
                // The screen may be different now, so look again instead of acting on an old picture.
                history.push(format!("{n}. (the user paused before \"{}\" and has now continued; look at the screen again)", action.label()));
                break;
            }
            // A few seconds to cancel anything that cannot be taken back. In a
            // list, the thought covers all of the actions, so it is not held against one.
            if cfg.confirm_risky {
                if let Some(risk) = risk_in(action, !streamed && batch == 1) {
                    // Nothing that sends, deletes, pays or types a secret is done again without the model.
                    recipe = None;
                    emit(app, json!({"kind": "confirm", "risk": risk, "label": action.label(), "thought": action.thought, "seconds": CONFIRM_SECONDS}));
                    if decision(&state, Some(Duration::from_secs(CONFIRM_SECONDS))).await == Some(false) {
                        return Ok(format!("Cancelled before \"{}\". Nothing was done for that step.", action.label()));
                    }
                }
            }
            let failed = match execute(app, action, Some(map), tree.as_ref()).await {
                Ok(()) => {
                    history.push(format!("{n}. {} -> ok", action.label()));
                    recipe = recipe.take().and_then(|mut steps| {
                        steps.push(to_step(action)?);
                        Some(steps)
                    });
                    false
                }
                Err(e) => {
                    // Shown to the user, and told to the model so it can try something else.
                    emit(app, json!({"kind": "note", "message": e}));
                    history.push(format!("{n}. {} -> failed: {e}", action.label()));
                    true
                }
            };
            // Three clicks or four, it is the same kind of thing.
            let kind = format!("{} {}{}{}|", action.action, action.text, action.keys, action.target);
            if !did.ends_with(&kind) {
                did.push_str(&kind);
            }
            opened |= matches!(action.action.as_str(), "open" | "key");
            if action.action != "wait" {
                last_label = action.label();
            }
            // The rest of the list assumed this one worked.
            if failed {
                recipe = None;
                break;
            }
        }
        if !did.is_empty() {
            circles.acted(shot.sig.clone(), did);
        }
        if !last_label.is_empty() {
            before = Some((shot.sig, last_label));
        }
        tokio::time::sleep(Duration::from_millis(180)).await;
    }
    Ok(format!("Stopped after {} rounds without finishing. Raise the limit in Settings or give a smaller task.", cfg.max_steps))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Sends one real request to the model in the user's settings and
    /// reports when the first action could start, against the whole reply.
    /// NANODIVE_SHOT=screen.jpg NANODIVE_TASK="..." cargo test --release streamed_reply -- --ignored --nocapture
    #[test]
    #[ignore]
    fn streamed_reply() {
        let home = std::env::var("HOME").unwrap();
        let cfg: crate::config::Config = serde_json::from_str(&std::fs::read_to_string(format!("{home}/Library/Application Support/app.nanodive.desktop/config.json")).unwrap()).unwrap();
        let provider = providers::resolve(&cfg, &cfg.provider).unwrap();
        let jpeg = std::fs::read(std::env::var("NANODIVE_SHOT").unwrap()).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&jpeg);
        let task = std::env::var("NANODIVE_TASK").unwrap();
        let system = system_prompt(1280, 800, uses_grid(&provider), false, false, false);
        let user = format!("Task: {task}\n\nActions so far:\nnone yet\n\nWhat is next?");
        let http = reqwest::Client::new();
        let rt = tokio::runtime::Runtime::new().unwrap();
        for round in 1..=3 {
            let start = std::time::Instant::now();
            let mut u = Unfolding::default();
            let mut firsts: Vec<(u128, String)> = Vec::new();
            let reply = rt.block_on(providers::chat_stream(&http, &provider, &system, &user, Some(&b64), |so_far| {
                for a in u.feed(so_far) {
                    firsts.push((start.elapsed().as_millis(), a.label()));
                }
            }));
            let total = start.elapsed().as_millis();
            let reply = reply.unwrap();
            println!("round {round} ({}): whole reply at {total} ms, {} chars", provider.model, reply.len());
            for (ms, label) in &firsts {
                println!("   ready at {ms} ms: {label}");
            }
            if firsts.is_empty() {
                println!("   one action, read at the end: {}", reply.chars().take(160).collect::<String>());
            }
        }
    }

    #[test]
    fn a_window_that_covers_the_work_is_noticed() {
        // The Mac's colour picker over a drawing page.
        assert!(covered("Firefox", "https://paint.js.org/", "Firefox", "", false));
        // Another app came forward.
        assert!(covered("Finder", "", "Installer", "", false));
        // Following a link, and opening an app on purpose.
        assert!(!covered("Firefox", "https://a.com/", "Firefox", "https://b.com/", false));
        assert!(!covered("Finder", "", "Notes", "", true));
        assert!(!covered("Notes", "", "Notes", "", false));
    }

    #[test]
    fn going_in_circles_is_noticed() {
        let blank = vec![255u8; 10_000];
        // Only a detail differs from round to round: another colour selected.
        let detail = |n: usize| {
            let mut s = blank.clone();
            s[n * 10..n * 10 + 9].fill(0);
            s
        };
        let mut c = Circles::default();
        let mut noticed = Vec::new();
        for n in 0..5 {
            noticed.push(c.look(&detail(n)));
            c.acted(detail(n), "click |drag |".into());
        }
        assert_eq!(noticed, [false, false, true, true, true]);

        // A form being filled in: the same little changes, but new text each time.
        let mut c = Circles::default();
        for n in 0..6 {
            assert!(!c.look(&detail(n)));
            c.acted(detail(n), format!("click |type answer {n}|"));
        }

        // The same steps that do draw something each time.
        let mut c = Circles::default();
        for n in 0..6 {
            let mut s = blank.clone();
            s[..n * 900].fill(0);
            assert!(!c.look(&s));
            c.acted(s, "click |drag |".into());
        }
    }

    #[test]
    fn actions_come_out_as_they_are_finished() {
        let reply = r#"{"thought":"Fill in the \"name\" {field}.","actions":[{"action":"click","x":10,"y":20},{"action":"type","text":"a } b"},{"action":"done","say":"ok"}]}"#;
        let mut u = Unfolding::default();
        let mut seen = Vec::new();
        // The reply arrives a few characters at a time.
        for end in (1..=reply.len()).filter(|e| reply.is_char_boundary(*e)) {
            for a in u.feed(&reply[..end]) {
                seen.push((end, a));
            }
        }
        assert_eq!(seen.len(), 3);
        assert_eq!(seen[0].1.action, "click");
        assert_eq!(seen[0].1.thought, "Fill in the \"name\" {field}.");
        // The first action was ready long before the reply ended.
        assert!(seen[0].0 < reply.len() / 2 + 20, "first action at {}", seen[0].0);
        assert_eq!(seen[1].1.text, "a } b");
        assert_eq!(seen[2].1.action, "done");
    }

    #[test]
    fn a_single_action_waits_for_the_whole_reply() {
        let mut u = Unfolding::default();
        assert!(u.feed(r#"{"thought":"x","action":"click","x":1,"y":2}"#).is_empty());
        assert!(!u.started());
    }

    #[test]
    fn no_more_than_the_batch_limit() {
        let one = r#"{"action":"wait"},"#;
        let reply = format!("{{\"actions\":[{}{{\"action\":\"done\"}}]}}", one.repeat(9));
        assert_eq!(Unfolding::default().feed(&reply).len(), MAX_BATCH);
    }

    #[test]
    fn parses_plain_and_fenced_json() {
        let a = parse_action(r#"{"thought":"t","action":"click","x":10,"y":20.5}"#).unwrap();
        assert_eq!((a.action.as_str(), a.x, a.y), ("click", Some(10.0), Some(20.5)));
        let b = parse_action("Sure!\n```json\n{\"action\":\"key\",\"keys\":\"cmd+t\"}\n```").unwrap();
        assert_eq!(b.keys, "cmd+t");
    }

    #[test]
    fn a_reply_may_hold_several_actions() {
        let list = parse_actions(r#"{"thought":"Enter the sum.","actions":[{"action":"press","id":3},{"action":"key","keys":"enter"}]}"#).unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!((list[0].action.as_str(), list[0].id, list[0].thought.as_str()), ("press", Some(3), "Enter the sum."));
        assert_eq!(list[1].keys, "enter");
        let many = format!(r#"{{"actions":[{}]}}"#, vec![r#"{"action":"wait"}"#; 20].join(","));
        assert_eq!(parse_actions(&many).unwrap().len(), MAX_BATCH);
        assert!(parse_actions(r#"{"actions":[]}"#).is_err());
        assert!(parse_actions(r#"{"actions":[{"thought":"x"}]}"#).is_err());
        let named = Action { action: "press".into(), target: "Send".into(), ..Default::default() };
        assert_eq!(named.label(), "Press \"Send\"");
        assert_eq!(risk_of(&named), Some("send"), "the control's own name counts");
    }

    #[test]
    fn risky_actions_are_recognised() {
        let act = |action: &str, thought: &str, keys: &str, risk: &str| Action { action: action.into(), thought: thought.into(), keys: keys.into(), risk: risk.into(), ..Default::default() };
        assert_eq!(risk_of(&act("click", "Click the Send button.", "", "")), Some("send"));
        assert_eq!(risk_of(&act("click", "Open the menu.", "", "delete")), Some("delete"));
        assert_eq!(risk_of(&act("key", "", "cmd+enter", "")), Some("send"));
        assert_eq!(risk_of(&act("key", "", "cmd+backspace", "")), Some("delete"));
        assert_eq!(risk_of(&act("click", "Place the order now.", "", "")), Some("pay"));
        assert_eq!(risk_of(&act("type", "Type the password.", "", "")), Some("password"));
        assert_eq!(risk_of(&act("click", "Open the search field.", "", "")), None);
        assert_eq!(risk_of(&act("key", "", "enter", "")), None);
        assert_eq!(risk_of(&act("scroll", "Scroll to the Send button.", "", "")), None);
        assert_eq!(risk_of(&act("click", "The sender column is here.", "", "")), None, "whole words only");
        // What is being typed is content, not intent.
        let typing = Action { action: "type".into(), text: "please delete this".into(), thought: "Fill in the note.".into(), ..Default::default() };
        assert_eq!(risk_of(&typing), None);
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
