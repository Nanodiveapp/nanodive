//! A natural voice for spoken answers: Kokoro, on this computer, in English.
//! Answers in other languages keep the system's own voice, which knows them.
use std::path::{Path, PathBuf};

/// "af_heart", the voice Kokoro's authors rate best.
const SPEAKER: i32 = 3;

/// Whether the text reads as English, the one language this voice speaks well.
pub fn is_english(text: &str) -> bool {
    let letters: Vec<char> = text.chars().filter(|c| c.is_alphabetic()).collect();
    if letters.is_empty() || letters.iter().filter(|c| c.is_ascii()).count() * 100 / letters.len() < 97 {
        return false;
    }
    const COMMON: [&str; 24] = [
        "the", "a", "an", "to", "is", "are", "and", "of", "in", "on", "it", "i", "you", "your", "for", "with", "this", "that", "done", "opened", "here", "not", "was", "has",
    ];
    let words: Vec<String> = text.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(str::to_lowercase).collect();
    words.iter().any(|w| COMMON.contains(&w.as_str()))
}

/// Writes `text` spoken by Kokoro to a WAV file and returns its path.
#[cfg(feature = "fast-voice")]
pub fn render(folder: &Path, text: &str) -> Result<PathBuf, String> {
    use sherpa_onnx::{GenerationConfig, OfflineTts, OfflineTtsConfig, OfflineTtsKokoroModelConfig, OfflineTtsModelConfig};
    struct Loaded(PathBuf, OfflineTts);
    // SAFETY: used under the LOADED lock only, one answer at a time.
    unsafe impl Send for Loaded {}
    static LOADED: std::sync::Mutex<Option<Loaded>> = std::sync::Mutex::new(None);
    let mut slot = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_none_or(|l| l.0 != folder) {
        let file = |name: &str| Some(folder.join(name).to_string_lossy().to_string());
        let config = OfflineTtsConfig {
            model: OfflineTtsModelConfig {
                kokoro: OfflineTtsKokoroModelConfig {
                    model: file("model.int8.onnx"),
                    voices: file("voices.bin"),
                    tokens: file("tokens.txt"),
                    lexicon: file("lexicon-us-en.txt"),
                    length_scale: 1.0,
                    ..Default::default()
                },
                num_threads: 2,
                ..Default::default()
            },
            ..Default::default()
        };
        let tts = OfflineTts::create(&config).ok_or("Couldn't load the Kokoro voice. Remove it and download it again in Settings.")?;
        *slot = Some(Loaded(folder.to_path_buf(), tts));
    }
    let tts = &slot.as_ref().unwrap().1;
    let config = GenerationConfig { sid: SPEAKER, speed: 1.05, ..Default::default() };
    let audio = tts.generate_with_config(text, &config, None::<fn(&[f32], f32) -> bool>).ok_or("The voice could not read that.")?;
    let out = std::env::temp_dir().join(format!("nanodive-answer-{}.wav", std::process::id()));
    if !audio.save(&out.to_string_lossy()) {
        return Err("Couldn't save the spoken answer.".into());
    }
    Ok(out)
}

#[cfg(not(feature = "fast-voice"))]
pub fn render(_: &Path, _: &str) -> Result<PathBuf, String> {
    Err("This build has no Kokoro voice.".into())
}

/// A program that plays a WAV file and can be stopped by ending it.
pub fn player(file: &Path) -> std::process::Command {
    use std::process::Command;
    if cfg!(target_os = "macos") {
        let mut c = Command::new("afplay");
        c.arg(file);
        c
    } else if cfg!(target_os = "windows") {
        // The path goes in through the environment, so nothing in it is read as a command.
        let mut c = Command::new("powershell");
        c.args(["-NoProfile", "-Command", "(New-Object System.Media.SoundPlayer $env:NANODIVE_WAV).PlaySync()"]);
        c.env("NANODIVE_WAV", file);
        c
    } else {
        let mut c = Command::new("paplay");
        c.arg(file);
        c
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn english_is_told_apart() {
        assert!(is_english("Opened the first result, Skyscanner."));
        assert!(is_english("Done."));
        assert!(!is_english("J'ai ouvert le premier résultat."));
        assert!(!is_english("تم فتح النتيجة الأولى"));
        assert!(!is_english("Abierto el primer resultado"));
    }
}
