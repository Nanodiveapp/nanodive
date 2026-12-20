//! Remote link: an outbound WebSocket to a relay, so a browser can watch the
//! screen and send commands. Off unless the user turns it on.
use crate::{agent, screen, AppState};
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message;

fn set_status(app: &AppHandle, state: &str, detail: &str) {
    let payload = json!({"state": state, "detail": detail});
    *app.state::<AppState>().remote_status.lock().unwrap() = payload.clone();
    let _ = app.emit("remote", payload);
}

pub fn ws_url(server: &str) -> Result<String, String> {
    let s = server.trim().trim_end_matches('/');
    let url = if let Some(rest) = s.strip_prefix("https://") {
        format!("wss://{rest}")
    } else if let Some(rest) = s.strip_prefix("http://") {
        format!("ws://{rest}")
    } else if s.starts_with("ws://") || s.starts_with("wss://") {
        s.to_string()
    } else {
        return Err("The server address must start with https:// or http://".into());
    };
    Ok(format!("{url}/ws"))
}

/// Starts, restarts or stops the link to match the current settings.
pub fn restart(app: &AppHandle) {
    let state = app.state::<AppState>();
    if let Some(task) = state.remote_task.lock().unwrap().take() {
        task.abort();
    }
    let remote = state.cfg.lock().unwrap().remote.clone();
    if remote.account_token.is_empty() {
        set_status(app, "signed_out", "");
        return;
    }
    if !remote.enabled {
        set_status(app, "off", "");
        return;
    }
    let app2 = app.clone();
    let task = tauri::async_runtime::spawn(async move {
        let mut wait = 2;
        loop {
            set_status(&app2, "connecting", "");
            match session(&app2).await {
                Ok(()) => wait = 2,
                Err(e) => {
                    set_status(&app2, "offline", &e);
                    wait = (wait * 2).min(30);
                }
            }
            tokio::time::sleep(Duration::from_secs(wait)).await;
        }
    });
    *state.remote_task.lock().unwrap() = Some(task);
}

fn fingerprint(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325u64, |h, b| (h ^ *b as u64).wrapping_mul(0x100000001b3))
}

/// Stops the capture task when the session ends for any reason.
struct AbortOnDrop(tauri::async_runtime::JoinHandle<()>);

impl Drop for AbortOnDrop {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// Captures the screen while someone is watching and passes on frames that changed.
/// It runs beside the session loop so a slow capture never delays a command.
async fn capture_loop(watching: Arc<AtomicBool>, resend: Arc<AtomicBool>, frames: mpsc::Sender<Vec<u8>>) {
    let mut last = 0u64;
    loop {
        tokio::time::sleep(Duration::from_millis(400)).await;
        if !watching.load(Ordering::Relaxed) {
            continue;
        }
        if resend.swap(false, Ordering::Relaxed) {
            last = 0;
        }
        // A failed capture (no permission yet) just means no frame this round.
        let Ok(Ok(shot)) = tokio::task::spawn_blocking(|| screen::capture(1024, 45)).await else { continue };
        let print = fingerprint(&shot.jpeg);
        if print != last {
            last = print;
            if frames.send(shot.jpeg).await.is_err() {
                return;
            }
        }
    }
}

async fn session(app: &AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let remote = state.cfg.lock().unwrap().remote.clone();
    let url = ws_url(&remote.server())?;
    let (ws, _) = tokio::time::timeout(Duration::from_secs(15), tokio_tungstenite::connect_async(&url))
        .await
        .map_err(|_| "The relay did not answer.".to_string())?
        .map_err(|e| format!("Can't reach the relay: {e}"))?;
    let (mut tx, mut rx) = ws.split();
    let hello = json!({
        "role": "device",
        "id": remote.device_id,
        "token": remote.token,
        "account": remote.account_token,
        "name": crate::computer_name(),
        "platform": std::env::consts::OS,
    });
    tx.send(Message::Text(hello.to_string())).await.map_err(|e| e.to_string())?;

    let mut events = state.events.subscribe();
    let watching = Arc::new(AtomicBool::new(false));
    let resend = Arc::new(AtomicBool::new(false));
    let (frame_tx, mut frames) = mpsc::channel::<Vec<u8>>(1);
    let _capture = AbortOnDrop(tauri::async_runtime::spawn(capture_loop(watching.clone(), resend.clone(), frame_tx)));

    loop {
        tokio::select! {
            msg = rx.next() => {
                let msg = match msg {
                    Some(Ok(m)) => m,
                    Some(Err(e)) => return Err(format!("Connection lost: {e}")),
                    None => return Err("The relay closed the connection.".into()),
                };
                let Message::Text(text) = msg else { continue };
                let Ok(v) = serde_json::from_str::<Value>(&text) else { continue };
                match v["type"].as_str().unwrap_or("") {
                    "ready" => set_status(app, "online", ""),
                    "error" => return Err(v["message"].as_str().unwrap_or("The relay refused the connection.").to_string()),
                    "viewers" => {
                        let n = v["n"].as_u64().unwrap_or(0);
                        watching.store(n > 0, Ordering::Relaxed);
                        // A browser that just joined needs a frame even if the screen is still.
                        resend.store(true, Ordering::Relaxed);
                        set_status(app, "online", &if n > 0 { format!("{n} watching") } else { String::new() });
                    }
                    "command" => {
                        let task = v["text"].as_str().unwrap_or("").trim().to_string();
                        if !task.is_empty() && task.len() <= 2000 {
                            tauri::async_runtime::spawn(agent::run(app.clone(), task, "remote"));
                        }
                    }
                    "stop" => {
                        state.stop.store(true, Ordering::SeqCst);
                        state.stop_signal.notify_waiters();
                    }
                    _ => {}
                }
            }
            event = events.recv() => {
                if let (Ok(text), true) = (event, watching.load(Ordering::Relaxed)) {
                    tx.send(Message::Text(text)).await.map_err(|e| e.to_string())?;
                }
            }
            Some(jpeg) = frames.recv() => {
                tx.send(Message::Binary(jpeg)).await.map_err(|e| e.to_string())?;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls() {
        assert_eq!(ws_url("https://nanodive.app/").unwrap(), "wss://nanodive.app/ws");
        assert_eq!(ws_url("http://localhost:8787").unwrap(), "ws://localhost:8787/ws");
        assert!(ws_url("nanodive.app").is_err());
    }
}
