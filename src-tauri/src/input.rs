//! Mouse and keyboard. Everything here must run on the main thread (macOS).
use enigo::{Axis, Button, Coordinate, Direction, Enigo, Key, Keyboard, Mouse, Settings};
use std::process::Command;

#[derive(Debug, Clone, PartialEq)]
pub enum Act {
    Click { at: Option<(i32, i32)>, button: u8, count: u8 },
    Type { at: Option<(i32, i32)>, text: String },
    Keys(String),
    Scroll { at: Option<(i32, i32)>, dy: i32 },
    /// Moves the pointer without clicking, to hover.
    Move { at: (i32, i32) },
    /// Presses at one point, moves to another, and releases.
    Drag { from: (i32, i32), to: (i32, i32) },
}

fn enigo() -> Result<Enigo, String> {
    Enigo::new(&Settings::default()).map_err(|e| {
        format!("Can't control the mouse and keyboard ({e}). Check the Accessibility permission.")
    })
}

fn named_key(name: &str) -> Option<Key> {
    Some(match name {
        "cmd" | "command" | "meta" | "super" | "win" | "windows" => Key::Meta,
        "ctrl" | "control" => Key::Control,
        "alt" | "option" | "opt" => Key::Alt,
        "shift" => Key::Shift,
        "enter" | "return" => Key::Return,
        "tab" => Key::Tab,
        "esc" | "escape" => Key::Escape,
        "space" | "spacebar" => Key::Space,
        "backspace" => Key::Backspace,
        "delete" | "del" => Key::Delete,
        "up" => Key::UpArrow,
        "down" => Key::DownArrow,
        "left" => Key::LeftArrow,
        "right" => Key::RightArrow,
        "home" => Key::Home,
        "end" => Key::End,
        "pageup" | "pgup" => Key::PageUp,
        "pagedown" | "pgdn" => Key::PageDown,
        "f1" => Key::F1,
        "f2" => Key::F2,
        "f3" => Key::F3,
        "f4" => Key::F4,
        "f5" => Key::F5,
        "f6" => Key::F6,
        "f7" => Key::F7,
        "f8" => Key::F8,
        "f9" => Key::F9,
        "f10" => Key::F10,
        "f11" => Key::F11,
        "f12" => Key::F12,
        _ => {
            let mut chars = name.chars();
            match (chars.next(), chars.next()) {
                (Some(c), None) => Key::Unicode(c),
                _ => return None,
            }
        }
    })
}

/// Where the pointer is now, in the units the system moves it by.
pub fn pointer() -> Option<(i32, i32)> {
    Enigo::new(&Settings::default()).ok()?.location().ok()
}

/// "cmd+shift+t" -> keys in press order. The last one is the key; the rest are held.
pub fn parse_combo(combo: &str) -> Result<Vec<Key>, String> {
    let lower = combo.trim().to_lowercase();
    // A lone "+" or a trailing "++" means the plus key itself.
    let parts: Vec<&str> = if lower == "+" {
        vec!["+"]
    } else if let Some(head) = lower.strip_suffix("++") {
        head.split('+').chain(std::iter::once("+")).collect()
    } else {
        lower.split('+').collect()
    };
    let keys: Option<Vec<Key>> = parts.iter().map(|p| named_key(p.trim())).collect();
    match keys {
        Some(k) if !k.is_empty() => Ok(k),
        _ => Err(format!("Unknown key combination: {combo}")),
    }
}

/// When Nanodive itself last pressed Escape, in milliseconds since the Unix epoch.
static OWN_ESCAPE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

fn now_ms() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as u64).unwrap_or(0)
}

/// Whether the person is holding the Escape key down right now. Nanodive's
/// own presses of Escape do not count.
pub fn escape_down() -> bool {
    if now_ms().saturating_sub(OWN_ESCAPE.load(std::sync::atomic::Ordering::Relaxed)) < 400 {
        return false;
    }
    #[cfg(target_os = "macos")]
    {
        #[link(name = "CoreGraphics", kind = "framework")]
        extern "C" {
            fn CGEventSourceKeyState(state: i32, key: u16) -> bool;
        }
        // 0: every keyboard of this login session. 53: Escape.
        unsafe { CGEventSourceKeyState(0, 53) }
    }
    #[cfg(target_os = "windows")]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetAsyncKeyState(key: i32) -> i16;
        }
        // 0x1B: Escape. The high bit means "down now".
        unsafe { (GetAsyncKeyState(0x1B) as u16 & 0x8000) != 0 }
    }
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        false
    }
}

