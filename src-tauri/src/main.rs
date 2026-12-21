// Nanodive: a tiny voice and screen agent. See README.md.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod agent;
mod audio;
mod ax;
mod cli;
mod config;
mod input;
mod memory;
mod models;
mod providers;
mod quick;
mod remote;
mod replay;
mod screen;
mod stt;
mod vad;
mod voice;

use config::{Config, ProviderCfg};
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;
use tauri::menu::{Menu, MenuItem};
use tauri::tray::TrayIconBuilder;
use tauri::{AppHandle, Emitter, LogicalPosition, LogicalSize, Manager, State, WindowEvent};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

/// Side of the window when the bar is collapsed to its round button.
/// Stops the system voice if it is reading an answer.
/// Counts answers to be spoken, so one still being prepared is not played
/// after it was stopped or replaced.
static SPEECH_TURN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

pub fn hush(state: &AppState) {
    SPEECH_TURN.fetch_add(1, Ordering::SeqCst);
    if let Some(mut child) = state.speech.lock().unwrap().take() {
        let _ = child.kill();
        let _ = child.wait();
    }
}

/// Reads text aloud with the operating system's own voice: no key, no network.
/// The text goes in on standard input, so nothing in it can act as a command.
pub fn speak(app: &AppHandle, text: &str) {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let state = app.state::<AppState>();
    let state = state.inner();
    hush(state);
    // The natural voice, for answers in English, when it is chosen and on this computer.
    let natural = state.cfg.lock().unwrap().ui.voice == "kokoro" && models::installed(&state.models_dir, models::KOKORO.id) && voice::is_english(text);
    if natural {
        let turn = SPEECH_TURN.load(Ordering::SeqCst);
        let (app, folder) = (app.clone(), models::pack_dir(&state.models_dir, models::KOKORO.id));
        let text: String = text.chars().take(600).collect();
        std::thread::spawn(move || {
            let state = app.state::<AppState>();
            match voice::render(&folder, &text) {
                // Not if it was stopped, or another answer came, while this one was prepared.
                Ok(file) if SPEECH_TURN.load(Ordering::SeqCst) == turn => {
                    if let Ok(child) = voice::player(&file).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                        *state.speech.lock().unwrap() = Some(child);
                    }
                }
                Ok(_) => {}
                Err(e) => eprintln!("natural voice: {e}"),
            }
        });
        return;
    }
    let mut command = if cfg!(target_os = "macos") {
        let mut c = Command::new("say");
        c.args(["-f", "-"]);
        c
    } else if cfg!(target_os = "windows") {
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", "Add-Type -AssemblyName System.Speech; (New-Object System.Speech.Synthesis.SpeechSynthesizer).Speak([Console]::In.ReadToEnd())"]);
        c
    } else {
        let mut c = Command::new("spd-say");
        c.args(["-e", "-w"]);
        c
    };
    let Ok(mut child) = command.stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() else { return };
    if let Some(mut stdin) = child.stdin.take() {
        let short: String = text.chars().take(600).collect();
        let _ = stdin.write_all(short.as_bytes());
    }
    *state.speech.lock().unwrap() = Some(child);
}

fn mini_side(cfg: &Config) -> f64 {
    cfg.ui.orb_size + 22.0
}

pub struct AppState {
    pub cfg: Mutex<Config>,
    pub cfg_path: PathBuf,
    pub models_dir: PathBuf,
    pub http: reqwest::Client,
    pub running: AtomicBool,
    pub stop: AtomicBool,
    pub stop_signal: tokio::sync::Notify,
    /// Agent events as JSON, for the remote link.
    pub events: tokio::sync::broadcast::Sender<String>,
    pub recorder: audio::Recorder,
    pub remote_task: Mutex<Option<tauri::async_runtime::JoinHandle<()>>>,
    pub remote_status: Mutex<Value>,
    /// Registered global shortcuts and what each one does.
    pub hotkeys: Mutex<Vec<(Shortcut, &'static str)>>,
    /// The last few requests and how they ended, so a follow-up such as
    /// "now click the third one" is understood in context.
    pub recent: Mutex<Vec<(std::time::Instant, String, String)>>,
    /// A newer version found on GitHub, waiting to be installed.
    pub update: Mutex<Option<String>>,
    /// Counts microphone sessions, so the level meter of an earlier one stops.
    pub mic_session: std::sync::atomic::AtomicU64,
    /// Counts connection attempts, so an older one stops waiting when a newer one starts.
    pub pairing: std::sync::atomic::AtomicU64,
    /// A question the bar is showing (go ahead or not), waiting for its answer.
    pub decision: Mutex<Option<tokio::sync::oneshot::Sender<bool>>>,
    /// The system voice reading an answer aloud, if one is speaking.
    pub speech: Mutex<Option<std::process::Child>>,
    /// Speech read while it is being spoken.
    pub live: Mutex<Live>,
}

/// Speech is read while the person talks, so the words show up as they speak
/// and, most of the time, the text is ready the moment they stop.
#[derive(Default)]
pub struct Live {
    /// The microphone session `last_voice` belongs to.
    session: u64,
    /// When a voice was last heard in that session.
    last_voice: Option<std::time::Instant>,
    /// Readings under way: session and when the sound was taken.
    running: Vec<(u64, std::time::Instant)>,
    /// The last few finished readings: session, when the sound was taken, and the text.
    done: Vec<(u64, std::time::Instant, Result<String, String>)>,
}

/// A reading that started this long after the last word holds the whole request.
const AFTER_LAST_WORD: std::time::Duration = std::time::Duration::from_millis(150);
/// While someone talks, the words on screen are brought up to date this often.
const DRAFT_EVERY: std::time::Duration = std::time::Duration::from_millis(700);
/// Quiet this long after speech is taken as the likely end, and read at once.
const LIKELY_END_MS: u32 = 250;

/// For development: with NANODIVE_TRACE set, prints what the voice pipeline does and when.
pub fn trace(what: impl std::fmt::Display) {
    use std::sync::OnceLock;
    static START: OnceLock<std::time::Instant> = OnceLock::new();
    static ON: OnceLock<bool> = OnceLock::new();
    if *ON.get_or_init(|| std::env::var("NANODIVE_TRACE").is_ok()) {
        let t = START.get_or_init(std::time::Instant::now).elapsed().as_secs_f64();
        eprintln!("TRACE {t:8.2}s {what}");
    }
}

/// Reads what has been recorded so far, without stopping the microphone.
fn read_draft(app: &AppHandle, session: u64) {
    let state = app.state::<AppState>();
    let samples = state.recorder.snapshot();
    if samples.is_empty() {
        return;
    }
    let taken = std::time::Instant::now();
    state.live.lock().unwrap().running.push((session, taken));
    let app = app.clone();
    trace(format_args!("draft start, session {session}, {:.1}s of sound", samples.len() as f64 / audio::RATE as f64));
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        let heard = stt::transcribe_with(&app, samples, Some(session)).await;
        trace(format_args!("draft done in {:.2}s: {heard:?}", taken.elapsed().as_secs_f64()));
        if let Ok(text) = &heard {
            if state.mic_session.load(Ordering::SeqCst) == session {
                let _ = app.emit("hearing", text);
            }
        }
        let mut live = state.live.lock().unwrap();
        live.running.retain(|r| *r != (session, taken));
        // A reading stopped for a newer one says nothing about what was said.
        if heard.as_ref().err().map(String::as_str) == Some(stt::STOPPED) {
            return;
        }
        live.done.push((session, taken, heard));
        if live.done.len() > 4 {
            let _ = live.done.remove(0);
        }
    });
}

