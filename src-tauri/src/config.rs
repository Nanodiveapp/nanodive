//! Settings, stored as one JSON file in the app config directory.
use serde::{Deserialize, Serialize};
use std::{collections::HashMap, fs, path::Path};

#[derive(Clone, Serialize, Deserialize, Default)]
#[serde(default)]
pub struct ProviderCfg {
    pub api_key: String,
    pub base_url: String,
    pub model: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct SttCfg {
    /// "local" (Whisper on this machine), "api" (a provider's transcription endpoint) or "off".
    pub mode: String,
    pub local_model: String,
    pub api_provider: String,
    pub api_model: String,
    /// "auto" or a language code such as "en", "ar", "fr".
    pub language: String,
    /// Name of the microphone to use; empty means the system default.
    pub mic: String,
    /// Keep the microphone open after each request and take the next one
    /// as soon as it is spoken.
    pub hands_free: bool,
    /// Listen all the time and act when addressed by name ("Hey Nanodive").
    /// Only with speech recognition on this computer.
    pub wake: bool,
    /// How the microphone is used: "click" (press to talk), "always" (keep
    /// listening, everything heard is a request) or "wake" (keep listening,
    /// act when addressed by a phrase the user chose).
    pub listen: String,
    /// The phrases that address Nanodive, separated by commas. Any language.
    pub wake_phrases: String,
    /// How long a pause ends a request, in milliseconds.
    pub pause_ms: u32,
    /// After a request, for how many seconds the next one needs no wake phrase.
    pub follow_seconds: u32,
}

impl Default for SttCfg {
    fn default() -> Self {
        Self {
            mode: "local".into(),
            local_model: "base".into(),
            api_provider: "openai".into(),
            api_model: "whisper-1".into(),
            language: "auto".into(),
            mic: String::new(),
            hands_free: false,
            wake: false,
            listen: String::new(),
            wake_phrases: "hey nanodive, nanodive".into(),
            pause_ms: 850,
            follow_seconds: 25,
        }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct RemoteCfg {
    pub enabled: bool,
    pub server: String,
    pub device_id: String,
    pub token: String,
    /// Sign-in for Nanodive Cloud, which mobile control runs through.
    pub account_token: String,
    pub email: String,
    pub plan: String,
}

pub const PRODUCTION_SERVER: &str = "https://nanodive.app";
/// The address early development builds saved as their default.
const OLD_DEV_SERVER: &str = "http://localhost:8787";

impl RemoteCfg {
    /// The server to use: NANODIVE_SERVER when set (for working on Nanodive
    /// Cloud locally), otherwise the saved one.
    pub fn server(&self) -> String {
        std::env::var("NANODIVE_SERVER").ok().filter(|s| !s.trim().is_empty()).unwrap_or_else(|| self.server.clone())
    }
}

impl Default for RemoteCfg {
    fn default() -> Self {
        Self {
            enabled: false,
            server: PRODUCTION_SERVER.into(),
            device_id: String::new(),
            token: String::new(),
            account_token: String::new(),
            email: String::new(),
            plan: String::new(),
        }
    }
}

/// Global shortcuts, written like "Alt+Space" or "Ctrl+Alt+KeyV". Empty turns one off.
#[derive(Clone, Serialize, Deserialize, PartialEq)]
#[serde(default)]
pub struct Hotkeys {
    /// Show or hide the bar.
    pub toggle: String,
    /// Start listening; press again to stop and run.
    pub voice: String,
    /// Stop the running task.
    pub stop: String,
}

impl Default for Hotkeys {
    fn default() -> Self {
        // Alt+Space is free on macOS but opens the window menu on Windows.
        if cfg!(target_os = "macos") {
            Self { toggle: "Alt+Space".into(), voice: "Alt+Shift+Space".into(), stop: "Alt+Escape".into() }
        } else {
            Self { toggle: "Ctrl+Alt+Space".into(), voice: "Ctrl+Alt+KeyV".into(), stop: "Ctrl+Alt+Escape".into() }
        }
    }
}

/// How Nanodive looks on screen.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct UiCfg {
    /// How many requests have been completed, to time the one hint about the phone.
    pub tasks_done: u32,
    /// The hint about controlling the computer from a phone has been shown.
    pub phone_tip_seen: bool,
    /// Diameter of the round button, in points.
    pub orb_size: f64,
    /// Accent colour of the bar and button, as #rrggbb.
    pub accent: String,
    /// Keep the bar off screen and work with shortcuts only.
    pub hide_bubble: bool,
    /// The marker that shows where Nanodive is about to act: "ring", "arrow", "dot" or "none".
    pub pointer_style: String,
    pub pointer_color: String,
    pub pointer_size: f64,
    /// List every step under the bar instead of one quiet status line.
    pub show_steps: bool,
    /// Read the final answer aloud with the system voice.
    pub speak: bool,
}

impl Default for UiCfg {
    fn default() -> Self {
        Self {
            tasks_done: 0,
            phone_tip_seen: false,
            orb_size: 54.0,
            accent: "#38bdf8".into(),
            hide_bubble: false,
            pointer_style: "ring".into(),
            pointer_color: "#38bdf8".into(),
            pointer_size: 40.0,
            show_steps: false,
            speak: false,
        }
    }
}

/// Where the bar sits and how it looks; remembered between launches.
#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct BubbleCfg {
    pub x: Option<f64>,
    pub y: Option<f64>,
    pub width: f64,
    /// Collapsed to just the round button.
    pub mini: bool,
}

impl Default for BubbleCfg {
    fn default() -> Self {
        Self { x: None, y: None, width: 460.0, mini: false }
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    /// Id of the selected provider; empty until the user picks one.
    pub provider: String,
    pub providers: HashMap<String, ProviderCfg>,
    pub stt: SttCfg,
    pub remote: RemoteCfg,
    /// How much the model may think before each step: "off", "low" or "high".
    pub thinking: String,
    /// Exa key for looking things up on the web without the browser. Empty: not used.
    pub exa_key: String,
    pub max_steps: u32,
    /// Show what would happen without clicking or typing.
    pub dry_run: bool,
    /// Count down, with a way to cancel, before an action that sends,
    /// deletes, pays or enters a secret.
    pub confirm_risky: bool,
    /// Read the front app's controls and press them directly, so the pointer
    /// does not move (macOS).
    pub background: bool,
    /// Hold the task while the user is moving the mouse.
    pub pause_on_input: bool,
    /// Ask GitHub for a newer version at start and every few hours.
    pub auto_update_check: bool,
    /// Read the notes in the memory folder before every request.
    pub memory: bool,
    /// Let Nanodive add lasting facts to memory.md by itself.
    pub memory_learn: bool,
    /// Keep requests that worked and do them again the same way, with no model call.
    pub replay: bool,
    /// Let screenshots and recordings include the bar (for demos). Off by
    /// default so the model and remote viewers see the screen without it.
    pub show_in_capture: bool,
    pub hotkeys: Hotkeys,
    pub bubble: BubbleCfg,
    pub ui: UiCfg,
    /// The first-run setup has been finished or skipped.
    pub onboarded: bool,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            provider: String::new(),
            providers: HashMap::new(),
            stt: SttCfg::default(),
            remote: RemoteCfg::default(),
            thinking: "low".into(),
            exa_key: String::new(),
            max_steps: 15,
            dry_run: false,
            confirm_risky: true,
            pause_on_input: true,
            auto_update_check: true,
            memory: true,
            memory_learn: true,
            replay: true,
            background: cfg!(target_os = "macos"),
            show_in_capture: false,
            hotkeys: Hotkeys::default(),
            bubble: BubbleCfg::default(),
            ui: UiCfg::default(),
            onboarded: false,
        }
    }
}

