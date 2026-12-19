//! Model downloads: Whisper files from Hugging Face, and Ollama pulls.
use futures_util::StreamExt;
use serde::Serialize;
use serde_json::{json, Value};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter};
use tokio::io::AsyncWriteExt;

/// (id, label, approximate size in MB)
pub const WHISPER: &[(&str, &str, u64)] = &[
    ("tiny", "Tiny: fastest, fine for short commands", 75),
    ("base", "Base: balanced (recommended)", 142),
    ("small", "Small: more accurate, slower", 466),
    ("large-v3-turbo-q5_0", "Large v3 Turbo: best accuracy, all languages", 547),
];

static BUSY: Mutex<Option<HashSet<String>>> = Mutex::new(None);

#[derive(Serialize)]
pub struct WhisperModel {
    pub id: &'static str,
    pub label: &'static str,
    pub size_mb: u64,
    pub installed: bool,
}

pub fn whisper_path(dir: &Path, id: &str) -> PathBuf {
    dir.join(format!("ggml-{id}.bin"))
}

pub fn whisper_list(dir: &Path) -> Vec<WhisperModel> {
    WHISPER
        .iter()
        .map(|&(id, label, size_mb)| WhisperModel { id, label, size_mb, installed: whisper_path(dir, id).exists() })
        .collect()
}

fn known(id: &str) -> Result<&'static str, String> {
    WHISPER.iter().find(|m| m.0 == id).map(|m| m.0).ok_or_else(|| "Unknown model.".to_string())
}

fn progress(app: &AppHandle, kind: &str, id: &str, done: u64, total: u64, status: &str) {
    let _ = app.emit("download", json!({"kind": kind, "id": id, "done": done, "total": total, "status": status}));
}

/// Marks a download as running; the guard clears it when dropped.
struct Claim(String);

impl Claim {
    fn take(key: String) -> Result<Self, String> {
        let mut busy = BUSY.lock().unwrap();
        if !busy.get_or_insert_with(HashSet::new).insert(key.clone()) {
            return Err("That download is already running.".into());
        }
        Ok(Self(key))
    }
}

impl Drop for Claim {
    fn drop(&mut self) {
        if let Some(set) = BUSY.lock().unwrap().as_mut() {
            set.remove(&self.0);
        }
    }
}

pub async fn download_whisper(app: &AppHandle, http: &reqwest::Client, dir: &Path, id: &str) -> Result<(), String> {
    let id = known(id)?;
    let _claim = Claim::take(format!("whisper:{id}"))?;
    tokio::fs::create_dir_all(dir).await.map_err(|e| e.to_string())?;
    let url = format!("https://huggingface.co/ggerganov/whisper.cpp/resolve/main/ggml-{id}.bin");
    let res = http
        .get(&url)
        .timeout(std::time::Duration::from_secs(60 * 60))
        .send()
        .await
        .map_err(|e| format!("Download failed: {e}"))?;
    if !res.status().is_success() {
        return Err(format!("Download failed: {}", res.status()));
    }
    let total = res.content_length().unwrap_or(0);
    let part = dir.join(format!("ggml-{id}.bin.part"));
    let mut file = tokio::fs::File::create(&part).await.map_err(|e| e.to_string())?;
    let mut stream = res.bytes_stream();
    let (mut done, mut last) = (0u64, 0u64);
    progress(app, "whisper", id, 0, total, "downloading");
    while let Some(chunk) = stream.next().await {
        let chunk = match chunk {
            Ok(c) => c,
            Err(e) => {
                let _ = tokio::fs::remove_file(&part).await;
                return Err(format!("Download interrupted: {e}"));
            }
        };
        file.write_all(&chunk).await.map_err(|e| e.to_string())?;
        done += chunk.len() as u64;
        if done - last > 512 * 1024 {
            last = done;
            progress(app, "whisper", id, done, total, "downloading");
        }
    }
    file.flush().await.map_err(|e| e.to_string())?;
    drop(file);
    if total > 0 && done != total {
        let _ = tokio::fs::remove_file(&part).await;
        return Err("Download was incomplete. Try again.".into());
    }
    tokio::fs::rename(&part, whisper_path(dir, id)).await.map_err(|e| e.to_string())?;
    progress(app, "whisper", id, done, done, "done");
    Ok(())
}

pub fn delete_whisper(dir: &Path, id: &str) -> Result<(), String> {
    let path = whisper_path(dir, known(id)?);
    if path.exists() {
        std::fs::remove_file(path).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Asks a local Ollama to pull a model and relays its progress.
pub async fn ollama_pull(app: &AppHandle, http: &reqwest::Client, base: &str, name: &str) -> Result<(), String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Enter a model name, for example a vision model from ollama.com/library.".into());
    }
    let _claim = Claim::take(format!("ollama:{name}"))?;
    let root = base.trim_end_matches('/').trim_end_matches("/v1");
    let res = http
        .post(format!("{root}/api/pull"))
        .timeout(std::time::Duration::from_secs(6 * 60 * 60))
        .json(&json!({"model": name, "stream": true}))
        .send()
        .await
        .map_err(|_| format!("Can't reach Ollama at {root}. Is it running?"))?;
    if !res.status().is_success() {
        return Err(format!("Ollama refused the pull: {}", res.status()));
    }
    let mut stream = res.bytes_stream();
    let mut pending = Vec::<u8>::new();
    while let Some(chunk) = stream.next().await {
        pending.extend_from_slice(&chunk.map_err(|e| format!("Pull interrupted: {e}"))?);
        while let Some(pos) = pending.iter().position(|b| *b == b'\n') {
            let line: Vec<u8> = pending.drain(..=pos).collect();
            let Ok(v) = serde_json::from_slice::<Value>(&line) else { continue };
            if let Some(err) = v["error"].as_str() {
                return Err(format!("Ollama: {err}"));
            }
            progress(
                app,
                "ollama",
                name,
                v["completed"].as_u64().unwrap_or(0),
                v["total"].as_u64().unwrap_or(0),
                v["status"].as_str().unwrap_or(""),
            );
        }
    }
    progress(app, "ollama", name, 1, 1, "done");
    Ok(())
}