/// The text of a reading taken after the last word of `session`, waiting
/// for one that is under way. None when there is none to use.
async fn finished_draft(state: &AppState, session: u64, last_voice: Option<std::time::Instant>) -> Option<Result<String, String>> {
    let last_voice = last_voice?;
    let covers = |t: std::time::Instant| t >= last_voice + AFTER_LAST_WORD;
    let give_up = std::time::Instant::now() + std::time::Duration::from_secs(5);
    loop {
        {
            let live = state.live.lock().unwrap();
            if let Some((_, _, heard)) = live.done.iter().rev().find(|(s, t, _)| *s == session && covers(*t)) {
                return Some(heard.clone());
            }
            let under_way = live.running.iter().any(|(s, t)| *s == session && covers(*t));
            if !under_way || std::time::Instant::now() > give_up {
                return None;
            }
        }
        tokio::time::sleep(std::time::Duration::from_millis(15)).await;
    }
}

// ---- macOS specifics -------------------------------------------------------

#[cfg(target_os = "macos")]
mod mac {
    #[link(name = "ApplicationServices", kind = "framework")]
    extern "C" {
        pub fn AXIsProcessTrusted() -> bool;
    }
    #[link(name = "CoreGraphics", kind = "framework")]
    extern "C" {
        pub fn CGPreflightScreenCaptureAccess() -> bool;
        pub fn CGRequestScreenCaptureAccess() -> bool;
    }

    /// Hides the app, which gives keyboard focus back to the app behind it.
    pub fn hide() {
        use objc2::{class, msg_send, runtime::AnyObject};
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let nil: *mut AnyObject = std::ptr::null_mut();
            let _: () = msg_send![app, hide: nil];
        }
    }

    /// Brings the windows back without taking focus again.
    pub fn unhide_without_focus() {
        use objc2::{class, msg_send, runtime::AnyObject};
        unsafe {
            let app: *mut AnyObject = msg_send![class!(NSApplication), sharedApplication];
            let _: () = msg_send![app, unhideWithoutActivation];
        }
    }
}

