//! Instant commands: short phrases that run without calling a model.
use crate::agent::Action;

const MOD: &str = if cfg!(target_os = "macos") { "cmd" } else { "ctrl" };

fn keys(combo: String) -> Action {
    Action { action: "key".into(), keys: combo, ..Default::default() }
}

fn scroll(dy: f64) -> Action {
    Action { action: "scroll".into(), dy, ..Default::default() }
}

/// Without knowing what is on screen.
#[cfg(test)]
pub fn parse(input: &str) -> Option<Action> {
    parse_in(input, None)
}

/// `page` is the address of the page in front, when there is one. It decides
/// where "search for ..." goes: someone on Bing means Bing.
pub fn parse_in(input: &str, page: Option<&str>) -> Option<Action> {
    let mut text = input.trim().trim_end_matches(['.', '!', '?']).trim();
    // Spoken requests start with filler: "ok now", "and then", "please".
    loop {
        let before = text;
        for filler in ["please ", "now ", "then ", "and ", "ok ", "okay ", "next ", "so ", "can you ", "could you "] {
            if text.len() > filler.len() && text.is_char_boundary(filler.len()) && text[..filler.len()].eq_ignore_ascii_case(filler) {
                text = text[filler.len()..].trim_start_matches([',', ' ']);
            }
        }
        if text == before {
            break;
        }
    }
    // A spoken address arrives as words: "bing dot com" is bing.com.
    let spoken = {
        let mut out = text.to_string();
        for tld in ["com", "org", "net", "io", "ai", "app", "dev", "co", "uk", "fr", "de", "ma"] {
            for sep in [format!(" dot {tld}"), format!(" Dot {tld}"), format!(" dot {}", tld.to_uppercase())] {
                out = out.replace(&sep, &format!(".{tld}"));
            }
        }
        out
    };
    let text = spoken.as_str();
    // Speech recognition sometimes runs "open bing.com" together as "openbing.com".
    let glued = ["open", "goto"].iter().find_map(|verb| {
        let rest = text.get(verb.len()..).filter(|_| text.len() > verb.len() && text[..verb.len()].eq_ignore_ascii_case(verb))?;
        (!rest.starts_with(' ') && rest.contains('.') && !rest.contains(' ')).then(|| format!("open {rest}"))
    });
    let text = glued.as_deref().unwrap_or(text);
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
    // "go to google", "go to github.com": straight to the site.
    for prefix in ["go to ", "open ", "visit ", "take me to "] {
        if let Some(rest) = lower.strip_prefix(prefix) {
            if let Some(url) = site(rest.trim().trim_start_matches("the ").trim_end_matches(" website").trim_end_matches(".com website")) {
                return Some(Action { action: "open".into(), app: url, ..Default::default() });
            }
        }
    }
    // "search for red shoes", "google red shoes", "search youtube for lo-fi".
    if let Some((engine, query)) = search(lower, text, page) {
        return Some(Action { action: "open".into(), app: format!("{engine}{}", encode(&query)), ..Default::default() });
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

/// The address of a site named in passing, or of anything that looks like a domain.
fn site(name: &str) -> Option<String> {
    let known = match name {
        "google" => "www.google.com",
        "youtube" => "www.youtube.com",
        "gmail" | "my email" | "my mail" => "mail.google.com",
        "github" => "github.com",
        "twitter" | "x" => "x.com",
        "facebook" => "www.facebook.com",
        "instagram" => "www.instagram.com",
        "linkedin" => "www.linkedin.com",
        "reddit" => "www.reddit.com",
        "amazon" => "www.amazon.com",
        "wikipedia" => "www.wikipedia.org",
        "google maps" | "maps" => "maps.google.com",
        "google drive" | "drive" => "drive.google.com",
        "google calendar" | "my calendar" => "calendar.google.com",
        "chatgpt" => "chatgpt.com",
        "claude" => "claude.ai",
        "hacker news" => "news.ycombinator.com",
        "netflix" => "www.netflix.com",
        "whatsapp" => "web.whatsapp.com",
        _ => "",
    };
    if !known.is_empty() {
        return Some(format!("https://{known}"));
    }
    // "example.com", "localhost:3000/signup": one word with a dot or a port, no spaces.
    let plain = name.strip_prefix("https://").or_else(|| name.strip_prefix("http://")).unwrap_or(name);
    let host = plain.split(['/', '?']).next().unwrap_or("");
    let domain = host.contains('.') && host.split('.').all(|p| !p.is_empty()) && host.split('.').last().is_some_and(|tld| tld.len() >= 2 && tld.chars().all(|c| c.is_ascii_alphabetic()));
    let local = host == "localhost" || host.starts_with("localhost:");
    if name.contains(' ') || !(domain || local) || !plain.chars().all(|c| c.is_ascii_alphanumeric() || "-._~:/?#[]@!$&'()*+,;=%".contains(c)) {
        return None;
    }
    Some(if name.starts_with("http") { name.to_string() } else if local { format!("http://{plain}") } else { format!("https://{plain}") })
}

/// Sites whose own search has a plain address. On one of these, "search
/// for ..." searches that site, not the web.
const ENGINES: [(&str, &str); 12] = [
    ("google.", "https://www.google.com/search?q="),
    ("bing.com", "https://www.bing.com/search?q="),
    ("duckduckgo.com", "https://duckduckgo.com/?q="),
    ("youtube.com", "https://www.youtube.com/results?search_query="),
    ("amazon.", "https://www.amazon.com/s?k="),
    ("wikipedia.org", "https://en.wikipedia.org/w/index.php?search="),
    ("github.com", "https://github.com/search?q="),
    ("reddit.com", "https://www.reddit.com/search/?q="),
    ("ebay.", "https://www.ebay.com/sch/i.html?_nkw="),
    ("stackoverflow.com", "https://stackoverflow.com/search?q="),
    ("search.brave.com", "https://search.brave.com/search?q="),
    ("yahoo.com", "https://search.yahoo.com/search?p="),
];

/// The search address of the site a page belongs to, if it is one we know.
fn engine_of(page: &str) -> Option<&'static str> {
    let host = page.split("://").last().unwrap_or(page).split(['/', '?', '#']).next().unwrap_or("").to_lowercase();
    let host = host.strip_prefix("www.").unwrap_or(&host);
    ENGINES.iter().find(|(site, _)| host == *site || host.ends_with(&format!(".{site}")) || (site.ends_with('.') && (host.starts_with(site) || host.contains(&format!(".{site}"))))).map(|(_, url)| *url)
}

/// A search: where, and for what. `text` keeps the user's own capitals.
/// Naming an engine wins; otherwise the page in front decides; with nothing
/// to go on it is a web search.
fn search(lower: &str, text: &str, page: Option<&str>) -> Option<(&'static str, String)> {
    const GOOGLE: &str = "https://www.google.com/search?q=";
    const YOUTUBE: &str = "https://www.youtube.com/results?search_query=";
    const BING: &str = "https://www.bing.com/search?q=";
    // Searching inside the page in front is a job for the model, not a new search.
    if [" on this page", " in this page", " here", " on this site", " in the search"].iter().any(|w| lower.ends_with(w) || lower.contains(&format!("{w} "))) {
        return None;
    }
    let tail = |prefix: &str| lower.strip_prefix(prefix).map(|_| text[prefix.len()..].trim().to_string()).filter(|q| !q.is_empty());
    for (prefix, engine) in [("search youtube for ", YOUTUBE), ("search on youtube for ", YOUTUBE), ("youtube search for ", YOUTUBE), ("search google for ", GOOGLE), ("google for ", GOOGLE), ("google ", GOOGLE), ("search bing for ", BING), ("bing ", BING), ("search the web for ", GOOGLE)] {
        if let Some(q) = tail(prefix) {
            return Some((engine, q));
        }
    }
    for prefix in ["search for ", "look up ", "search "] {
        if let Some(q) = tail(prefix) {
            for (suffix, engine) in [(" on youtube", YOUTUBE), (" in youtube", YOUTUBE), (" on google", GOOGLE), (" in google", GOOGLE), (" on bing", BING), (" in bing", BING)] {
                if q.to_lowercase().ends_with(suffix) {
                    return Some((engine, q[..q.len() - suffix.len()].trim().to_string()));
                }
            }
            return Some((page.and_then(engine_of).unwrap_or(GOOGLE), q));
        }
    }
    None
}

/// Percent-encodes a search query.
fn encode(query: &str) -> String {
    query.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-._~".contains(&b) { (b as char).to_string() } else if b == b' ' { "+".into() } else { format!("%{b:02X}") }).collect()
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

    #[test]
    fn spoken_follow_ups_run_at_once() {
        assert_eq!(parse("go to google").unwrap().app, "https://www.google.com");
        assert_eq!(parse("Ok now go to github.com").unwrap().app, "https://github.com");
        assert_eq!(parse("openbing.com").unwrap().app, "https://bing.com");
        assert_eq!(parse("open Bing dot com").unwrap().app, "https://bing.com");
        assert_eq!(parse("go to example dot org").unwrap().app, "https://example.org");
        assert_eq!(parse("OpenBing.com.").unwrap().app, "https://bing.com");
        assert_eq!(parse("open localhost:8899/register").unwrap().app, "http://localhost:8899/register");
        assert_eq!(parse("now search for Red shoes size 42").unwrap().app, "https://www.google.com/search?q=Red+shoes+size+42");
        assert_eq!(parse("google what's the weather?").unwrap().app, "https://www.google.com/search?q=what%27s+the+weather");
        assert_eq!(parse("search for lo-fi beats on youtube").unwrap().app, "https://www.youtube.com/results?search_query=lo-fi+beats");
        assert_eq!(parse("and then scroll down").unwrap().dy, 5.0);
        // These need eyes on the screen, so they go to the model.
        assert!(parse("search for invoices on this page").is_none());
        assert!(parse("now click on the third result").is_none());
        assert!(parse("go to the settings page").is_none());
        assert!(parse("go to register").is_none());
    }

    #[test]
    fn search_follows_the_page_in_front() {
        let on = |page: &str, said: &str| parse_in(said, Some(page)).map(|a| a.app);
        assert_eq!(on("https://www.bing.com/", "search for best seo tools").unwrap(), "https://www.bing.com/search?q=best+seo+tools");
        assert_eq!(on("https://www.bing.com/search?q=old", "now search for cats").unwrap(), "https://www.bing.com/search?q=cats");
        assert_eq!(on("https://www.youtube.com/watch?v=1", "search for lo-fi").unwrap(), "https://www.youtube.com/results?search_query=lo-fi");
        assert_eq!(on("https://www.amazon.co.uk/", "search for usb cable").unwrap(), "https://www.amazon.com/s?k=usb+cable");
        assert_eq!(on("https://duckduckgo.com/", "search for rust").unwrap(), "https://duckduckgo.com/?q=rust");
        // Naming an engine wins over where you are.
        assert_eq!(on("https://www.bing.com/", "google best seo tools").unwrap(), "https://www.google.com/search?q=best+seo+tools");
        assert_eq!(on("https://www.google.com/", "search for cats on bing").unwrap(), "https://www.bing.com/search?q=cats");
        // A site we do not know, or nothing in front: the web.
        assert_eq!(on("https://example.org/article", "search for cats").unwrap(), "https://www.google.com/search?q=cats");
        assert_eq!(parse("search for cats").unwrap().app, "https://www.google.com/search?q=cats");
        assert!(engine_of("https://notbing.com.evil.example/").is_none());
        assert!(engine_of("https://mybing.com/").is_none());
    }
}

