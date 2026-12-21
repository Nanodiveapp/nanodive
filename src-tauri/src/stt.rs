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

/// Threads for speech recognition: one per physical core. Intel Macs report
/// two threads per core, and the second one slows this work down.
fn speech_threads() -> i32 {
    let logical = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(4);
    let physical = if cfg!(target_arch = "x86_64") { (logical / 2).max(1) } else { logical };
    physical.clamp(1, 8) as i32
}

/// Encoder positions for a recording of `samples` at 16 kHz: what the sound
/// needs plus a margin, never more than the model's full 30 s (1500).
fn audio_window(samples: usize) -> i32 {
    ((samples as f64 / audio::RATE as f64 * 50.0) as i32 + 64).clamp(256, 1500)
}

/// What a live reading returns when a newer one replaced it.
pub const STOPPED: &str = "stopped";

pub async fn transcribe(app: &AppHandle, samples: Vec<f32>) -> Result<String, String> {
    transcribe_with(app, samples, None).await
}

/// `draft` is the microphone session of a reading taken while the person is
/// still talking: it is shown as they speak, and becomes the answer when
/// nothing was said after it.
pub async fn transcribe_with(app: &AppHandle, samples: Vec<f32>, draft: Option<u64>) -> Result<String, String> {
    // For development: NANODIVE_TRACE=<folder> keeps each recording as it was heard.
    if let Ok(dir) = std::env::var("NANODIVE_TRACE") {
        let stamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis()).unwrap_or(0);
        let kind = if draft.is_some() { "draft" } else { "heard" };
        let _ = std::fs::write(format!("{dir}/{stamp}-{kind}.wav"), audio::wav(&samples));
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
        "local" => local(&state, &cfg, samples, draft).await?,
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
async fn local(_: &AppState, _: &crate::config::Config, _: Vec<f32>, _: Option<u64>) -> Result<String, String> {
    Err("This build has no local Whisper. Choose a transcription API in Settings, under Voice.".into())
}

/// One reading at a time: two side by side each take as long as both together.
#[cfg(feature = "local-stt")]
static READING: std::sync::Mutex<()> = std::sync::Mutex::new(());
/// Live readings under way, by microphone session, each with a flag that stops it.
static DRAFTS: std::sync::Mutex<Vec<(u64, std::sync::Arc<std::sync::atomic::AtomicBool>)>> = std::sync::Mutex::new(Vec::new());
/// How long the last full reading took, in milliseconds.
static LAST_MS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
/// Above this, words cannot be shown as they are spoken: each reading would
/// arrive after the next words, and would hold up the one that matters.
const LIVE_LIMIT_MS: u32 = 1500;

/// Stops the live readings of one microphone session. Only newer speech in
/// the same session makes a reading useless; another session may still need it.
pub fn cancel_draft(session: u64) {
    DRAFTS.lock().unwrap().retain(|(s, flag)| {
        if *s == session {
            flag.store(true, std::sync::atomic::Ordering::SeqCst);
        }
        *s != session
    });
}

/// The speech model is too slow on this computer to show words as they are spoken.
pub fn too_slow_for_live() -> bool {
    LAST_MS.load(std::sync::atomic::Ordering::Relaxed) > LIVE_LIMIT_MS
}

/// Parakeet, loaded once and kept, with the folder it came from.
#[cfg(feature = "fast-voice")]
static PARAKEET: std::sync::Mutex<Option<(std::path::PathBuf, sherpa_onnx::OfflineRecognizer)>> = std::sync::Mutex::new(None);

/// Loads Parakeet if it is not loaded yet. This takes a few seconds, once.
#[cfg(feature = "fast-voice")]
fn parakeet_load(folder: &std::path::Path) -> Result<(), String> {
    use sherpa_onnx::{OfflineModelConfig, OfflineRecognizer, OfflineRecognizerConfig, OfflineTransducerModelConfig};
    let mut slot = PARAKEET.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|l| l.0 == folder) {
        return Ok(());
    }
    let file = |name: &str| Some(folder.join(name).to_string_lossy().to_string());
    let config = OfflineRecognizerConfig {
        model_config: OfflineModelConfig {
            transducer: OfflineTransducerModelConfig { encoder: file("encoder.int8.onnx"), decoder: file("decoder.int8.onnx"), joiner: file("joiner.int8.onnx") },
            tokens: file("tokens.txt"),
            model_type: Some("nemo_transducer".into()),
            num_threads: speech_threads(),
            ..Default::default()
        },
        ..Default::default()
    };
    let recognizer = OfflineRecognizer::create(&config).ok_or("Couldn't load the Parakeet model. Remove it and download it again in Settings, under Voice.")?;
    *slot = Some((folder.to_path_buf(), recognizer));
    Ok(())
}