/// If the bubble has keyboard focus, hands it back to the app underneath so
/// typed text and shortcuts go there. Only macOS needs (and gets) this today.
pub async fn yield_focus(app: &AppHandle) {
    #[cfg(target_os = "macos")]
    {
        let focused = app.get_webview_window("bubble").and_then(|w| w.is_focused().ok()).unwrap_or(false);
        if !focused {
            return;
        }
        let _ = agent::on_main(app, mac::hide).await;
        tokio::time::sleep(std::time::Duration::from_millis(140)).await;
        let _ = agent::on_main(app, mac::unhide_without_focus).await;
        tokio::time::sleep(std::time::Duration::from_millis(160)).await;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

// ---- commands --------------------------------------------------------------

#[tauri::command]
fn get_state(state: State<AppState>) -> Value {
    json!({
        "config": *state.cfg.lock().unwrap(),
        "providers": providers::SPECS,
        "os": std::env::consts::OS,
        "version": env!("CARGO_PKG_VERSION"),
        "local_stt": cfg!(feature = "local-stt"),
        "running": state.running.load(Ordering::SeqCst),
        // `nanodive --settings=voice` opens Settings on that tab.
        "start_tab": std::env::args().find_map(|a| a.strip_prefix("--settings=").map(str::to_string)),
    })
}

#[tauri::command]
fn save_config(app: AppHandle, state: State<AppState>, mut config: Config) -> Result<Vec<String>, String> {
    let (remote_changed, hotkeys_changed) = {
        let mut current = state.cfg.lock().unwrap();
        // The device identity only changes through remote_new_link, and the
        // bar's place on screen only through the bar itself.
        config.remote.device_id = current.remote.device_id.clone();
        config.remote.token = current.remote.token.clone();
        // Signing in and out go through their own commands.
        config.remote.account_token = current.remote.account_token.clone();
        config.remote.email = current.remote.email.clone();
        config.remote.plan = current.remote.plan.clone();
        config.bubble = current.bubble.clone();
        config.normalize();
        let remote_changed = current.remote.enabled != config.remote.enabled
            || current.remote.server != config.remote.server;
        if current.ui.hide_bubble != config.ui.hide_bubble {
            if let Some(w) = app.get_webview_window("bubble") {
                let _ = if config.ui.hide_bubble { w.hide() } else { w.show() };
            }
        }
        let hotkeys_changed = current.hotkeys != config.hotkeys;
        config.save(&state.cfg_path)?;
        *current = config;
        (remote_changed, hotkeys_changed)
    };
    if remote_changed {
        remote::restart(&app);
    }
    let warnings = if hotkeys_changed { register_hotkeys(&app) } else { Vec::new() };
    apply_capture_setting(&app);
    let _ = app.emit("config", ());
    Ok(warnings)
}

/// Turns the global shortcuts off while one is being recorded in Settings.
#[tauri::command]
fn hotkeys_pause(app: AppHandle, paused: bool) -> Vec<String> {
    if paused {
        let _ = app.global_shortcut().unregister_all();
        app.state::<AppState>().hotkeys.lock().unwrap().clear();
        Vec::new()
    } else {
        register_hotkeys(&app)
    }
}

#[tauri::command]
async fn list_models(state: State<'_, AppState>, provider: String, settings: ProviderCfg) -> Result<Vec<String>, String> {
    let spec = providers::find(&provider).ok_or("Unknown provider.")?;
    let resolved = providers::resolve_with(spec, &settings)?;
    providers::list_models(&state.http, &resolved).await
}

#[tauri::command]
async fn test_provider(state: State<'_, AppState>, provider: String) -> Result<String, String> {
    let cfg = state.cfg.lock().unwrap().clone();
    let resolved = providers::resolve(&cfg, &provider)?;
    let started = std::time::Instant::now();
    providers::chat(&state.http, &resolved, "This is a connection test.", "Reply with the single word: ok", None).await?;
    Ok(format!("{} answered in {:.1}s", resolved.model, started.elapsed().as_secs_f32()))
}

/// Whether a command-line provider is installed, and which version.
#[tauri::command]
async fn cli_status(state: State<'_, AppState>, provider: String) -> Result<String, String> {
    let custom = state.cfg.lock().unwrap().providers.get(&provider).map(|p| p.base_url.clone()).unwrap_or_default();
    cli::version(&provider, &custom).await
}

#[tauri::command]
fn run_task(app: AppHandle, text: String, ambient: Option<bool>) -> Result<(), String> {
    let text = text.trim().to_string();
    if text.is_empty() {
        return Err("Say or type what you want done.".into());
    }
    trace(format_args!("task: {text:?} ambient {ambient:?}"));
    // "ambient" speech came from an open microphone without being addressed
    // to Nanodive by name: the model decides whether it was an instruction.
    let source = if ambient == Some(true) { "ambient" } else { "local" };
    tauri::async_runtime::spawn(agent::run(app, text, source));
    Ok(())
}

/// The notes Nanodive reads before every request, for the Memory tab.
#[tauri::command]
fn memory_get(state: State<AppState>) -> Value {
    let dir = memory::folder(&state.cfg_path);
    let notes: Vec<Value> = memory::NOTES.iter().map(|(id, title, hint, _)| json!({"id": id, "title": title, "hint": hint, "text": memory::read(&dir, id)})).collect();
    json!({"notes": notes, "folder": dir.to_string_lossy()})
}

#[tauri::command]
fn memory_set(state: State<AppState>, id: String, text: String) -> Result<(), String> {
    memory::write(&memory::folder(&state.cfg_path), &id, &text)
}

/// Opens the memory folder in the file manager.
/// How many requests are kept to be done again without the model.
#[tauri::command]
fn replay_count(state: State<AppState>) -> usize {
    replay::count(&replay::file(&state.cfg_path))
}

#[tauri::command]
fn replay_clear(state: State<AppState>) {
    replay::clear(&replay::file(&state.cfg_path));
}

#[tauri::command]
fn memory_open(state: State<AppState>) -> Result<(), String> {
    let dir = memory::folder(&state.cfg_path);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    for (id, ..) in memory::NOTES {
        // Make sure every note exists as a file, so there is something to open.
        if !dir.join(format!("{id}.md")).exists() {
            let _ = memory::write(&dir, id, &memory::read(&dir, id));
        }
    }
    let program = if cfg!(target_os = "macos") { "open" } else if cfg!(target_os = "windows") { "explorer" } else { "xdg-open" };
    std::process::Command::new(program).arg(&dir).spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// The hint about the phone was shown; it is never shown again.
#[tauri::command]
fn tip_seen(state: State<AppState>) {
    let mut cfg = state.cfg.lock().unwrap();
    cfg.ui.phone_tip_seen = true;
    let _ = cfg.save(&state.cfg_path);
}

/// Answers the countdown before a risky action (go now, or cancel) and the
/// pause after the user touched the mouse (continue, or stop).
#[tauri::command]
fn decide(state: State<AppState>, go: bool) {
    if let Some(answer) = state.decision.lock().unwrap().take() {
        let _ = answer.send(go);
    }
}

#[tauri::command]
fn stop_task(state: State<AppState>) {
    stop_now(&state);
}

/// Stops the running task and any answer being read aloud.
pub fn stop_now(state: &AppState) {
    hush(state);
    state.stop.store(true, Ordering::SeqCst);
    state.stop_signal.notify_waiters();
}

#[tauri::command]
fn list_mics() -> Vec<String> {
    audio::devices()
}

#[tauri::command]
fn start_listening(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    open_mic(&app, &state)
}

fn open_mic(app: &AppHandle, state: &AppState) -> Result<(), String> {
    let app = app.clone();
    let (mic, pause_ms, local) = {
        let cfg = state.cfg.lock().unwrap();
        (cfg.stt.mic.clone(), cfg.stt.pause_ms.clamp(400, 3000), cfg.stt.mode == "local")
    };
    state.recorder.start(&mic)?;
    stt::warm(state);
    let session = state.mic_session.fetch_add(1, Ordering::SeqCst) + 1;
    {
        let mut live = state.live.lock().unwrap();
        live.session = session;
        live.last_voice = None;
    }
    // Feed the waveforms while the microphone is open.
    tauri::async_runtime::spawn(async move {
        let state = app.state::<AppState>();
        // Listen for the end of speech, so nobody has to click to say "done".
        let mut vad = vad::Vad::with_pause(pause_ms);
        let mut last_draft: Option<std::time::Instant> = None;
        while state.recorder.is_active() && state.mic_session.load(Ordering::SeqCst) == session {
            let level = state.recorder.level();
            let _ = app.emit("mic-level", level);
            match vad.feed(level, 50) {
                vad::Heard::Started => { trace("voice started"); let _ = app.emit("voice", "started"); }
                vad::Heard::Ended => { trace("voice ended"); let _ = app.emit("voice", "ended"); }
                vad::Heard::Idle => { trace("idle"); let _ = app.emit("voice", "idle"); }
                vad::Heard::Nothing => {}
            }
            // Speech recognised on this computer is read as it is spoken.
            // (A transcription service would charge for every reading.)
            if local && vad.talking() {
                let now = std::time::Instant::now();
                let (busy, stale, read_since_voice) = {
                    let mut live = state.live.lock().unwrap();
                    if vad.quiet_ms() == 0 {
                        live.last_voice = Some(now);
                    }
                    let voice = live.last_voice.unwrap_or(now);
                    let since = live.done.iter().any(|(s, t, _)| *s == session && *t >= voice + AFTER_LAST_WORD)
                        || live.running.iter().any(|(s, t)| *s == session && *t >= voice + AFTER_LAST_WORD);
                    let stale = live.running.iter().any(|(s, t)| *s == session && *t < voice + AFTER_LAST_WORD);
                    (!live.running.is_empty(), stale, since)
                };
                let quiet = vad.quiet_ms();
                let likely_end = quiet >= LIKELY_END_MS && !read_since_voice;
                // Words on screen while talking, when the model is quick enough for it.
                let update = quiet == 0
                    && vad.speech_ms() >= 400
                    && !stt::too_slow_for_live()
                    && last_draft.map_or(true, |t| now - t >= DRAFT_EVERY);
                // At the likely end an older reading is stopped: this one is the one that counts.
                if likely_end && stale {
                    stt::cancel_draft(session);
                }
                if (likely_end && (!busy || stale)) || (!busy && update) {
                    last_draft = Some(now);
                    read_draft(&app, session);
                }
            }
            tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        }
        // A newer session has its own meter; only the last one reports the microphone closed.
        if state.mic_session.load(Ordering::SeqCst) == session {
            let _ = app.emit("mic-level", -1.0);
        }
    });
    Ok(())
}

/// Drops the silence recorded so far while the microphone stays open.
#[tauri::command]
fn forget_listening(state: State<AppState>) {
    state.recorder.forget();
}

/// Closes the microphone and throws the recording away.
#[tauri::command]
fn cancel_listening(state: State<AppState>) {
    let _ = state.recorder.stop();
}

#[tauri::command]
async fn stop_listening(app: AppHandle, state: State<'_, AppState>, reopen: Option<bool>) -> Result<String, String> {
    let session = state.mic_session.load(Ordering::SeqCst);
    let last_voice = {
        let live = state.live.lock().unwrap();
        if live.session == session { live.last_voice } else { None }
    };
    trace(format_args!("stop_listening, session {session}, reopen {reopen:?}"));
    let samples = state.recorder.stop()?;
    // Hands-free: open the microphone again before the slow part, so words
    // said while this recording is being read are not lost.
    if reopen == Some(true) {
        tokio::time::sleep(std::time::Duration::from_millis(60)).await;
        let _ = open_mic(&app, &state);
    }
    // Usually the text was read during the pause that ended the request.
    let asked = std::time::Instant::now();
    let heard = match finished_draft(&state, session, last_voice).await {
        Some(heard) => {
            trace(format_args!("used the draft after {:.2}s", asked.elapsed().as_secs_f64()));
            heard
        }
        None => {
            trace(format_args!("no draft to use (waited {:.2}s), reading it all", asked.elapsed().as_secs_f64()));
            // A live reading of only part of it would hold this one up.
            stt::cancel_draft(session);
            stt::transcribe(&app, samples).await
        }
    };
    trace(format_args!("heard after {:.2}s: {heard:?}", asked.elapsed().as_secs_f64()));
    if std::env::var("NANODIVE_TRACE").is_ok() {
        eprintln!("TRACE heard: {heard:?}");
    }
    heard
}

#[tauri::command]
fn whisper_models(state: State<AppState>) -> Vec<models::WhisperModel> {
    models::whisper_list(&state.models_dir)
}

#[tauri::command]
async fn download_whisper(app: AppHandle, state: State<'_, AppState>, id: String) -> Result<(), String> {
    models::download_whisper(&app, &state.http, &state.models_dir, &id).await
}

#[tauri::command]
fn delete_whisper(state: State<AppState>, id: String) -> Result<(), String> {
    models::delete_whisper(&state.models_dir, &id)
}

/// Whether this build has the natural voice, and whether it is downloaded.
#[tauri::command]
fn voice_status(state: State<AppState>) -> Value {
    json!({
        "available": cfg!(feature = "fast-voice"),
        "installed": models::installed(&state.models_dir, models::KOKORO.id),
        "size_mb": models::KOKORO.size_mb,
    })
}

#[tauri::command]
async fn download_voice(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    models::download_pack(&app, &state.http, &state.models_dir, &models::KOKORO, "voice").await
}

#[tauri::command]
fn delete_voice(state: State<AppState>) -> Result<(), String> {
    models::delete_pack(&state.models_dir, models::KOKORO.id)
}

/// Says a short sentence in the chosen voice, to hear what it sounds like.
#[tauri::command]
fn try_voice(app: AppHandle) {
    speak(&app, "Hi, I'm Nanodive. I opened the first result for you.");
}

#[tauri::command]
async fn ollama_pull(app: AppHandle, state: State<'_, AppState>, name: String) -> Result<(), String> {
    let cfg = state.cfg.lock().unwrap().clone();
    let base = providers::resolve(&cfg, "ollama")?.base;
    models::ollama_pull(&app, &state.http, &base, &name).await
}

#[tauri::command]
fn permissions() -> Value {
    #[cfg(target_os = "macos")]
    {
        let (screen, accessibility) = unsafe { (mac::CGPreflightScreenCaptureAccess(), mac::AXIsProcessTrusted()) };
        json!({"needed": true, "screen": screen, "accessibility": accessibility})
    }
    #[cfg(not(target_os = "macos"))]
    json!({"needed": false, "screen": true, "accessibility": true})
}

/// Opens the right page of System Settings (macOS).
#[tauri::command]
fn open_permission(kind: String) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let pane = match kind.as_str() {
            "screen" => {
                unsafe { mac::CGRequestScreenCaptureAccess() };
                "Privacy_ScreenCapture"
            }
            "accessibility" => "Privacy_Accessibility",
            "microphone" => "Privacy_Microphone",
            _ => return Err("Unknown permission.".into()),
        };
        std::process::Command::new("open")
            .arg(format!("x-apple.systempreferences:com.apple.preference.security?{pane}"))
            .status()
            .map_err(|e| e.to_string())?;
    }
    #[cfg(not(target_os = "macos"))]
    let _ = kind;
    Ok(())
}

/// Takes one screenshot, which also makes macOS show its permission prompt.
#[tauri::command]
async fn test_capture() -> Result<String, String> {
    let shot = tokio::task::spawn_blocking(|| screen::capture(1280, 60)).await.map_err(|e| e.to_string())??;
    Ok(format!("Captured {}x{} ({} KB)", shot.w, shot.h, shot.jpeg.len() / 1024))
}

#[tauri::command]
fn remote_info(state: State<AppState>) -> Value {
    let cfg = state.cfg.lock().unwrap();
    json!({
        "status": *state.remote_status.lock().unwrap(),
        "signed_in": !cfg.remote.account_token.is_empty(),
        "email": cfg.remote.email,
        "plan": cfg.remote.plan,
        "site": cfg.remote.server().trim_end_matches('/'),
    })
}

fn computer_name() -> String {
    let run = |program: &str, args: &[&str]| {
        std::process::Command::new(program)
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().trim_end_matches(".local").to_string())
            .filter(|n| !n.is_empty())
    };
    // macOS has a friendly name ("Sam's MacBook"); elsewhere the host name will do.
    let friendly = if cfg!(target_os = "macos") { run("scutil", &["--get", "ComputerName"]) } else { None };
    friendly.or_else(|| run("hostname", &[])).unwrap_or_else(|| "My computer".into())
}

