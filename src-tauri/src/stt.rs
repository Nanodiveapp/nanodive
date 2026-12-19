//! Speech to text: Whisper on this machine, or a provider's transcription endpoint.
use crate::{audio, providers, AppState};
use tauri::{AppHandle, Manager};

pub async fn transcribe(app: &AppHandle, samples: Vec<f32>) -> Result<String, String> {
    if samples.len() < (audio::RATE as usize) / 3 {
        return Err("That was too short. Hold on a little longer and speak.".into());
    }
    let state = app.state::<AppState>();
    let cfg = state.cfg.lock().unwrap().clone();
    let text = match cfg.stt.mode.as_str() {
        "api" => via_api(&state, &cfg, &samples).await?,
        "local" => local(&state, &cfg, samples).await?,
        _ => return Err("Voice input is off. Turn it on in Settings, under Voice.".into()),
    };
    let text = text.trim().to_string();
    // Whisper marks silence like this.
    if text.is_empty() || text == "[BLANK_AUDIO]" {
        return Err("I didn't catch that.".into());
    }
    Ok(text)
}

async fn via_api(state: &AppState, cfg: &crate::config::Config, samples: &[f32]) -> Result<String, String> {
    let p = providers::resolve(cfg, &cfg.stt.api_provider)?;
    if p.spec.kind != "openai" {
        return Err(format!("{} has no transcription endpoint. Pick another provider under Voice.", p.spec.name));
    }
    let file = reqwest::multipart::Part::bytes(audio::wav(samples))
        .file_name("speech.wav")
        .mime_str("audio/wav")
        .map_err(|e| e.to_string())?;
    let mut form = reqwest::multipart::Form::new().part("file", file).text("model", cfg.stt.api_model.clone());
    if cfg.stt.language != "auto" && !cfg.stt.language.is_empty() {
        form = form.text("language", cfg.stt.language.clone());
    }
    let req = state.http.post(format!("{}/audio/transcriptions", p.base)).multipart(form);
    let req = if p.key.is_empty() { req } else { req.bearer_auth(&p.key) };
    let res = req.send().await.map_err(|e| format!("Transcription failed: {e}"))?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(format!("Transcription failed ({status}): {}", body.chars().take(200).collect::<String>()));
    }
    let v: serde_json::Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    Ok(v["text"].as_str().unwrap_or_default().to_string())
}

#[cfg(not(feature = "local-stt"))]
async fn local(_: &AppState, _: &crate::config::Config, _: Vec<f32>) -> Result<String, String> {
    Err("This build has no local Whisper. Choose a transcription API in Settings, under Voice.".into())
}

#[cfg(feature = "local-stt")]
async fn local(state: &AppState, cfg: &crate::config::Config, samples: Vec<f32>) -> Result<String, String> {
    use std::sync::{Arc, Mutex};
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    // The loaded model is kept between requests; loading it is the slow part.
    static LOADED: Mutex<Option<(String, Arc<WhisperContext>)>> = Mutex::new(None);

    let path = crate::models::whisper_path(&state.models_dir, &cfg.stt.local_model);
    if !path.exists() {
        return Err("No Whisper model yet. Download one in Settings, under Voice.".into());
    }
    let path = path.to_string_lossy().to_string();
    let language = cfg.stt.language.clone();

    tokio::task::spawn_blocking(move || {
        let ctx = {
            let mut slot = LOADED.lock().unwrap();
            match &*slot {
                Some((p, ctx)) if *p == path => ctx.clone(),
                _ => {
                    let ctx = WhisperContext::new_with_params(&path, WhisperContextParameters::default())
                        .map_err(|e| format!("Couldn't load the Whisper model: {e}"))?;
                    let ctx = Arc::new(ctx);
                    *slot = Some((path.clone(), ctx.clone()));
                    ctx
                }
            }
        };
        let mut whisper = ctx.create_state().map_err(|e| e.to_string())?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        let threads = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4).min(8);
        params.set_n_threads(threads as i32);
        params.set_language(Some(if language.is_empty() { "auto" } else { &language }));
        params.set_no_context(true);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        whisper.full(params, &samples).map_err(|e| format!("Transcription failed: {e}"))?;
        let n = whisper.full_n_segments().map_err(|e| e.to_string())?;
        let mut text = String::new();
        for i in 0..n {
            text.push_str(&whisper.full_get_segment_text_lossy(i).map_err(|e| e.to_string())?);
        }
        Ok(text)
    })
    .await
    .map_err(|e| e.to_string())?
}