/// Reads speech with Parakeet v3.
#[cfg(feature = "fast-voice")]
fn parakeet_read(folder: &std::path::Path, samples: &[f32]) -> Result<String, String> {
    parakeet_load(folder)?;
    let slot = PARAKEET.lock().unwrap_or_else(|e| e.into_inner());
    let recognizer = &slot.as_ref().ok_or("The Parakeet model is not loaded.")?.1;
    let stream = recognizer.create_stream();
    stream.accept_waveform(audio::RATE as i32, samples);
    recognizer.decode(&stream);
    Ok(stream.get_result().map(|r| r.text).unwrap_or_default())
}

/// Called when the microphone opens: gets Parakeet ready while the person is
/// still talking, so the first request does not wait for it to load.
pub fn warm(state: &AppState) {
    #[cfg(feature = "fast-voice")]
    {
        let id = crate::models::PARAKEET.id;
        let chosen = {
            let cfg = state.cfg.lock().unwrap();
            cfg.stt.mode == "local" && cfg.stt.local_model == id
        };
        if chosen && crate::models::installed(&state.models_dir, id) {
            let folder = crate::models::pack_dir(&state.models_dir, id);
            std::thread::spawn(move || {
                let _ = parakeet_load(&folder);
            });
        }
    }
    #[cfg(not(feature = "fast-voice"))]
    let _ = state;
}

#[cfg(not(feature = "fast-voice"))]
fn parakeet_load(_: &std::path::Path) -> Result<(), String> {
    Ok(())
}

#[cfg(not(feature = "fast-voice"))]
fn parakeet_read(_: &std::path::Path, _: &[f32]) -> Result<String, String> {
    Err("This build has no Parakeet. Choose a Whisper model in Settings, under Voice.".into())
}

#[cfg(feature = "local-stt")]
unsafe extern "C" fn should_stop(flag: *mut std::ffi::c_void) -> bool {
    // SAFETY: points at an AtomicBool kept alive until the reading returns.
    unsafe { (*(flag as *const std::sync::atomic::AtomicBool)).load(std::sync::atomic::Ordering::SeqCst) }
}

