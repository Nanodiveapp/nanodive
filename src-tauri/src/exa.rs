//! Looking things up on the web with Exa, without touching the screen: one
//! call returns the best pages and the passages that matter, where a browser
//! would take a search, a page load and some reading. Only used when the user
//! has added an Exa key; the search words are all that is sent.
use serde_json::{json, Value};

const SEARCH: &str = "https://api.exa.ai/search";
/// Pages returned per look-up: enough to answer from, few enough to read quickly.
const RESULTS: usize = 5;
/// How much of the found text the model is given, in characters.
const BUDGET: usize = 3500;

/// Searches the web and gives back the top pages, with extracts, as text for the model.
pub async fn look_up(http: &reqwest::Client, key: &str, query: &str) -> Result<String, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("lookup needs text: what to search for".into());
    }
    if key.trim().is_empty() {
        return Err("no Exa key: look this up in the browser instead".into());
    }
    let body = json!({
        "query": query,
        "type": "auto",
        "numResults": RESULTS,
        "contents": { "highlights": { "maxCharacters": 600 } }
    });
    let res = http
        .post(SEARCH)
        .header("x-api-key", key.trim())
        .timeout(std::time::Duration::from_secs(20))
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Exa could not be reached: {e}"))?;
    let status = res.status().as_u16();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if status != 200 {
        return Err(problem(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| format!("Exa sent something unreadable: {e}"))?;
    Ok(describe(&v))
}

/// What went wrong, in words the user can act on.
fn problem(status: u16, body: &str) -> String {
    let said = serde_json::from_str::<Value>(body).ok().and_then(|v| v["error"].as_str().map(str::to_string)).unwrap_or_default();
    let what = match status {
        401 => "the Exa key was refused; check it in Settings, under Model".to_string(),
        402 => "the Exa account has no credits left".to_string(),
        429 => "Exa is limiting requests for now; try again in a moment".to_string(),
        503 => "Exa is busy; try again in a moment".to_string(),
        _ => format!("Exa answered {status}"),
    };
    if said.is_empty() { what } else { format!("{what} ({})", said.chars().take(160).collect::<String>()) }
}

/// The results as a short numbered list: title, address, date and extracts.
fn describe(v: &Value) -> String {
    let results = v["results"].as_array().cloned().unwrap_or_default();
    if results.is_empty() {
        return "nothing found".into();
    }
    let mut out = String::new();
    for (i, r) in results.iter().enumerate() {
        let title = r["title"].as_str().unwrap_or("(no title)").trim();
        let url = r["url"].as_str().unwrap_or_default();
        let date = r["publishedDate"].as_str().map(|d| format!(" ({})", d.chars().take(10).collect::<String>())).unwrap_or_default();
        let mut entry = format!("{}. {title} - {url}{date}\n", i + 1);
        let extracts: Vec<String> = match &r["highlights"] {
            Value::Array(h) => h.iter().filter_map(|x| x.as_str()).map(|x| x.split_whitespace().collect::<Vec<_>>().join(" ")).collect(),
            _ => r["text"].as_str().map(|t| vec![t.split_whitespace().collect::<Vec<_>>().join(" ")]).unwrap_or_default(),
        };
        for e in extracts {
            entry.push_str(&format!("   \"{e}\"\n"));
        }
        if out.len() + entry.len() > BUDGET {
            let room = BUDGET.saturating_sub(out.len());
            out.extend(entry.chars().take(room));
            out.push_str("…\n");
            break;
        }
        out.push_str(&entry);
    }
    out.trim_end().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_become_a_short_list() {
        let v = json!({"results": [
            {"title": "Weather in Paris", "url": "https://w.example/paris", "publishedDate": "2026-12-25T08:00:00.000Z", "highlights": ["Light rain,\n 9 °C."]},
            {"title": "Paris forecast", "url": "https://f.example", "text": "Cloudy  all day"}
        ]});
        assert_eq!(
            describe(&v),
            "1. Weather in Paris - https://w.example/paris (2026-12-25)\n   \"Light rain, 9 °C.\"\n2. Paris forecast - https://f.example\n   \"Cloudy all day\""
        );
        assert_eq!(describe(&json!({"results": []})), "nothing found");
    }

    #[test]
    fn a_long_answer_is_cut_to_the_budget() {
        let long = "word ".repeat(400);
        let v = json!({"results": (0..5).map(|i| json!({"title": format!("Page {i}"), "url": "https://x.example", "highlights": [long.clone()]})).collect::<Vec<_>>()});
        let text = describe(&v);
        assert!(text.chars().count() <= BUDGET + 2, "{}", text.len());
        assert!(text.starts_with("1. Page 0"));
    }

    #[test]
    fn problems_say_what_to_do() {
        assert!(problem(401, r#"{"requestId":"r","error":"Invalid API key","tag":"INVALID_API_KEY"}"#).contains("check it in Settings"));
        assert!(problem(402, "").contains("no credits"));
        assert_eq!(problem(500, "oops"), "Exa answered 500");
    }

    /// Against the real service with the key in the user's settings.
    /// cargo test real_exa -- --ignored --nocapture
    #[test]
    #[ignore]
    fn real_exa() {
        let home = std::env::var("HOME").unwrap();
        let cfg: crate::config::Config = serde_json::from_str(&std::fs::read_to_string(format!("{home}/Library/Application Support/app.nanodive.desktop/config.json")).unwrap()).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let start = std::time::Instant::now();
        let found = rt.block_on(look_up(&reqwest::Client::new(), &cfg.exa_key, "Tauri 2 release notes")).unwrap();
        println!("{} ms\n{found}", start.elapsed().as_millis());
    }
}
