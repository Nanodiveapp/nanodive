//! Notes that Nanodive reads before every request, kept as plain Markdown
//! files the user can open and edit:
//!
//!   user.md          who the user is: name, email, how they like things done
//!   instructions.md  how Nanodive itself should behave
//!   memory.md        things worth keeping that came up along the way
//!   history.md       what was asked and how it ended (written by Nanodive)
//!
//! They live in a `memory` folder next to the settings file. Whatever is in
//! them is sent to the model with each request, so they are for things the
//! user is happy to share with their model provider.
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// (file name without .md, title, what it is for, starting text)
pub const NOTES: [(&str, &str, &str, &str); 4] = [
    ("user", "About you", "Who you are and how you like things done. Nanodive uses it to fill in forms and to make choices the way you would.", "# About me\n\n- Name: \n- Email: \n- City and country: \n- Language I prefer: \n\n## How I like things done\n\n- \n"),
    ("instructions", "How Nanodive should behave", "Standing instructions: its manner, what to always or never do.", "# Instructions for Nanodive\n\n- Be quick and do not explain more than needed.\n- \n"),
    ("memory", "What Nanodive remembers", "Things worth keeping that came up while working. Nanodive adds to this when you tell it something lasting; edit or delete anything.", "# Memory\n\n"),
    ("history", "History", "What you asked and how it ended. Written by Nanodive, newest last.", "# History\n\n"),
];

const PER_NOTE: usize = 1800;
const HISTORY_LINES: usize = 300;

pub fn folder(settings_file: &Path) -> PathBuf {
    settings_file.parent().unwrap_or(Path::new(".")).join("memory")
}

fn known(id: &str) -> Option<&'static (&'static str, &'static str, &'static str, &'static str)> {
    NOTES.iter().find(|n| n.0 == id)
}

/// The text of a note, or its starting text if it has never been written.
pub fn read(dir: &Path, id: &str) -> String {
    let Some(note) = known(id) else { return String::new() };
    fs::read_to_string(dir.join(format!("{id}.md"))).unwrap_or_else(|_| note.3.to_string())
}

pub fn write(dir: &Path, id: &str, text: &str) -> Result<(), String> {
    known(id).ok_or("No such note.")?;
    if text.len() > 200_000 {
        return Err("That note is too long.".into());
    }
    fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    fs::write(dir.join(format!("{id}.md")), text).map_err(|e| e.to_string())
}

/// Adds one line to memory.md.
pub fn remember(dir: &Path, fact: &str) -> Result<(), String> {
    let fact: String = fact.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect();
    if fact.is_empty() {
        return Err("Nothing to remember.".into());
    }
    let mut text = read(dir, "memory");
    if text.lines().any(|l| l.trim_start_matches("- ").trim() == fact) {
        return Ok(());
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(&format!("- {fact}\n"));
    write(dir, "memory", &text)
}

/// Year, month, day, hour and minute (UTC) of a moment given in seconds since 1970.
fn civil(secs: u64) -> (i64, u32, u32, u32, u32) {
    let days = (secs / 86_400) as i64;
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let month = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day, ((secs % 86_400) / 3_600) as u32, ((secs % 3_600) / 60) as u32)
}

/// Adds a request and its outcome to history.md, keeping the file to a sensible length.
pub fn log(dir: &Path, asked: &str, ended: &str) {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    let (y, mo, d, h, mi) = civil(now);
    let one_line = |s: &str, max: usize| s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(max).collect::<String>();
    let line = format!("- {y}-{mo:02}-{d:02} {h:02}:{mi:02} UTC: \"{}\" -> {}", one_line(asked, 200), one_line(ended, 200));
    let text = read(dir, "history");
    let mut lines: Vec<&str> = text.lines().collect();
    lines.push(&line);
    if lines.len() > HISTORY_LINES {
        let entries: Vec<&str> = lines.iter().copied().filter(|l| l.starts_with("- ")).collect();
        let kept = &entries[entries.len().saturating_sub(HISTORY_LINES - 20)..];
        let _ = write(dir, "history", &format!("# History\n\n{}\n", kept.join("\n")));
    } else {
        let _ = write(dir, "history", &format!("{}\n", lines.join("\n")));
    }
}

/// The last few requests from history.md, for a fresh start.
pub fn recent_history(dir: &Path, count: usize) -> Vec<String> {
    let text = read(dir, "history");
    let entries: Vec<&str> = text.lines().filter(|l| l.starts_with("- ")).collect();
    entries[entries.len().saturating_sub(count)..].iter().map(|l| l.to_string()).collect()
}

/// A note with only its headings and unfilled lines ("- Name:") has nothing to say.
fn has_content(text: &str) -> bool {
    text.lines().any(|line| {
        let line = line.trim().trim_start_matches(['-', '*', ' ']);
        if line.is_empty() || line.starts_with('#') {
            return false;
        }
        // "Name: Sam" says something; "Name:" is a blank still to fill in.
        !line.ends_with(':')
    })
}

/// What goes in front of every request: the notes that have something in them.
pub fn for_prompt(dir: &Path) -> String {
    let mut out = String::new();
    for (id, title) in [("user", "About the user"), ("instructions", "The user's standing instructions for you"), ("memory", "What you have been told to remember")] {
        let text = read(dir, id);
        if !has_content(&text) {
            continue;
        }
        // The end of a long note is the newest part.
        let chars: Vec<char> = text.trim().chars().collect();
        let tail: String = chars[chars.len().saturating_sub(PER_NOTE)..].iter().collect();
        out.push_str(&format!("{title}:\n{tail}\n\n"));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let mut bytes = [0u8; 8];
        getrandom::getrandom(&mut bytes).unwrap();
        let dir = std::env::temp_dir().join(format!("nanodive-test-{}", bytes.iter().map(|b| format!("{b:02x}")).collect::<String>()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn empty_notes_say_nothing() {
        let dir = temp();
        let fresh = for_prompt(&dir);
        assert!(!fresh.contains("About the user") && !fresh.contains("remember"), "unfilled notes are left out: {fresh}");
        assert!(fresh.contains("Be quick"), "the starting instruction is real content");
        write(&dir, "user", "# About me\n\n- Name: Sam Lee\n- Email: \n").unwrap();
        let prompt = for_prompt(&dir);
        assert!(prompt.contains("About the user") && prompt.contains("Sam Lee"), "{prompt}");
        assert!(write(&dir, "../evil", "x").is_err(), "only the known notes can be written");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn remembering_and_history() {
        let dir = temp();
        remember(&dir, "  prefers   dark mode ").unwrap();
        remember(&dir, "prefers dark mode").unwrap();
        assert_eq!(read(&dir, "memory").matches("prefers dark mode").count(), 1, "the same fact is kept once");
        assert!(for_prompt(&dir).contains("prefers dark mode"));
        log(&dir, "go to google", "Done.");
        log(&dir, "search for cats", "Done.");
        let recent = recent_history(&dir, 1);
        assert!(recent[0].contains("search for cats") && recent[0].contains("UTC"), "{recent:?}");
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn dates() {
        assert_eq!(civil(0), (1970, 1, 1, 0, 0));
        assert_eq!(civil(1_797_769_072), (2026, 12, 20, 12, 17));
        assert_eq!(civil(951_782_400), (2000, 2, 29, 0, 0));
    }
}