/// Signs in to Nanodive Cloud. The password goes to the server once and is not stored.
#[tauri::command]
async fn account_sign_in(app: AppHandle, state: State<'_, AppState>, email: String, password: String) -> Result<(), String> {
    let (server, device_id) = {
        let cfg = state.cfg.lock().unwrap();
        (cfg.remote.server().trim_end_matches('/').to_string(), cfg.remote.device_id.clone())
    };
    let body = json!({
        "email": email.trim(),
        "password": password,
        "client": "desktop",
        "device": {"id": device_id, "name": computer_name(), "platform": std::env::consts::OS, "appVersion": env!("CARGO_PKG_VERSION")},
    });
    let res = state
        .http
        .post(format!("{server}/api/auth/login"))
        .json(&body)
        .send()
        .await
        .map_err(|_| format!("Could not reach {server}. Check your connection and try again."))?;
    let status = res.status();
    let answer: Value = res.json().await.unwrap_or(Value::Null);
    if !status.is_success() {
        let message = answer["error"]["message"].as_str().unwrap_or("Sign-in failed. Check your email and password.");
        return Err(message.to_string());
    }
    let token = answer["token"].as_str().ok_or("The server did not return a session.")?.to_string();
    let user = &answer["user"];
    let plan = user["plan"]["name"].as_str().or(user["plan"].as_str()).or(user["planName"].as_str()).unwrap_or("");
    {
        let mut cfg = state.cfg.lock().unwrap();
        cfg.remote.account_token = token;
        cfg.remote.email = user["email"].as_str().unwrap_or(email.trim()).to_string();
        cfg.remote.plan = plan.to_string();
        cfg.remote.enabled = true;
        cfg.save(&state.cfg_path)?;
    }
    remote::restart(&app);
    Ok(())
}

