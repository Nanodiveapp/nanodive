//! Parakeet v3 speech recognition, entirely optional: neither the model nor
//! the engine that runs it is part of the app. Both are downloaded when
//! someone picks Parakeet in Settings, and removed with it.
//!
//! The engine is sherpa-onnx's own build of its C library, from its GitHub
//! release. It is code that will run, so the archive must match the checksum
//! written here before anything in it is used.
use std::ffi::{c_char, c_void, CStr, CString};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

const VERSION: &str = "2.0.4";

/// The engine's archive for this system: name, size in bytes and SHA-256.
const ARCHIVE: Option<(&str, u64, &str)> = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
    Some(("osx-arm64-shared-no-tts-lib", 9_360_453, "2862e2cbd00c5a94e1a939b48f56b9d15f3a7361535e63deb92937d1928539b5"))
} else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
    Some(("osx-x64-shared-no-tts-lib", 10_712_221, "103ce1db60b4e30a4b2c52a9c852f8fb3c3376ebe808eff69f6063cd2bc377a4"))
} else if cfg!(all(target_os = "windows", target_arch = "x86_64")) {
    Some(("win-x64-shared-MT-Release-no-tts-lib", 8_477_986, "cb82aa455d4058ab68b64ba0db79f35aabc407c93b679608116555ea1b6a18ae"))
} else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
    Some(("linux-x64-shared-no-tts-lib", 10_496_079, "dcf27991f0c4becbc631087df6bb7459ebd9a87cbf7d92d5fbd4c77a7ba61293"))
} else {
    None
};

/// The two libraries, in the order they are loaded: the second needs the first.
const LIBRARIES: [&str; 2] = if cfg!(target_os = "macos") {
    ["libonnxruntime.dylib", "libsherpa-onnx-c-api.dylib"]
} else if cfg!(target_os = "windows") {
    ["onnxruntime.dll", "sherpa-onnx-c-api.dll"]
} else {
    ["libonnxruntime.so", "libsherpa-onnx-c-api.so"]
};

/// Whether there is an engine for this kind of computer.
pub fn available() -> bool {
    ARCHIVE.is_some()
}

/// Where the engine lives inside the model's folder. The version is in the
/// name, so a newer Nanodive never loads an engine it was not written for.
fn engine_dir(folder: &Path) -> PathBuf {
    folder.join(format!("engine-{VERSION}"))
}

pub fn engine_installed(folder: &Path) -> bool {
    LIBRARIES.iter().all(|name| engine_dir(folder).join(name).exists())
}

/// The engine's download address and size.
pub fn engine_source() -> Option<(String, u64)> {
    ARCHIVE.map(|(name, size, _)| (format!("https://github.com/k2-fsa/sherpa-onnx/releases/download/v{VERSION}/sherpa-onnx-v{VERSION}-{name}.tar.bz2"), size))
}

/// Checks a downloaded engine archive and unpacks the two libraries from it.
pub fn install_engine(archive: &[u8], folder: &Path) -> Result<(), String> {
    use sha2::{Digest, Sha256};
    let (_, _, expected) = ARCHIVE.ok_or("Parakeet is not available for this kind of computer.")?;
    let found: String = Sha256::digest(archive).iter().map(|b| format!("{b:02x}")).collect();
    if found != expected {
        return Err("The downloaded engine is not the one expected, so it was not used. Try again.".into());
    }
    // Unpacked beside its final place and moved in whole, so a half-unpacked engine is never loaded.
    let (target, part) = (engine_dir(folder), folder.join("engine.part"));
    let _ = std::fs::remove_dir_all(&part);
    std::fs::create_dir_all(&part).map_err(|e| e.to_string())?;
    let mut tar = tar::Archive::new(bzip2::read::BzDecoder::new(archive));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        // Only these files are taken, by name: nothing in the archive decides where it lands.
        let name = entry.path().ok().and_then(|p| p.file_name().map(|n| n.to_string_lossy().to_string())).unwrap_or_default();
        if LIBRARIES.contains(&name.as_str()) && entry.header().entry_type().is_file() {
            let mut out = std::fs::File::create(part.join(&name)).map_err(|e| e.to_string())?;
            std::io::copy(&mut entry, &mut out).map_err(|e| e.to_string())?;
        }
    }
    let _ = std::fs::remove_dir_all(&target);
    std::fs::rename(&part, &target).map_err(|e| e.to_string())?;
    if engine_installed(folder) { Ok(()) } else { Err("The downloaded engine is incomplete.".into()) }
}