pub fn perform(act: &Act) -> Result<(), String> {
    if let Act::Keys(combo) = act {
        if combo.to_lowercase().contains("esc") {
            OWN_ESCAPE.store(now_ms(), std::sync::atomic::Ordering::Relaxed);
        }
    }
    let mut e = enigo()?;
    let err = |x: enigo::InputError| x.to_string();
    let go = |e: &mut Enigo, at: &Option<(i32, i32)>| -> Result<(), String> {
        if let Some((x, y)) = at {
            e.move_mouse(*x, *y, Coordinate::Abs).map_err(|x| x.to_string())?;
            std::thread::sleep(std::time::Duration::from_millis(40));
        }
        Ok(())
    };
    match act {
        Act::Click { at, button, count } => {
            go(&mut e, at)?;
            let b = if *button == 2 { Button::Right } else { Button::Left };
            for i in 0..(*count).max(1) {
                if i > 0 {
                    std::thread::sleep(std::time::Duration::from_millis(60));
                }
                e.button(b, Direction::Click).map_err(err)?;
            }
        }
        Act::Type { at, text } => {
            if at.is_some() {
                go(&mut e, at)?;
                e.button(Button::Left, Direction::Click).map_err(err)?;
                std::thread::sleep(std::time::Duration::from_millis(120));
            }
            // One key event per character: apps that read keys one at a time
            // (calculators, terminals, games) only see the first character of
            // a longer event. Long text goes in one piece to stay fast.
            if text.chars().count() <= 400 {
                let mut buf = [0u8; 4];
                for ch in text.chars() {
                    e.text(ch.encode_utf8(&mut buf)).map_err(err)?;
                    std::thread::sleep(std::time::Duration::from_millis(6));
                }
            } else {
                e.text(text).map_err(err)?;
            }
        }
        Act::Keys(combo) => {
            let keys = parse_combo(combo)?;
            let (last, held) = keys.split_last().unwrap();
            for k in held {
                e.key(*k, Direction::Press).map_err(err)?;
            }
            let result = e.key(*last, Direction::Click).map_err(err);
            for k in held.iter().rev() {
                let _ = e.key(*k, Direction::Release);
            }
            result?;
        }
        Act::Scroll { at, dy } => {
            go(&mut e, at)?;
            e.scroll(*dy, Axis::Vertical).map_err(err)?;
        }
        Act::Move { at } => go(&mut e, &Some(*at))?,
        Act::Drag { from, to } => {
            go(&mut e, &Some(*from))?;
            e.button(Button::Left, Direction::Press).map_err(err)?;
            // Apps only notice a drag that passes through points on the way.
            let steps = 12;
            let moved = (1..=steps).try_for_each(|i| {
                let x = from.0 + (to.0 - from.0) * i / steps;
                let y = from.1 + (to.1 - from.1) * i / steps;
                std::thread::sleep(std::time::Duration::from_millis(18));
                e.move_mouse(x, y, Coordinate::Abs).map_err(|x| x.to_string())
            });
            std::thread::sleep(std::time::Duration::from_millis(60));
            let released = e.button(Button::Left, Direction::Release).map_err(err);
            moved?;
            released?;
        }
    }
    Ok(())
}

fn looks_like_url(s: &str) -> bool {
    let s = s.trim();
    !s.contains(' ') && (s.starts_with("http://") || s.starts_with("https://") || (s.contains('.') && !s.ends_with('.')))
}

/// Opens an application by name, or a web address in the default browser.
pub fn open(target: &str) -> Result<(), String> {
    let target = target.trim();
    if target.is_empty() || target.starts_with('-') {
        return Err("Nothing to open.".into());
    }
    let url = looks_like_url(target).then(|| {
        if target.contains("://") { target.to_string() } else { format!("https://{target}") }
    });
    if let Some(u) = &url {
        if !(u.starts_with("http://") || u.starts_with("https://")) {
            return Err("Only http and https addresses can be opened.".into());
        }
    }
    let status = if cfg!(target_os = "macos") {
        match &url {
            Some(u) => Command::new("open").arg(u).status(),
            None => Command::new("open").args(["-a", target]).status(),
        }
    } else if cfg!(target_os = "windows") {
        // `start` goes through cmd, so refuse anything cmd would interpret.
        let arg = url.as_deref().unwrap_or(target);
        if arg.chars().any(|c| "&|<>^\"%!()".contains(c)) {
            return Err("That name has characters that can't be opened safely.".into());
        }
        Command::new("cmd").args(["/C", "start", "", arg]).status()
    } else {
        match &url {
            Some(u) => Command::new("xdg-open").arg(u).status(),
            None => Command::new("gtk-launch").arg(target.to_lowercase().replace(' ', "-")).status(),
        }
    };
    match status {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err(format!("Couldn't open \"{target}\".")),
        Err(e) => Err(format!("Couldn't open \"{target}\": {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combos() {
        assert_eq!(parse_combo("cmd+shift+t").unwrap(), vec![Key::Meta, Key::Shift, Key::Unicode('t')]);
        assert_eq!(parse_combo("Enter").unwrap(), vec![Key::Return]);
        assert_eq!(parse_combo("ctrl++").unwrap(), vec![Key::Control, Key::Unicode('+')]);
        assert!(parse_combo("cmd+banana").is_err());
    }

    #[test]
    fn urls() {
        assert!(looks_like_url("github.com"));
        assert!(looks_like_url("https://nanodive.app/x"));
        assert!(!looks_like_url("Visual Studio Code"));
        assert!(!looks_like_url("Safari"));
    }
}