/// Connects this computer to a Nanodive Cloud account without a password: the
/// server gives a short code, the browser opens for the person to confirm it,
/// and this waits in the background for the answer.
#[tauri::command]
async fn pair_start(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
    let (server, device_id) = {
        let cfg = state.cfg.lock().unwrap();
        (cfg.remote.server().trim_end_matches('/').to_string(), cfg.remote.device_id.clone())
    };
    let body = json!({"id": device_id, "name": computer_name(), "platform": std::env::consts::OS, "appVersion": env!("CARGO_PKG_VERSION")});
    let res = state.http.post(format!("{server}/api/pair/start")).json(&body).send().await.map_err(|_| format!("Could not reach {server}. Check your connection and try again."))?;
    let ok = res.status().is_success();
    let answer: Value = res.json().await.unwrap_or(Value::Null);
    if !ok {
        return Err(answer["error"]["message"].as_str().unwrap_or("The server refused. Try again in a moment.").to_string());
    }
    let code = answer["code"].as_str().ok_or("The server did not return a code.")?.to_string();
    let secret = answer["secret"].as_str().ok_or("The server did not return a code.")?.to_string();
    let path = answer["path"].as_str().filter(|p| p.starts_with("/connect")).ok_or("The server did not return a page to open.")?;
    let url = format!("{server}{path}");
    let opened = url.clone();
    let _ = tokio::task::spawn_blocking(move || input::open(&opened)).await;

    let attempt = state.pairing.fetch_add(1, Ordering::SeqCst) + 1;
    let waiter = app.clone();
    tauri::async_runtime::spawn(async move {
        let state = waiter.state::<AppState>();
        let finish = |payload: Value| {
            let _ = waiter.emit("pair", payload);
        };
        for _ in 0..300 {
            tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            if state.pairing.load(Ordering::SeqCst) != attempt {
                return;
            }
            let Ok(res) = state.http.post(format!("{server}/api/pair/poll")).json(&json!({"secret": secret})).send().await else { continue };
            let status = res.status();
            let answer: Value = res.json().await.unwrap_or(Value::Null);
            if status.is_success() && answer["state"] == "connected" {
                let Some(token) = answer["token"].as_str() else { return finish(json!({"state": "failed", "message": "The server did not return a session."})) };
                let user = &answer["user"];
                {
                    let mut cfg = state.cfg.lock().unwrap();
                    cfg.remote.account_token = token.to_string();
                    cfg.remote.email = user["email"].as_str().unwrap_or("").to_string();
                    cfg.remote.plan = user["plan"]["name"].as_str().unwrap_or("").to_string();
                    cfg.remote.enabled = true;
                    let _ = cfg.save(&state.cfg_path);
                }
                remote::restart(&waiter);
                return finish(json!({"state": "connected"}));
            }
            if status.is_success() {
                continue;
            }
            let message = answer["error"]["message"].as_str().unwrap_or("The code expired. Start again.").to_string();
            return finish(json!({"state": "failed", "message": message}));
        }
        finish(json!({"state": "failed", "message": "The code expired. Start again."}));
    });
    Ok(json!({"code": code, "url": url}))
}

/// Stops waiting for a connection that was started.
#[tauri::command]
fn pair_cancel(state: State<AppState>) {
    state.pairing.fetch_add(1, Ordering::SeqCst);
}

#[tauri::command]
fn account_sign_out(app: AppHandle, state: State<AppState>) -> Result<(), String> {
    {
        let mut cfg = state.cfg.lock().unwrap();
        cfg.remote.account_token.clear();
        cfg.remote.email.clear();
        cfg.remote.plan.clear();
        cfg.remote.enabled = false;
        cfg.save(&state.cfg_path)?;
    }
    remote::restart(&app);
    Ok(())
}

/// Opens a page of the Nanodive site (sign-up, plans) in the browser.
#[tauri::command]
fn open_site(state: State<AppState>, page: String) -> Result<(), String> {
    let allowed = ["signup", "pricing", "app", "forgot"];
    if !allowed.contains(&page.as_str()) {
        return Err("Unknown page.".into());
    }
    let server = state.cfg.lock().unwrap().remote.server().trim_end_matches('/').to_string();
    input::open(&format!("{server}/{page}"))
}