/// The start of the engine's settings (SherpaOnnxOfflineRecognizerConfig in
/// its c-api.h, version 2.0.4), up to the last field used here. All that
/// follows is left at zero, which the engine reads as "the default", with
/// room to spare for the part of the structure not spelled out.
#[repr(C)]
struct Settings {
    sample_rate: i32,
    feature_dim: i32,
    encoder: *const c_char,
    decoder: *const c_char,
    joiner: *const c_char,
    paraformer: *const c_char,
    nemo_ctc: *const c_char,
    whisper: [*const c_char; 4],
    whisper_numbers: [i32; 4],
    tdnn: *const c_char,
    tokens: *const c_char,
    num_threads: i32,
    debug: i32,
    provider: *const c_char,
    model_type: *const c_char,
    rest: [u64; 256],
}

type Create = unsafe extern "C" fn(*const Settings) -> *const c_void;
type NewStream = unsafe extern "C" fn(*const c_void) -> *const c_void;
type Accept = unsafe extern "C" fn(*const c_void, i32, *const f32, i32);
type Decode = unsafe extern "C" fn(*const c_void, *const c_void);
type ResultJson = unsafe extern "C" fn(*const c_void) -> *const c_char;
type FreeJson = unsafe extern "C" fn(*const c_char);
type FreeStream = unsafe extern "C" fn(*const c_void);

/// The loaded engine and model.
struct Loaded {
    folder: PathBuf,
    recognizer: *const c_void,
    new_stream: NewStream,
    accept: Accept,
    decode: Decode,
    result: ResultJson,
    free_json: FreeJson,
    free_stream: FreeStream,
}
// SAFETY: only ever used under the LOADED lock.
unsafe impl Send for Loaded {}

static LOADED: Mutex<Option<Loaded>> = Mutex::new(None);

/// Loads the engine and the model, if they are not loaded yet. Takes a few
/// seconds, once; they then stay loaded until Nanodive quits.
pub fn load(folder: &Path, threads: i32) -> Result<(), String> {
    let mut slot = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    if slot.as_ref().is_some_and(|l| l.folder == folder) {
        return Ok(());
    }
    let broken = |e: String| format!("Couldn't load Parakeet ({e}). Remove it and download it again in Settings, under Voice.");
    let text = |name: &str| CString::new(folder.join(name).to_string_lossy().as_bytes()).map_err(|e| e.to_string());
    let (encoder, decoder, joiner, tokens) = (text("encoder.int8.onnx")?, text("decoder.int8.onnx")?, text("joiner.int8.onnx")?, text("tokens.txt")?);
    // SAFETY: the libraries match a known checksum, the functions have the
    // types declared in that version's header, and the libraries are never
    // unloaded, so the functions stay valid.
    unsafe {
        let mut engine = None;
        for name in LIBRARIES {
            let library = libloading::Library::new(engine_dir(folder).join(name)).map_err(|e| broken(e.to_string()))?;
            engine = Some(&*Box::leak(Box::new(library)));
        }
        let engine = engine.ok_or("no engine")?;
        macro_rules! function {
            ($name:literal, $kind:ty) => {
                *engine.get::<$kind>($name).map_err(|e| broken(e.to_string()))?
            };
        }
        let mut settings: Settings = std::mem::zeroed();
        settings.sample_rate = crate::audio::RATE as i32;
        settings.feature_dim = 80;
        settings.encoder = encoder.as_ptr();
        settings.decoder = decoder.as_ptr();
        settings.joiner = joiner.as_ptr();
        settings.tokens = tokens.as_ptr();
        settings.num_threads = threads;
        settings.model_type = c"nemo_transducer".as_ptr();
        let recognizer = function!(b"SherpaOnnxCreateOfflineRecognizer\0", Create)(&settings);
        if recognizer.is_null() {
            return Err(broken("the model was refused".into()));
        }
        *slot = Some(Loaded {
            folder: folder.to_path_buf(),
            recognizer,
            new_stream: function!(b"SherpaOnnxCreateOfflineStream\0", NewStream),
            accept: function!(b"SherpaOnnxAcceptWaveformOffline\0", Accept),
            decode: function!(b"SherpaOnnxDecodeOfflineStream\0", Decode),
            result: function!(b"SherpaOnnxGetOfflineStreamResultAsJson\0", ResultJson),
            free_json: function!(b"SherpaOnnxDestroyOfflineStreamResultJson\0", FreeJson),
            free_stream: function!(b"SherpaOnnxDestroyOfflineStream\0", FreeStream),
        });
    }
    Ok(())
}

