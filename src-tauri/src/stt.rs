//! Speech to text: Whisper on this machine, or a provider's transcription endpoint.
use crate::{audio, providers, AppState};
use tauri::{AppHandle, Manager};

/// Cuts a recording down to the part with a voice in it, with a short
/// margin. Speech recognition invents words when given long silence, and
/// takes longer to do it.
pub fn trim(samples: &[f32]) -> &[f32] {
    const FRAME: usize = (audio::RATE as usize) / 50; // 20 ms
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    let bar = (peak * 0.12).max(0.015);
    let loud: Vec<bool> = samples.chunks(FRAME).map(|f| f.iter().any(|s| s.abs() > bar)).collect();
    let (Some(first), Some(last)) = (loud.iter().position(|l| *l), loud.iter().rposition(|l| *l)) else { return &[] };
    let start = (first * FRAME).saturating_sub(audio::RATE as usize * 3 / 10);
    let end = ((last + 1) * FRAME + audio::RATE as usize * 4 / 10).min(samples.len());
    &samples[start..end]
}

/// Speech recognition sometimes loops on one phrase. Keep what came before the loop.
pub fn unloop(text: &str) -> String {
    // Notes about sounds, such as "[Music]" or "(coughs)", are not part of what was said.
    let mut spoken = String::new();
    let mut depth = 0usize;
    for c in text.chars() {
        match c {
            '[' | '(' => depth += 1,
            ']' | ')' => depth = depth.saturating_sub(1),
            _ if depth == 0 => spoken.push(c),
            _ => {}
        }
    }
    // Recognition sometimes opens with a dash or a stray mark.
    let text = spoken.trim().trim_start_matches(|c: char| !c.is_alphanumeric()).trim();
    let sentences: Vec<&str> = text.split_inclusive(['.', '!', '?']).map(str::trim).filter(|s| !s.is_empty()).collect();
    for (i, s) in sentences.iter().enumerate() {
        if sentences[i + 1..].iter().filter(|other| *other == s).count() >= 2 {
            return sentences[..i].join(" ");
        }
    }
    text.trim().to_string()
}

pub async fn transcribe(app: &AppHandle, samples: Vec<f32>) -> Result<String, String> {
    // For development: NANODIVE_TRACE=<folder> keeps each recording as it was heard.
    if let Ok(dir) = std::env::var("NANODIVE_TRACE") {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let _ = std::fs::write(format!("{dir}/{stamp}-heard.wav"), audio::wav(&samples));
    }
    let mut samples = trim(&samples).to_vec();
    // A quiet microphone is brought up to a normal level, which recognition handles far better.
    let peak = samples.iter().fold(0f32, |m, s| m.max(s.abs()));
    if peak > 0.005 && peak < 0.5 {
        let gain = (0.7 / peak).min(25.0);
        for s in samples.iter_mut() {
            *s = (*s * gain).clamp(-1.0, 1.0);
        }
    }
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
    let text = unloop(&text);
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
        // One short request per recording: no second guesses at higher temperatures, which is where invented text comes from.
        params.set_single_segment(true);
        params.set_suppress_blank(true);
        params.set_temperature_inc(0.0);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trimming_keeps_the_voice_and_a_margin() {
        let rate = audio::RATE as usize;
        let mut clip = vec![0.001f32; rate * 5];
        for s in clip[rate * 3..rate * 4].iter_mut() {
            *s = 0.5;
        }
        let cut = trim(&clip);
        assert!(cut.len() > rate && cut.len() < rate * 2, "{} samples", cut.len());
        assert!(trim(&vec![0.0f32; rate]).is_empty(), "silence trims to nothing");
    }

    #[test]
    fn loops_are_cut() {
        assert_eq!(unloop("Go to Google."), "Go to Google.");
        assert_eq!(unloop("Open the menu. I said try. I said try. I said try."), "Open the menu.");
        assert_eq!(unloop("Thank you. Thank you. Thank you."), "");
        assert_eq!(unloop("[Music] Scroll down."), "Scroll down.");
        assert_eq!(unloop("(gun shots)"), "");
        assert_eq!(unloop("-  Search for best SEO tools."), "Search for best SEO tools.");
        assert_eq!(unloop("¿Dónde está?"), "Dónde está?");
    }
}