pub fn random_hex(bytes: usize) -> String {
    let mut buf = vec![0u8; bytes];
    getrandom::getrandom(&mut buf).expect("OS random source");
    buf.iter().map(|b| format!("{b:02x}")).collect()
}

impl Config {
    pub fn load(path: &Path) -> Self {
        let mut cfg: Config = fs::read_to_string(path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        cfg.normalize();
        cfg
    }

    /// Fills in the values that must never be empty.
    pub fn normalize(&mut self) {
        // Settings saved by early builds point at a development server on this
        // computer. Move them to the real service; the sign-in from that
        // server is not valid on the real one, so it is dropped.
        if self.remote.server.trim_end_matches('/') == OLD_DEV_SERVER {
            self.remote.server = PRODUCTION_SERVER.into();
            self.remote.account_token.clear();
            self.remote.email.clear();
            self.remote.plan.clear();
            self.remote.enabled = false;
        }
        // Settings saved by an earlier version used two switches for this.
        if !matches!(self.stt.listen.as_str(), "click" | "always" | "wake") {
            self.stt.listen = if self.stt.wake { "wake" } else if self.stt.hands_free { "always" } else { "click" }.into();
        }
        self.stt.pause_ms = self.stt.pause_ms.clamp(400, 3000);
        self.stt.follow_seconds = self.stt.follow_seconds.clamp(0, 300);
        if self.remote.device_id.len() < 16 {
            self.remote.device_id = random_hex(16);
        }
        if self.remote.token.len() < 32 {
            self.remote.token = random_hex(24);
        }
        self.max_steps = self.max_steps.clamp(1, 60);
        self.bubble.width = self.bubble.width.clamp(340.0, 900.0);
        self.ui.orb_size = self.ui.orb_size.clamp(36.0, 96.0);
        self.ui.pointer_size = self.ui.pointer_size.clamp(16.0, 96.0);
        // Colours end up in CSS, so only plain hex values are kept.
        for colour in [&mut self.ui.accent, &mut self.ui.pointer_color] {
            let ok = colour.len() == 7 && colour.starts_with('#') && colour[1..].chars().all(|c| c.is_ascii_hexdigit());
            if !ok {
                *colour = "#38bdf8".into();
            }
        }
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(dir) = path.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        fs::write(path, text).map_err(|e| e.to_string())?;
        // The file holds API keys: readable by the owner only.
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_development_server_moves_to_the_real_one() {
        let mut cfg = Config::default();
        cfg.remote.server = "http://localhost:8787/".into();
        cfg.remote.account_token = "a".repeat(64);
        cfg.remote.enabled = true;
        cfg.normalize();
        assert_eq!(cfg.remote.server, PRODUCTION_SERVER);
        assert!(cfg.remote.account_token.is_empty() && !cfg.remote.enabled, "a sign-in from the old server is dropped");
        let mut custom = Config::default();
        custom.remote.server = "http://localhost:9000".into();
        custom.normalize();
        assert_eq!(custom.remote.server, "http://localhost:9000", "any other address is left alone");
        assert_eq!(Config::default().remote.server, PRODUCTION_SERVER);
    }
}
