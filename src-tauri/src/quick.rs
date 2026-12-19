//! Instant commands: short phrases that run without calling a model.
use crate::agent::Action;

const MOD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

fn keys(combo: String) -> Action {
    Action { action: "key".into(), keys: combo, ..Default::default() }
}

fn scroll(dy: f64) -> Action {
    Action { action: "scroll".into(), dy, ..Default::default() }
}

pub fn parse(input: &str) -> Option<Action> {
    let mut text = input.trim().trim_end_matches(['.', '!']).trim();
    if text.get(..7).is_some_and(|p| p.eq_ignore_ascii_case("please ")) {
        text = text[7..].trim();
    }
    let lower_owned = text.to_lowercase();
    let lower = lower_owned.as_str();

    let fixed = match lower {
        "scroll down" | "page down" => Some(scroll(5.0)),
        "scroll up" | "page up" => Some(scroll(-5.0)),
        "scroll down a lot" | "scroll way down" => Some(scroll(15.0)),
        "scroll up a lot" | "scroll way up" => Some(scroll(-15.0)),
        "click" | "click here" => Some(Action { action: "click".into(), ..Default::default() }),
        "double click" => Some(Action { action: "double_click".into(), ..Default::default() }),
        "right click" => Some(Action { action: "right_click".into(), ..Default::default() }),
        "new tab" => Some(keys(format!("{MOD}+t"))),
        "close tab" => Some(keys(format!("{MOD}+w"))),
        "next tab" => Some(keys("ctrl+tab".into())),
        "previous tab" | "last tab" => Some(keys("ctrl+shift+tab".into())),
        "copy" => Some(keys(format!("{MOD}+c"))),
        "paste" => Some(keys(format!("{MOD}+v"))),
        "cut" => Some(keys(format!("{MOD}+x"))),
        "undo" => Some(keys(format!("{MOD}+z"))),
        "redo" => Some(keys(format!("{MOD}+shift+z"))),
        "select all" => Some(keys(format!("{MOD}+a"))),
        "save" => Some(keys(format!("{MOD}+s"))),
        "refresh" | "reload" => Some(keys(format!("{MOD}+r"))),
        "zoom in" => Some(keys(format!("{MOD}++"))),
        "zoom out" => Some(keys(format!("{MOD}+-"))),
        "enter" | "press enter" => Some(keys("enter".into())),
        _ => None,
    };
    if fixed.is_some() {
        return fixed;
    }

    if let Some(rest) = lower.strip_prefix("press ") {
        let combo = rest.replace(" plus ", "+").replace(' ', "+");
        return crate::input::parse_combo(&combo).ok().map(|_| keys(combo));
    }
    if lower.starts_with("type ") {
        let typed = text.get(5..)?;
        return Some(Action { action: "type".into(), text: typed.to_string(), ..Default::default() });
    }
    if lower.starts_with("open ") {
        let target = text.get(5..)?.trim();
        // "open Safari" is instant; "open Safari and find flights" needs the model.
        let simple = target.split_whitespace().count() <= 3
            && ![" and ", " then ", " to ", ","].iter().any(|w| lower.contains(w));
        if simple && !target.is_empty() {
            return Some(Action { action: "open".into(), app: target.to_string(), ..Default::default() });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_phrases() {
        assert_eq!(parse("Scroll down.").unwrap().dy, 5.0);
        assert_eq!(parse("please new tab").unwrap().keys, format!("{MOD}+t"));
        assert_eq!(parse("click").unwrap().action, "click");
    }

    #[test]
    fn press_type_open() {
        assert_eq!(parse("press cmd shift t").unwrap().keys, "cmd+shift+t");
        assert!(parse("press the big red button").is_none());
        assert_eq!(parse("Type Hello World").unwrap().text, "Hello World");
        assert_eq!(parse("open Visual Studio Code").unwrap().app, "Visual Studio Code");
        assert!(parse("open Safari and search for flights").is_none());
    }

    #[test]
    fn everything_else_goes_to_the_model() {
        assert!(parse("book me a table for two").is_none());
    }
}