#[tauri::command]
fn open_settings(app: AppHandle) {
    show_settings(&app);
}

/// Sizes the bar window: the round button alone, or the bar at the height its content needs.
#[tauri::command]
fn bubble_layout(app: AppHandle, state: State<AppState>, mini: bool, height: f64) {
    let Some(w) = app.get_webview_window("bubble") else { return };
    let mut cfg = state.cfg.lock().unwrap();
    let mode_changed = cfg.bubble.mini != mini;
    cfg.bubble.mini = mini;
    if mini {
        let _ = w.set_min_size(None::<LogicalSize<f64>>);
        let _ = w.set_resizable(false);
        let side = mini_side(&cfg);
        let _ = w.set_size(LogicalSize::new(side, side));
    } else {
        let _ = w.set_resizable(true);
        let _ = w.set_min_size(Some(LogicalSize::new(340.0, 72.0)));
        let _ = w.set_size(LogicalSize::new(cfg.bubble.width, height.clamp(72.0, 640.0)));
    }
    if mode_changed {
        let _ = cfg.save(&state.cfg_path);
    }
    drop(cfg);
    // Growing may have pushed an edge past the screen: bring it back in view.
    keep_on_screen(&w);
}

/// Remembers where the user put the bar and how wide they made it.
#[tauri::command]
fn bubble_moved(app: AppHandle, state: State<AppState>) {
    let Some(w) = app.get_webview_window("bubble") else { return };
    // Dropped partly off the screen: slide it back so it cannot get lost.
    keep_on_screen(&w);
    let scale = w.scale_factor().unwrap_or(1.0);
    let mut cfg = state.cfg.lock().unwrap();
    if let Ok(pos) = w.outer_position() {
        cfg.bubble.x = Some(pos.x as f64 / scale);
        cfg.bubble.y = Some(pos.y as f64 / scale);
    }
    if !cfg.bubble.mini {
        if let Ok(size) = w.inner_size() {
            cfg.bubble.width = (size.width as f64 / scale).clamp(340.0, 900.0);
        }
    }
    let _ = cfg.save(&state.cfg_path);
}

#[tauri::command]
fn show_bubble(app: AppHandle) {
    if let Some(w) = app.get_webview_window("bubble") {
        let _ = w.show();
    }
}

#[tauri::command]
fn hide_bubble(app: AppHandle) {
    if let Some(w) = app.get_webview_window("bubble") {
        let _ = w.hide();
    }
}

#[tauri::command]
fn open_external(url: String) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Only https links can be opened.".into());
    }
    input::open(&url)
}

// ---- updates ----------------------------------------------------------------

const RELEASES_API: &str = "https://api.github.com/repos/Nanodiveapp/nanodive/releases/latest";
const RELEASES_PAGE: &str = "https://github.com/Nanodiveapp/nanodive/releases/latest";
/// The same installer people run by hand: it fetches the latest release,
/// replaces the app, and with NANODIVE_RELAUNCH=1 opens it again.
const INSTALL_COMMAND: &str = "curl -fsSL https://nanodive.app/install.sh | NANODIVE_RELAUNCH=1 sh";

/// "v0.2.1" -> [0, 2, 1]. Anything that is not a number counts as zero.
fn version_parts(v: &str) -> Vec<u64> {
    v.trim().trim_start_matches('v').split(['.', '-', '+']).take(3).map(|p| p.parse().unwrap_or(0)).collect()
}

fn is_newer(latest: &str, current: &str) -> bool {
    version_parts(latest) > version_parts(current)
}

/// The version number of the latest published release on GitHub.
async fn latest_release(http: &reqwest::Client) -> Result<String, String> {
    let response = http
        .get(RELEASES_API)
        .header("user-agent", "nanodive-updater")
        .header("accept", "application/vnd.github+json")
        .timeout(std::time::Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| "Could not reach GitHub. Check your connection and try again.".to_string())?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("No release has been published yet.".into());
    }
    if !response.status().is_success() {
        return Err(format!("GitHub answered {}. Try again later.", response.status().as_u16()));
    }
    let release: Value = response.json().await.map_err(|_| "GitHub sent an answer that could not be read.".to_string())?;
    let latest = release["tag_name"].as_str().unwrap_or("").trim_start_matches('v').to_string();
    if latest.is_empty() {
        return Err("The latest release has no version number.".into());
    }
    Ok(latest)
}

/// Remembers a newer version and tells every window, so the bar can show its dot.
fn announce_update(app: &AppHandle, latest: &str) {
    let state = app.state::<AppState>();
    let mut known = state.update.lock().unwrap();
    if known.as_deref() == Some(latest) {
        return;
    }
    *known = Some(latest.to_string());
    let _ = app.emit("update-available", json!({"latest": latest}));
}

/// Asks GitHub for the latest release and says whether it is newer than this build.
#[tauri::command]
async fn check_update(app: AppHandle, state: State<'_, AppState>) -> Result<Value, String> {
    let current = env!("CARGO_PKG_VERSION");
    let latest = latest_release(&state.http).await?;
    let newer = is_newer(&latest, current);
    if newer {
        announce_update(&app, &latest);
    }
    Ok(json!({"current": current, "latest": latest, "newer": newer, "can_install": cfg!(unix)}))
}

/// A newer version already found, if any.
#[tauri::command]
fn update_status(state: State<AppState>) -> Value {
    json!({"latest": *state.update.lock().unwrap(), "current": env!("CARGO_PKG_VERSION")})
}

/// Opens Settings on the General tab, where the update button is.
#[tauri::command]
fn open_update(app: AppHandle) {
    show_settings(&app);
    let _ = app.emit("show-tab", "general");
}

/// Installs the latest release. On macOS and Linux the installer runs on its
/// own, quits this copy, replaces it and opens the new one. On Windows the
/// download page opens instead.
#[tauri::command]
fn install_update() -> Result<String, String> {
    if cfg!(unix) {
        std::process::Command::new("sh")
            .args(["-c", &format!("sleep 1; {INSTALL_COMMAND}")])
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .map_err(|e| format!("Could not start the installer: {e}"))?;
        Ok("Updating. Nanodive will close and open again in a moment.".into())
    } else {
        input::open(RELEASES_PAGE)?;
        Ok("The download page is open in your browser.".into())
    }
}

// ---- windows, tray, shortcut ------------------------------------------------

fn show_settings(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("settings") {
        let _ = w.show();
        let _ = w.set_focus();
    }
}