/// Reads speech, in whichever of its languages it was spoken.
pub fn read(folder: &Path, samples: &[f32], threads: i32) -> Result<String, String> {
    load(folder, threads)?;
    let slot = LOADED.lock().unwrap_or_else(|e| e.into_inner());
    let l = slot.as_ref().ok_or("Parakeet is not loaded.")?;
    // SAFETY: the recognizer is alive, the stream and the text are freed once
    // each, and `samples` outlives the call that copies it.
    let json = unsafe {
        let stream = (l.new_stream)(l.recognizer);
        if stream.is_null() {
            return Err("Parakeet could not start reading.".into());
        }
        (l.accept)(stream, crate::audio::RATE as i32, samples.as_ptr(), samples.len() as i32);
        (l.decode)(l.recognizer, stream);
        let raw = (l.result)(stream);
        let json = if raw.is_null() { String::new() } else { CStr::from_ptr(raw).to_string_lossy().to_string() };
        if !raw.is_null() {
            (l.free_json)(raw);
        }
        (l.free_stream)(stream);
        json
    };
    let value: serde_json::Value = serde_json::from_str(&json).map_err(|e| e.to_string())?;
    Ok(value["text"].as_str().unwrap_or_default().trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_unexpected_engine_is_refused() {
        let dir = std::env::temp_dir().join(format!("nanodive-engine-{}", std::process::id()));
        assert!(install_engine(b"not the engine", &dir).is_err());
        assert!(!engine_installed(&dir));
        assert!(!dir.exists(), "nothing may be written before the check");
    }

    #[test]
    fn settings_match_the_engine() {
        // Offsets from version 2.0.4 of the engine's header, on 64-bit systems.
        assert_eq!(std::mem::offset_of!(Settings, encoder), 8);
        assert_eq!(std::mem::offset_of!(Settings, tokens), 104);
        assert_eq!(std::mem::offset_of!(Settings, num_threads), 112);
        assert_eq!(std::mem::offset_of!(Settings, model_type), 128);
    }

    /// The whole path on any system: download, check, unpack and load the real engine.
    /// cargo test real_engine -- --ignored
    #[test]
    #[ignore]
    fn real_engine_loads() {
        let (url, size) = engine_source().unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let bytes = rt.block_on(async { reqwest::get(url).await.unwrap().bytes().await.unwrap() });
        assert_eq!(bytes.len() as u64, size);
        let dir = std::env::temp_dir().join(format!("nanodive-real-engine-{}", std::process::id()));
        install_engine(&bytes, &dir).unwrap();
        // With no model files the engine itself answers "refused": it loaded and ran.
        let said = load(&dir, 2).unwrap_err();
        assert!(said.contains("the model was refused"), "{said}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