#[cfg(feature = "local-stt")]
async fn local(state: &AppState, cfg: &crate::config::Config, samples: Vec<f32>, draft: Option<u64>) -> Result<String, String> {
    use std::sync::{Arc, Mutex};
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    // The loaded model is kept between requests; loading it is the slow part.
    static LOADED: Mutex<Option<(String, Arc<WhisperContext>)>> = Mutex::new(None);
    // With the language on "auto", working out the language is most of the
    // time a short sentence takes. Once it is known it is reused, and checked
    // again every few sentences in case the speaker switches.
    static HEARD: Mutex<(Option<i32>, u32)> = Mutex::new((None, 0));
    const RECHECK_EVERY: u32 = 6;

    if !crate::models::installed(&state.models_dir, &cfg.stt.local_model) {
        return Err("No speech model yet. Download one in Settings, under Voice.".into());
    }
    let parakeet = (cfg.stt.local_model == crate::models::PARAKEET.id).then(|| crate::models::pack_dir(&state.models_dir, crate::models::PARAKEET.id));
    let path = crate::models::whisper_path(&state.models_dir, &cfg.stt.local_model).to_string_lossy().to_string();
    let language = cfg.stt.language.clone();

    tokio::task::spawn_blocking(move || {
        let cancel = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        if let Some(session) = draft {
            cancel_draft(session);
            DRAFTS.lock().unwrap().push((session, cancel.clone()));
        }
        // Whatever happens below, this reading leaves the list when it ends.
        struct Leave(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl Drop for Leave {
            fn drop(&mut self) {
                DRAFTS.lock().unwrap().retain(|(_, flag)| !std::sync::Arc::ptr_eq(flag, &self.0));
            }
        }
        let _leave = Leave(cancel.clone());
        let _turn = READING.lock().unwrap_or_else(|e| e.into_inner());
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(STOPPED.to_string());
        }
        if let Some(folder) = parakeet {
            // Loading is not counted: only the reading itself says how quick this computer is.
            parakeet_load(&folder)?;
            let started = std::time::Instant::now();
            // Parakeet works out the language by itself and cannot be stopped
            // half way, but is quick enough that it does not need to be.
            let text = parakeet_read(&folder, &samples)?;
            if cancel.load(std::sync::atomic::Ordering::SeqCst) {
                return Err(STOPPED.to_string());
            }
            LAST_MS.store(started.elapsed().as_millis() as u32, std::sync::atomic::Ordering::Relaxed);
            return Ok(text);
        }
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
        let started = std::time::Instant::now();
        let mut whisper = ctx.create_state().map_err(|e| e.to_string())?;
        let mut params = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
        params.set_n_threads(speech_threads());
        let auto = language.is_empty() || language == "auto";
        let remembered = if auto {
            let mut heard = HEARD.lock().unwrap();
            // Drafts are not counted: a long sentence would otherwise ask for a check every few seconds.
            if draft.is_none() {
                heard.1 += 1;
            }
            if heard.1 % RECHECK_EVERY == 0 { None } else { heard.0 }
        } else {
            None
        };
        let lang = match remembered {
            Some(id) => whisper_rs::get_lang_str(id).unwrap_or("auto").to_string(),
            None if auto => "auto".to_string(),
            None => language.clone(),
        };
        params.set_language(Some(&lang));
        // The model reads 30 s of sound at a time; a short request needs only
        // the part that holds it (50 positions a second), which is much faster.
        params.set_audio_ctx(audio_window(samples.len()));
        params.set_no_context(true);
        // One short request per recording: no second guesses at higher temperatures, which is where invented text comes from.
        params.set_single_segment(true);
        params.set_suppress_blank(true);
        params.set_temperature_inc(0.0);
        params.set_print_special(false);
        params.set_print_progress(false);
        params.set_print_realtime(false);
        params.set_print_timestamps(false);
        if draft.is_some() {
            // SAFETY: `cancel` outlives `full`, which is the only caller.
            unsafe {
                params.set_abort_callback(Some(should_stop));
                params.set_abort_callback_user_data(std::sync::Arc::as_ptr(&cancel) as *mut std::ffi::c_void);
            }
        }
        let result = whisper.full(params, &samples);
        if cancel.load(std::sync::atomic::Ordering::SeqCst) {
            return Err(STOPPED.to_string());
        }
        result.map_err(|e| format!("Transcription failed: {e}"))?;
        LAST_MS.store(started.elapsed().as_millis() as u32, std::sync::atomic::Ordering::Relaxed);
        if auto && lang == "auto" {
            if let Ok(id) = whisper.full_lang_id_from_state() {
                HEARD.lock().unwrap().0 = Some(id);
            }
        }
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
    fn short_recordings_use_a_short_window() {
        let rate = audio::RATE as usize;
        assert_eq!(audio_window(rate * 2), 256, "two seconds");
        assert_eq!(audio_window(rate * 10), 564);
        assert_eq!(audio_window(rate * 60), 1500, "never more than the full window");
        assert!(speech_threads() >= 1);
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

#[cfg(all(test, feature = "local-stt"))]
mod speed {
    use std::time::Instant;
    use whisper_rs::{FullParams, SamplingStrategy, WhisperContext, WhisperContextParameters};

    fn read_wav(path: &str) -> Vec<f32> {
        let bytes = std::fs::read(path).unwrap();
        bytes[44..].chunks_exact(2).map(|b| i16::from_le_bytes([b[0], b[1]]) as f32 / 32768.0).collect()
    }

    /// Times transcription settings on saved recordings. Run by hand:
    /// NANODIVE_WAVS="a.wav b.wav" cargo test --release speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn transcription_speed() {
        let models = dirs_models();
        let wavs: Vec<Vec<f32>> = std::env::var("NANODIVE_WAVS").unwrap().split_whitespace().map(read_wav).map(|s| super::trim(&s).to_vec()).collect();
        let cores = std::env::var("NANODIVE_CORES").ok().and_then(|c| c.parse().ok()).unwrap_or(4);
        for model in ["base", "tiny"] {
            let ctx = WhisperContext::new_with_params(&format!("{models}/ggml-{model}.bin"), WhisperContextParameters::default()).unwrap();
            for (label, threads, lang, short) in [("now: 8 threads, auto language, 30 s window", 8, "auto", false), ("cores only", cores, "auto", false), ("cores, short window", cores, "auto", true), ("cores, short window, English set", cores, "en", true)] {
                let mut times = Vec::new();
                let mut texts = Vec::new();
                for samples in &wavs {
                    let mut state = ctx.create_state().unwrap();
                    let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
                    p.set_n_threads(threads);
                    p.set_language(Some(lang));
                    p.set_no_context(true);
                    p.set_single_segment(true);
                    p.set_suppress_blank(true);
                    p.set_temperature_inc(0.0);
                    p.set_print_special(false);
                    p.set_print_progress(false);
                    p.set_print_realtime(false);
                    p.set_print_timestamps(false);
                    if short {
                        // 1500 encoder positions cover 30 s; use what the clip needs, plus room.
                        let ctx = ((samples.len() as f64 / 16000.0 * 50.0) as i32 + 64).clamp(256, 1500);
                        p.set_audio_ctx(ctx);
                    }
                    let t = Instant::now();
                    state.full(p, samples).unwrap();
                    times.push(t.elapsed().as_secs_f64());
                    let text: String = (0..state.full_n_segments().unwrap()).map(|i| state.full_get_segment_text_lossy(i).unwrap()).collect();
                    texts.push(text.trim().to_string());
                }
                let avg = times.iter().sum::<f64>() / times.len() as f64;
                println!("{model:4} | {label:42} | {avg:.2} s average | {texts:?}");
            }
        }
    }

    /// The app's own sequence: the first sentence finds the language, the next ones reuse it.
    /// Streams recordings at real speed, as the microphone would, and
    /// compares the wait after the speaker stops: reading everything after the
    /// pause (before) against reading during the pause (now).
    /// NANODIVE_WAVS="a.wav b.wav" cargo test --release live_reading -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live_reading() {
        use std::sync::{Arc, Mutex};
        let models = dirs_models();
        let pause_ms: u32 = std::env::var("NANODIVE_PAUSE").ok().and_then(|p| p.parse().ok()).unwrap_or(850);
        let ctx = Arc::new(WhisperContext::new_with_params(&format!("{models}/ggml-base.bin"), WhisperContextParameters::default()).unwrap());
        let read = |ctx: &WhisperContext, samples: &[f32]| -> String {
            let samples = super::trim(samples);
            if samples.len() < 16000 / 3 {
                return String::new();
            }
            let mut state = ctx.create_state().unwrap();
            let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            p.set_n_threads(super::speech_threads());
            p.set_language(Some("en"));
            p.set_audio_ctx(super::audio_window(samples.len()));
            p.set_no_context(true);
            p.set_single_segment(true);
            p.set_suppress_blank(true);
            p.set_temperature_inc(0.0);
            p.set_print_special(false);
            p.set_print_progress(false);
            p.set_print_realtime(false);
            p.set_print_timestamps(false);
            state.full(p, samples).unwrap();
            (0..state.full_n_segments().unwrap()).map(|i| state.full_get_segment_text_lossy(i).unwrap()).collect::<String>().trim().to_string()
        };
        let _ = read(&ctx, &read_wav(std::env::var("NANODIVE_WAVS").unwrap().split_whitespace().next().unwrap()));
        for path in std::env::var("NANODIVE_WAVS").unwrap().split_whitespace() {
            let mut wav = read_wav(path);
            wav.extend(std::iter::repeat(0.001).take(16000 * 2));
            let slice = 800; // 50 ms
            let mut vad = crate::vad::Vad::with_pause(pause_ms);
            let mut heard: Vec<f32> = Vec::new();
            let mut last_voice: Option<Instant> = None;
            let mut last_draft: Option<Instant> = None;
            let running: Arc<Mutex<Option<Instant>>> = Arc::new(Mutex::new(None));
            let done: Arc<Mutex<Vec<(Instant, Instant, String)>>> = Arc::new(Mutex::new(Vec::new()));
            let mut drafts = 0;
            let mut ended = None;
            let start = Instant::now();
            for (i, chunk) in wav.chunks(slice).enumerate() {
                let due = start + std::time::Duration::from_millis(50 * (i as u64 + 1));
                std::thread::sleep(due.saturating_duration_since(Instant::now()));
                heard.extend_from_slice(chunk);
                let level = chunk.iter().fold(0f32, |m, s| m.max(s.abs()));
                if vad.feed(level, 50) == crate::vad::Heard::Ended {
                    ended = Some(Instant::now());
                    break;
                }
                if !vad.talking() {
                    continue;
                }
                let now = Instant::now();
                if vad.quiet_ms() == 0 {
                    last_voice = Some(now);
                }
                let voice = last_voice.unwrap_or(now) + std::time::Duration::from_millis(150);
                let busy = running.lock().unwrap().is_some();
                let read_since = done.lock().unwrap().iter().any(|(t, _, _)| *t >= voice) || running.lock().unwrap().map_or(false, |t| t >= voice);
                let likely_end = vad.quiet_ms() >= 250 && !read_since;
                let update = vad.quiet_ms() == 0 && vad.speech_ms() >= 400 && last_draft.map_or(true, |t| now - t >= std::time::Duration::from_millis(700));
                if !busy && (likely_end || update) {
                    last_draft = Some(now);
                    drafts += 1;
                    *running.lock().unwrap() = Some(now);
                    let (ctx, snap, running, done) = (ctx.clone(), heard.clone(), running.clone(), done.clone());
                    std::thread::spawn(move || {
                        let text = read(&ctx, &snap);
                        *running.lock().unwrap() = None;
                        done.lock().unwrap().push((now, Instant::now(), text));
                    });
                }
            }
            let ended = ended.expect("the recording never ended");
            let voice = last_voice.unwrap() + std::time::Duration::from_millis(150);
            let (now_wait, now_text) = loop {
                if let Some((_, at, text)) = done.lock().unwrap().iter().rev().find(|(t, _, _)| *t >= voice) {
                    break (at.saturating_duration_since(ended), text.clone());
                }
                if running.lock().unwrap().map_or(true, |t| t < voice) {
                    let t = Instant::now();
                    let text = read(&ctx, &heard);
                    break (t.elapsed() + t.saturating_duration_since(ended), text);
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            };
            while running.lock().unwrap().is_some() {
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            let t = Instant::now();
            let before_text = read(&ctx, &heard);
            let before_wait = t.elapsed();
            let name = path.rsplit('/').next().unwrap();
            println!("{name}: {drafts} live readings | wait after the pause: before {:.2} s, now {:.2} s", before_wait.as_secs_f64(), now_wait.as_secs_f64());
            println!("   before: {before_text:?}\n   now:    {now_text:?}");
        }
    }

    /// Prints what each model hears in each recording.
    /// NANODIVE_WAVS="a.wav b.wav" cargo test --release read_recordings -- --ignored --nocapture
    #[test]
    #[ignore]
    fn read_recordings() {
        let models = dirs_models();
        for model in ["base", "large-v3-turbo-q5_0"] {
            let ctx = WhisperContext::new_with_params(&format!("{models}/ggml-{model}.bin"), WhisperContextParameters::default()).unwrap();
            for path in std::env::var("NANODIVE_WAVS").unwrap().split_whitespace() {
                let samples = read_wav(path);
                let samples = super::trim(&samples);
                if samples.len() < 16000 / 3 {
                    println!("{model}: {} -> (silence)", path.rsplit('/').next().unwrap());
                    continue;
                }
                let mut state = ctx.create_state().unwrap();
                let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
                p.set_n_threads(super::speech_threads());
                p.set_language(Some("en"));
                p.set_no_context(true);
                p.set_single_segment(true);
                p.set_audio_ctx(super::audio_window(samples.len()));
                p.set_suppress_blank(true);
                p.set_temperature_inc(0.0);
                p.set_print_progress(false);
                p.set_print_realtime(false);
                let t = Instant::now();
                state.full(p, samples).unwrap();
                let took = t.elapsed().as_secs_f64();
                let text: String = (0..state.full_n_segments().unwrap()).map(|i| state.full_get_segment_text_lossy(i).unwrap()).collect();
                println!("{model}: {} -> {took:.2} s {:?}", path.rsplit('/').next().unwrap(), text.trim());
            }
        }
        let folder = std::path::PathBuf::from(format!("{models}/parakeet-v3"));
        if folder.join("encoder.int8.onnx").exists() {
            let t = Instant::now();
            let _ = super::parakeet_read(&folder, &[0.0; 16000]);
            println!("parakeet: loading took {:.2} s, once", t.elapsed().as_secs_f64());
            for path in std::env::var("NANODIVE_WAVS").unwrap().split_whitespace() {
                let samples = read_wav(path);
                let samples = super::trim(&samples);
                let t = Instant::now();
                let text = super::parakeet_read(&folder, samples).unwrap();
                println!("parakeet: {} ({:.1} s) -> {:.2} s {:?}", path.rsplit('/').next().unwrap(), samples.len() as f64 / 16000.0, t.elapsed().as_secs_f64(), text.trim());
            }
        }
    }

    #[test]
    #[ignore]
    fn remembered_language() {
        let ctx = WhisperContext::new_with_params(&format!("{}/ggml-base.bin", dirs_models()), WhisperContextParameters::default()).unwrap();
        let wavs: Vec<Vec<f32>> = std::env::var("NANODIVE_WAVS").unwrap().split_whitespace().map(read_wav).map(|s| super::trim(&s).to_vec()).collect();
        let mut known: Option<i32> = None;
        for samples in &wavs {
            let mut state = ctx.create_state().unwrap();
            let mut p = FullParams::new(SamplingStrategy::Greedy { best_of: 1 });
            p.set_n_threads(super::speech_threads());
            let lang = known.and_then(whisper_rs::get_lang_str).unwrap_or("auto");
            p.set_language(Some(lang));
            p.set_audio_ctx(super::audio_window(samples.len()));
            p.set_single_segment(true);
            p.set_temperature_inc(0.0);
            p.set_print_progress(false);
            let t = Instant::now();
            state.full(p, samples).unwrap();
            if known.is_none() { known = state.full_lang_id_from_state().ok(); }
            let text: String = (0..state.full_n_segments().unwrap()).map(|i| state.full_get_segment_text_lossy(i).unwrap()).collect();
            println!("language {lang:5} | {:.2} s | {}", t.elapsed().as_secs_f64(), text.trim());
        }
    }

    fn dirs_models() -> String {
        format!("{}/Library/Application Support/app.nanodive.desktop/models", std::env::var("HOME").unwrap())
    }
}