fn toggle_bubble(app: &AppHandle) {
    let Some(w) = app.get_webview_window("bubble") else { return };
    let visible = w.is_visible().unwrap_or(false);
    let focused = w.is_focused().unwrap_or(false);
    if visible && focused {
        let _ = w.hide();
    } else {
        let _ = w.show();
        let _ = w.set_focus();
        let _ = w.emit("focus-input", ());
    }
}

fn apply_capture_setting(app: &AppHandle) {
    let show = app.state::<AppState>().cfg.lock().unwrap().show_in_capture;
    for label in ["bubble", "overlay"] {
        if let Some(w) = app.get_webview_window(label) {
            let _ = w.set_content_protected(!show);
        }
    }
}

/// The overlay is a see-through, click-through window over the main display.
/// It draws the pointer marker, and the status pill when the bar is hidden.
/// Moves a window back inside the usable part of its screen (the part not
/// taken by the menu bar or the Dock) if any of it has ended up outside.
fn keep_on_screen(w: &tauri::WebviewWindow) {
    let monitor = w.current_monitor().ok().flatten().or_else(|| w.primary_monitor().ok().flatten());
    let (Some(m), Ok(pos), Ok(size)) = (monitor, w.outer_position(), w.outer_size()) else { return };
    let area = m.work_area();
    let gap = (4.0 * m.scale_factor()) as i32;
    let (left, top) = (area.position.x + gap, area.position.y + gap);
    let right = area.position.x + area.size.width as i32 - gap - size.width as i32;
    let bottom = area.position.y + area.size.height as i32 - gap - size.height as i32;
    let x = pos.x.min(right).max(left);
    let y = pos.y.min(bottom).max(top);
    if (x, y) != (pos.x, pos.y) {
        let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
    }
}

fn place_overlay(app: &AppHandle) {
    let Some(w) = app.get_webview_window("overlay") else { return };
    let _ = w.set_ignore_cursor_events(true);
    if let Ok(Some(m)) = w.primary_monitor() {
        let s = m.scale_factor();
        // Cover the usable area only, so the status pill sits above the Dock, not behind it.
        let area = m.work_area();
        let _ = w.set_position(LogicalPosition::new(area.position.x as f64 / s, area.position.y as f64 / s));
        let _ = w.set_size(LogicalSize::new(area.size.width as f64 / s, area.size.height as f64 / s));
    }
    let _ = w.show();
    let _ = w.set_ignore_cursor_events(true);
}

fn place_bubble(app: &AppHandle) {
    let Some(w) = app.get_webview_window("bubble") else { return };
    let bubble = app.state::<AppState>().cfg.lock().unwrap().bubble.clone();
    let side = mini_side(&app.state::<AppState>().cfg.lock().unwrap());
    let _ = w.set_size(LogicalSize::new(if bubble.mini { side } else { bubble.width }, if bubble.mini { side } else { 72.0 }));
    // Use the remembered spot if a display still covers it.
    if let (Some(x), Some(y)) = (bubble.x, bubble.y) {
        let on_screen = w.available_monitors().unwrap_or_default().iter().any(|m| {
            let s = m.scale_factor();
            let (left, top) = (m.position().x as f64 / s, m.position().y as f64 / s);
            let (width, height) = (m.size().width as f64 / s, m.size().height as f64 / s);
            x >= left - 20.0 && x < left + width - 40.0 && y >= top && y < top + height - 40.0
        });
        if on_screen {
            let _ = w.set_position(LogicalPosition::new(x, y));
            keep_on_screen(&w);
            return;
        }
    }
    if let Ok(Some(m)) = w.primary_monitor() {
        let scale = m.scale_factor();
        let left = m.position().x as f64 / scale;
        let top = m.position().y as f64 / scale;
        let width = m.size().width as f64 / scale;
        let _ = w.set_position(LogicalPosition::new(left + (width - bubble.width) / 2.0, top + 56.0));
    }
}

/// Lets mouse events fall through the bar to whatever is underneath.
pub fn bubble_passthrough(app: &AppHandle, on: bool) {
    if let Some(w) = app.get_webview_window("bubble") {
        let _ = w.set_ignore_cursor_events(on);
    }
}

/// Registers the shortcuts from the settings. Returns a message for each one
/// that could not be used, so the user can pick another.
fn register_hotkeys(app: &AppHandle) -> Vec<String> {
    let state = app.state::<AppState>();
    let keys = state.cfg.lock().unwrap().hotkeys.clone();
    let _ = app.global_shortcut().unregister_all();
    let mut active = Vec::new();
    let mut warnings = Vec::new();
    for (combo, action, name) in [(keys.toggle, "toggle", "Show or hide"), (keys.voice, "voice", "Voice"), (keys.stop, "stop", "Stop")] {
        if combo.trim().is_empty() {
            continue;
        }
        match combo.parse::<Shortcut>() {
            Ok(shortcut) if active.iter().any(|(s, _)| *s == shortcut) => {
                warnings.push(format!("{name}: {combo} is already used by another Nanodive shortcut."));
            }
            Ok(shortcut) => match app.global_shortcut().register(shortcut) {
                Ok(()) => active.push((shortcut, action)),
                Err(_) => warnings.push(format!("{name}: {combo} is taken by another app. Choose a different shortcut.")),
            },
            Err(_) => warnings.push(format!("{name}: \"{combo}\" is not a valid shortcut.")),
        }
    }
    *state.hotkeys.lock().unwrap() = active;
    warnings
}

fn on_hotkey(app: &AppHandle, pressed: &Shortcut) {
    let state = app.state::<AppState>();
    let action = state.hotkeys.lock().unwrap().iter().find(|(s, _)| s == pressed).map(|(_, a)| *a);
    match action {
        Some("toggle") => toggle_bubble(app),
        Some("voice") => {
            if let Some(w) = app.get_webview_window("bubble") {
                // With the bar hidden, the overlay shows that Nanodive is listening.
                if !state.cfg.lock().unwrap().ui.hide_bubble {
                    let _ = w.show();
                }
                let _ = w.emit("hotkey-voice", ());
            }
        }
        Some("stop") => {
            state.stop.store(true, Ordering::SeqCst);
            state.stop_signal.notify_waiters();
        }
        _ => {}
    }
}

fn main() {
    // `nanodive --version` and `nanodive --update` work from a terminal without opening the app.
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("nanodive {}", env!("CARGO_PKG_VERSION"));
        return;
    }
    if args.iter().any(|a| a == "--update") {
        if !cfg!(unix) {
            println!("Download the latest installer from {RELEASES_PAGE}");
            return;
        }
        let status = std::process::Command::new("sh").args(["-c", "curl -fsSL https://nanodive.app/install.sh | sh"]).status();
        std::process::exit(status.ok().and_then(|s| s.code()).unwrap_or(1));
    }
    // Two TLS stacks end up in the build; pick one provider for both.
    #[allow(deprecated)]
    let _ = rustls::crypto::ring::default_provider().install_default();

    tauri::Builder::default()
        // Opening Nanodive a second time brings the running one forward instead.
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(w) = app.get_webview_window("bubble") {
                let _ = w.show();
                let _ = w.set_focus();
            }
        }))
        .plugin(
            tauri_plugin_global_shortcut::Builder::new()
                .with_handler(|app, pressed, event| {
                    if event.state() == ShortcutState::Pressed {
                        on_hotkey(app, pressed);
                    }
                })
                .build(),
        )
        .setup(move |app| {
            let cfg_path = app.path().app_config_dir()?.join("config.json");
            let models_dir = app.path().app_data_dir()?.join("models");
            let cfg = Config::load(&cfg_path);
            let _ = cfg.save(&cfg_path);
            let http = reqwest::Client::builder()
                .timeout(std::time::Duration::from_secs(180))
                .connect_timeout(std::time::Duration::from_secs(10))
                .user_agent(concat!("nanodive/", env!("CARGO_PKG_VERSION")))
                .build()?;
            app.manage(AppState {
                cfg: Mutex::new(cfg),
                cfg_path,
                models_dir,
                http,
                running: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                stop_signal: tokio::sync::Notify::new(),
                events: tokio::sync::broadcast::channel(64).0,
                recorder: audio::Recorder::default(),
                remote_task: Mutex::new(None),
                remote_status: Mutex::new(json!({"state": "off", "detail": ""})),
                hotkeys: Mutex::new(Vec::new()),
                speech: Mutex::new(None),
                live: Mutex::new(Live::default()),
                decision: Mutex::new(None),
                pairing: std::sync::atomic::AtomicU64::new(0),
                mic_session: std::sync::atomic::AtomicU64::new(0),
                update: Mutex::new(None),
                recent: Mutex::new(Vec::new()),
            });

            let handle = app.handle().clone();
            let show = MenuItem::with_id(app, "show", "Show or hide Nanodive", true, None::<&str>)?;
            let settings = MenuItem::with_id(app, "settings", "Settings…", true, None::<&str>)?;
            let update = MenuItem::with_id(app, "update", "Check for updates…", true, None::<&str>)?;
            let quit = MenuItem::with_id(app, "quit", "Quit Nanodive", true, None::<&str>)?;
            let menu = Menu::with_items(app, &[&show, &settings, &update, &quit])?;
            let mut tray = TrayIconBuilder::new().menu(&menu).tooltip("Nanodive").on_menu_event(|app, event| {
                match event.id.as_ref() {
                    "show" => toggle_bubble(app),
                    "settings" => show_settings(app),
                    "update" => open_update(app.clone()),
                    "quit" => app.exit(0),
                    _ => {}
                }
            });
            if let Some(icon) = app.default_window_icon() {
                tray = tray.icon(icon.clone());
            }
            tray.build(app)?;

            // Look for a newer version shortly after start, then every six hours.
            let checker = handle.clone();
            let tray_update = update.clone();
            tauri::async_runtime::spawn(async move {
                tokio::time::sleep(std::time::Duration::from_secs(20)).await;
                loop {
                    let state = checker.state::<AppState>();
                    let wanted = state.cfg.lock().unwrap().auto_update_check;
                    if wanted {
                        if let Ok(latest) = latest_release(&state.http).await {
                            if is_newer(&latest, env!("CARGO_PKG_VERSION")) {
                                let _ = tray_update.set_text(format!("Update to {latest}…"));
                                announce_update(&checker, &latest);
                            }
                        }
                    }
                    tokio::time::sleep(std::time::Duration::from_secs(6 * 3600)).await;
                }
            });

            // Another app may own a shortcut; the tray menu still works then.
            for warning in register_hotkeys(&handle) {
                eprintln!("{warning}");
            }
            place_bubble(&handle);
            place_overlay(&handle);
            let (hidden, first_run) = {
                let cfg = handle.state::<AppState>().cfg.lock().unwrap().clone();
                (cfg.ui.hide_bubble, !cfg.onboarded)
            };
            if hidden {
                if let Some(w) = handle.get_webview_window("bubble") {
                    let _ = w.hide();
                }
            }
            // First run opens the setup; `nanodive --settings` opens Settings any time.
            if first_run || std::env::args().any(|a| a.starts_with("--settings")) {
                show_settings(&handle);
            }
            apply_capture_setting(&handle);
            remote::restart(&handle);
            Ok(())
        })
        .on_window_event(|window, event| {
            // Closing Settings hides it; the app lives in the tray.
            if let WindowEvent::CloseRequested { api, .. } = event {
                if window.label() == "settings" {
                    api.prevent_close();
                    let _ = window.hide();
                }
            }
        })
        .invoke_handler(tauri::generate_handler![
            get_state,
            save_config,
            list_models,
            test_provider,
            cli_status,
            run_task,
            stop_task,
            update_status,
            open_update,
            tip_seen,
            memory_get,
            memory_set,
            memory_open,
            cancel_listening,
            replay_count,
            replay_clear,
            forget_listening,
            pair_start,
            pair_cancel,
            check_update,
            install_update,
            decide,
            start_listening,
            stop_listening,
            whisper_models,
            download_whisper,
            delete_whisper,
            voice_status,
            download_voice,
            delete_voice,
            try_voice,
            ollama_pull,
            permissions,
            open_permission,
            test_capture,
            remote_info,
            account_sign_in,
            account_sign_out,
            open_site,
            list_mics,
            show_bubble,
            open_settings,
            hotkeys_pause,
            bubble_layout,
            bubble_moved,
            hide_bubble,
            open_external,
        ])
        .run(tauri::generate_context!())
        .expect("error while running Nanodive");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(is_newer("0.2.0", "0.1.9"));
        assert!(is_newer("v0.10.0", "0.9.3"), "ten is more than nine");
        assert!(is_newer("1.0.0", "0.99.99"));
        assert!(!is_newer("0.1.0", "0.1.0"));
        assert!(!is_newer("0.1.0", "0.2.0"));
        assert!(!is_newer("garbage", "0.1.0"));
    }
}
