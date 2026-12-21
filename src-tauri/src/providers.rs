//! Model providers. Two wire formats cover everything: OpenAI-compatible
//! chat completions and the Anthropic Messages API. Each is a thin HTTP call.
use crate::config::{Config, ProviderCfg};
use reqwest::Client;
use serde::Serialize;
use serde_json::{json, Value};

#[derive(Serialize, Clone, Copy)]
pub struct Spec {
    pub id: &'static str,
    pub name: &'static str,
    /// "openai", "anthropic", or "cli" (a signed-in command-line program).
    pub kind: &'static str,
    pub base_url: &'static str,
    pub needs_key: bool,
    pub local: bool,
    pub key_url: &'static str,
    pub default_model: &'static str,
    pub color: &'static str,
}

const fn spec(
    id: &'static str,
    name: &'static str,
    kind: &'static str,
    base_url: &'static str,
    needs_key: bool,
    local: bool,
    key_url: &'static str,
    default_model: &'static str,
    color: &'static str,
) -> Spec {
    Spec { id, name, kind, base_url, needs_key, local, key_url, default_model, color }
}

/// Models are read live from each provider, so only Anthropic has a default here.
pub const SPECS: &[Spec] = &[
    // On this computer.
    spec("ollama", "Ollama", "openai", "http://localhost:11434/v1", false, true, "https://ollama.com/download", "", "#ffffff"),
    spec("lmstudio", "LM Studio", "openai", "http://localhost:1234/v1", false, true, "https://lmstudio.ai", "", "#4f46e5"),
    // A plan the user already pays for, through its command-line program.
    spec("codex", "Codex CLI", "cli", "", false, false, "", "", "#10a37f"),
    spec("claude", "Claude Code", "cli", "", false, false, "", "", "#d97757"),
    // Cloud APIs.
    spec("openai", "OpenAI", "openai", "https://api.openai.com/v1", true, false, "https://platform.openai.com/api-keys", "", "#10a37f"),
    spec("anthropic", "Anthropic", "anthropic", "https://api.anthropic.com/v1", true, false, "https://platform.claude.com/settings/keys", "claude-opus-5-5", "#d97757"),
    spec("gemini", "Google Gemini", "openai", "https://generativelanguage.googleapis.com/v1beta/openai", true, false, "https://aistudio.google.com/apikey", "", "#4285f4"),
    spec("openrouter", "OpenRouter", "openai", "https://openrouter.ai/api/v1", true, false, "https://openrouter.ai/keys", "", "#6467f2"),
    spec("groq", "Groq", "openai", "https://api.groq.com/openai/v1", true, false, "https://console.groq.com/keys", "", "#f55036"),
    spec("deepseek", "DeepSeek", "openai", "https://api.deepseek.com/v1", true, false, "https://platform.deepseek.com/api_keys", "", "#4d6bfe"),
    spec("mistral", "Mistral", "openai", "https://api.mistral.ai/v1", true, false, "https://console.mistral.ai/api-keys", "", "#fa520f"),
    spec("xai", "xAI", "openai", "https://api.x.ai/v1", true, false, "https://console.x.ai", "", "#111111"),
    spec("together", "Together AI", "openai", "https://api.together.ai/v1", true, false, "https://api.together.ai/settings/api-keys", "", "#0f6fff"),
    spec("fireworks", "Fireworks AI", "openai", "https://api.fireworks.ai/inference/v1", true, false, "https://fireworks.ai/account/api-keys", "", "#6b2fe0"),
    spec("cerebras", "Cerebras", "openai", "https://api.cerebras.ai/v1", true, false, "https://cloud.cerebras.ai", "", "#f05a28"),
    spec("zai", "Z.ai (GLM)", "openai", "https://api.z.ai/api/paas/v4", true, false, "https://z.ai/manage-apikey/apikey-list", "", "#2d6bff"),
    spec("moonshot", "Moonshot (Kimi)", "openai", "https://api.moonshot.ai/v1", true, false, "https://platform.moonshot.ai/console/api-keys", "", "#16191e"),
    spec("qwen", "Qwen (Alibaba)", "openai", "https://dashscope-intl.aliyuncs.com/compatible-mode/v1", true, false, "https://bailian.console.alibabacloud.com", "", "#615ced"),
    spec("huggingface", "Hugging Face", "openai", "https://router.huggingface.co/v1", true, false, "https://huggingface.co/settings/tokens", "", "#ffd21e"),
    spec("litellm", "LiteLLM proxy", "openai", "http://localhost:4000", false, false, "", "", "#0ea5a4"),
    spec("custom", "Custom (OpenAI-compatible)", "openai", "", false, false, "", "", "#64748b"),
];

pub fn find(id: &str) -> Option<&'static Spec> {
    SPECS.iter().find(|s| s.id == id)
}

/// A provider with its saved settings merged over the defaults.
#[derive(Clone)]
pub struct Resolved {
    /// How much the model may think before it answers: "off", "low" or "high".
    pub thinking: String,
    pub spec: &'static Spec,
    pub base: String,
    pub key: String,
    pub model: String,
}

pub fn resolve(cfg: &Config, id: &str) -> Result<Resolved, String> {
    let spec = find(id).ok_or("Pick a model provider in Settings first.")?;
    let saved = cfg.providers.get(id).cloned().unwrap_or_default();
    resolve_with(spec, &saved).map(|r| Resolved { thinking: cfg.thinking.clone(), ..r })
}

pub fn resolve_with(spec: &'static Spec, saved: &ProviderCfg) -> Result<Resolved, String> {
    let base = if saved.base_url.trim().is_empty() { spec.base_url } else { saved.base_url.trim() };
    let base = base.trim_end_matches('/').to_string();
    if base.is_empty() && spec.kind != "cli" {
        return Err(format!("{}: set a base URL in Settings.", spec.name));
    }
    if spec.needs_key && saved.api_key.trim().is_empty() {
        return Err(format!("{}: add an API key in Settings.", spec.name));
    }
    let model = if saved.model.trim().is_empty() { spec.default_model } else { saved.model.trim() };
    Ok(Resolved { thinking: "low".into(), spec, base, key: saved.api_key.trim().to_string(), model: model.to_string() })
}

fn api_error(status: reqwest::StatusCode, body: &str) -> String {
    let msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            let e = &v["error"];
            e["message"].as_str().or(e.as_str()).map(str::to_string)
        })
        .unwrap_or_else(|| body.chars().take(300).collect());
    format!("{status}: {msg}")
}

fn connect_error(r: &Resolved, e: reqwest::Error) -> String {
    if e.is_connect() && r.spec.local {
        format!("Can't reach {} at {}. Is it running?", r.spec.name, r.base)
    } else if e.is_timeout() {
        format!("{} took too long to answer.", r.spec.name)
    } else {
        format!("{}: {e}", r.spec.name)
    }
}

fn anthropic_headers(req: reqwest::RequestBuilder, key: &str) -> reqwest::RequestBuilder {
    req.header("x-api-key", key).header("anthropic-version", "2023-06-01")
}

pub async fn list_models(http: &Client, r: &Resolved) -> Result<Vec<String>, String> {
    if r.spec.kind == "cli" {
        // These programs choose their own default model.
        return Ok(Vec::new());
    }
    let req = if r.spec.kind == "anthropic" {
        anthropic_headers(http.get(format!("{}/models?limit=1000", r.base)), &r.key)
    } else {
        let req = http.get(format!("{}/models", r.base));
        if r.key.is_empty() { req } else { req.bearer_auth(&r.key) }
    };
    let res = req.send().await.map_err(|e| connect_error(r, e))?;
    let status = res.status();
    let body = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(api_error(status, &body));
    }
    let v: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
    let mut ids: Vec<String> = v["data"]
        .as_array()
        .map(|a| a.iter().filter_map(|m| m["id"].as_str()).map(|s| s.trim_start_matches("models/").to_string()).collect())
        .unwrap_or_default();
    ids.sort();
    Ok(ids)
}

/// One request, one text reply. `jpeg_b64` is an optional screenshot.
pub async fn chat(http: &Client, r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Result<String, String> {
    if r.spec.kind == "cli" {
        use base64::Engine;
        let jpeg = jpeg_b64.and_then(|b| base64::engine::general_purpose::STANDARD.decode(b).ok());
        return crate::cli::chat(r.spec.id, &r.base, &r.model, system, user, jpeg.as_deref()).await;
    }
    if r.model.is_empty() {
        return Err(format!("{}: choose a model in Settings.", r.spec.name));
    }
    if r.spec.kind == "anthropic" {
        chat_anthropic(http, r, system, user, jpeg_b64).await
    } else {
        chat_openai(http, r, system, user, jpeg_b64).await
    }
}

/// Like `chat`, but `on_text` sees the reply grow as the model writes it, so
/// actions can start before the reply is finished. Returns the whole reply.
/// Providers that cannot stream answer in one piece, which works the same.
pub async fn chat_stream(
    http: &Client,
    r: &Resolved,
    system: &str,
    user: &str,
    jpeg_b64: Option<&str>,
    mut on_text: impl FnMut(&str) + Send,
) -> Result<String, String> {
    if r.spec.kind == "cli" || r.model.is_empty() {
        let text = chat(http, r, system, user, jpeg_b64).await?;
        on_text(&text);
        return Ok(text);
    }
    let anthropic = r.spec.kind == "anthropic";
    let mut body = if anthropic { anthropic_body(r, system, user, jpeg_b64) } else { openai_body(r, system, user, jpeg_b64) };
    body["stream"] = json!(true);
    let mut res = match send_fitting(http, r, &body).await {
        Ok(res) => res,
        // This model cannot stream: ask for the reply in one piece.
        Err(e) if e.contains("stream") => {
            let text = chat(http, r, system, user, jpeg_b64).await?;
            on_text(&text);
            return Ok(text);
        }
        Err(e) => return Err(e),
    };
    let status = res.status();
    if !status.is_success() {
        let text = res.text().await.unwrap_or_default();
        return Err(api_error(status, &text));
    }
    // Server-sent events: lines of "data: {json}", cut anywhere by the network.
    let mut pending = String::new();
    let mut reply = String::new();
    let mut refused = false;
    while let Some(chunk) = res.chunk().await.map_err(|e| connect_error(r, e))? {
        pending.push_str(&String::from_utf8_lossy(&chunk));
        while let Some(end) = pending.find('\n') {
            let line: String = pending.drain(..=end).collect();
            let Some(data) = line.trim().strip_prefix("data:") else { continue };
            let Ok(v) = serde_json::from_str::<Value>(data.trim()) else { continue };
            let piece = if anthropic {
                if v["delta"]["stop_reason"] == "refusal" {
                    refused = true;
                }
                if v["type"] == "error" {
                    return Err(format!("{}: {}", r.spec.name, v["error"]["message"].as_str().unwrap_or("error")));
                }
                v["delta"]["text"].as_str().unwrap_or_default().to_string()
            } else {
                if let Some(e) = v.get("error") {
                    return Err(format!("{}: {}", r.spec.name, e["message"].as_str().unwrap_or("error")));
                }
                match &v["choices"][0]["delta"]["content"] {
                    Value::String(s) => s.clone(),
                    Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect(),
                    _ => String::new(),
                }
            };
            if !piece.is_empty() {
                reply.push_str(&piece);
                on_text(&reply);
            }
        }
    }
    if refused {
        return Err("The model declined this request.".into());
    }
    if reply.trim().is_empty() {
        return Err(format!("{} returned an empty reply.", r.spec.name));
    }
    Ok(reply)
}

/// Which way of asking for this much thinking a model accepted, by provider,
/// model and level, so a refused one is not sent again.
static FITS: std::sync::Mutex<Vec<(String, usize)>> = std::sync::Mutex::new(Vec::new());

/// The ways to ask for this much thinking, best first. Providers name the
/// setting differently, some models cannot stop thinking, and what a model
/// does not know it refuses, so the last way is always to say nothing.
fn thinking_ways(r: &Resolved) -> Vec<Value> {
    let effort = |level: &str| json!({"reasoning_effort": level});
    let mut ways = match (r.spec.kind, r.spec.id, r.thinking.as_str()) {
        ("anthropic", _, "off") => vec![json!({"thinking": {"type": "disabled"}, "output_config": {"effort": "low"}}), json!({"output_config": {"effort": "low"}})],
        ("anthropic", _, "high") => vec![json!({"output_config": {"effort": "high"}})],
        ("anthropic", _, _) => vec![json!({"output_config": {"effort": "low"}})],
        (_, "openrouter", "off") => vec![json!({"reasoning": {"enabled": false}}), json!({"reasoning": {"effort": "minimal"}}), json!({"reasoning": {"effort": "low"}})],
        (_, "openrouter", "high") => vec![json!({"reasoning": {"effort": "high"}})],
        (_, "openrouter", _) => vec![json!({"reasoning": {"effort": "low"}})],
        (_, "qwen", "off") => vec![json!({"enable_thinking": false})],
        (_, "deepseek" | "zai" | "moonshot", "off") => vec![json!({"thinking": {"type": "disabled"}})],
        (_, _, "off") => vec![effort("none"), effort("minimal"), effort("low")],
        (_, _, "high") => vec![effort("high")],
        // A model on this computer is left as its owner set it up.
        _ if r.spec.local => vec![],
        _ => vec![effort("low")],
    };
    ways.push(json!({}));
    ways
}

/// Sends `body` with the first way of asking for thinking that the model
/// accepts. A refusal about something else is returned as it is.
async fn send_fitting(http: &Client, r: &Resolved, body: &Value) -> Result<reqwest::Response, String> {
    let ways = thinking_ways(r);
    let key = format!("{}|{}|{}", r.spec.id, r.model, r.thinking);
    let known = FITS.lock().unwrap().iter().find(|(k, _)| *k == key).map(|(_, i)| *i);
    let mut refused = String::new();
    for (i, way) in ways.iter().enumerate().skip(known.unwrap_or(0)) {
        let mut body = body.clone();
        for (name, value) in way.as_object().into_iter().flatten() {
            body[name.as_str()] = value.clone();
        }
        let req = if r.spec.kind == "anthropic" {
            anthropic_headers(http.post(format!("{}/messages", r.base)), &r.key)
        } else {
            let req = http.post(format!("{}/chat/completions", r.base));
            if r.key.is_empty() { req } else { req.bearer_auth(&r.key) }
        };
        let res = req.json(&body).send().await.map_err(|e| connect_error(r, e))?;
        if res.status().as_u16() != 400 {
            if known.is_none() && res.status().is_success() {
                FITS.lock().unwrap().push((key, i));
            }
            return Ok(res);
        }
        // Keep the first refusal: it is about the request as it was meant.
        let text = res.text().await.unwrap_or_default();
        if refused.is_empty() {
            refused = text;
        }
    }
    Err(api_error(reqwest::StatusCode::BAD_REQUEST, &refused))
}

fn openai_body(r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Value {
    let user_content = match jpeg_b64 {
        Some(b) => json!([
            {"type": "text", "text": user},
            {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{b}")}}
        ]),
        None => json!(user),
    };
    json!({
        "model": r.model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user_content}
        ]
    })
}

fn anthropic_body(r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Value {
    let mut content = Vec::new();
    if let Some(b) = jpeg_b64 {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b}}));
    }
    content.push(json!({"type": "text", "text": user}));
    // Thinking shares max_tokens with the reply, so leave room.
    json!({
        "model": r.model,
        "max_tokens": 8000,
        "system": system,
        "messages": [{"role": "user", "content": content}]
    })
}

async fn chat_openai(http: &Client, r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Result<String, String> {
    let res = send_fitting(http, r, &openai_body(r, system, user, jpeg_b64)).await?;
    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(api_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let content = &v["choices"][0]["message"]["content"];
    let out = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => parts.iter().filter_map(|p| p["text"].as_str()).collect::<Vec<_>>().join(""),
        _ => String::new(),
    };
    if out.trim().is_empty() {
        return Err(format!("{} returned an empty reply.", r.spec.name));
    }
    Ok(out)
}

async fn chat_anthropic(http: &Client, r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Result<String, String> {
    let res = send_fitting(http, r, &anthropic_body(r, system, user, jpeg_b64)).await?;
    let status = res.status();
    let text = res.text().await.map_err(|e| e.to_string())?;
    if !status.is_success() {
        return Err(api_error(status, &text));
    }
    let v: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    if v["stop_reason"] == "refusal" {
        return Err("The model declined this request.".into());
    }
    let out: String = v["content"]
        .as_array()
        .map(|blocks| blocks.iter().filter(|b| b["type"] == "text").filter_map(|b| b["text"].as_str()).collect::<Vec<_>>().join(""))
        .unwrap_or_default();
    if out.trim().is_empty() {
        return Err("Anthropic returned an empty reply.".into());
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with(id: &str, thinking: &str) -> Resolved {
        Resolved { thinking: thinking.into(), ..resolve_with(find(id).unwrap(), &ProviderCfg { api_key: "k".into(), model: "m".into(), base_url: "http://localhost:1/v1".into() }).unwrap() }
    }

    #[test]
    fn every_level_ends_by_asking_for_nothing() {
        for spec in SPECS.iter().filter(|s| s.kind != "cli") {
            for level in ["off", "low", "high", "something else"] {
                assert_eq!(thinking_ways(&with(spec.id, level)).last(), Some(&json!({})), "{} {level}", spec.id);
            }
        }
    }

    #[test]
    fn thinking_is_asked_for_in_each_providers_own_words() {
        assert_eq!(thinking_ways(&with("openrouter", "off"))[0], json!({"reasoning": {"enabled": false}}));
        assert_eq!(thinking_ways(&with("openai", "off"))[0], json!({"reasoning_effort": "none"}));
        assert_eq!(thinking_ways(&with("qwen", "off"))[0], json!({"enable_thinking": false}));
        assert_eq!(thinking_ways(&with("anthropic", "off"))[0]["thinking"]["type"], "disabled");
        // A local model is left alone unless the setting says otherwise.
        assert_eq!(thinking_ways(&with("ollama", "low")), vec![json!({})]);
    }

    /// A model that refuses the first ways still answers, and is asked the
    /// right way at once the next time.
    #[test]
    fn a_refused_way_is_not_sent_twice() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let log = seen.clone();
        std::thread::spawn(move || {
            for stream in server.incoming() {
                let mut stream = stream.unwrap();
                let (mut data, mut buf) = (Vec::new(), [0u8; 4096]);
                loop {
                    let n = stream.read(&mut buf).unwrap();
                    data.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&data).to_string();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len: usize = head.lines().find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap())).unwrap();
                        if body.len() >= len {
                            let v: Value = serde_json::from_str(body).unwrap();
                            let effort = v["reasoning_effort"].as_str().unwrap_or("(nothing)").to_string();
                            let (status, reply) = if effort == "low" { ("200 OK", r#"{"choices":[{"message":{"content":"ok"}}]}"#) } else { ("400 Bad Request", r#"{"error":{"message":"unknown level"}}"#) };
                            log.lock().unwrap().push(effort);
                            write!(stream, "HTTP/1.1 {status}\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}", reply.len()).unwrap();
                            break;
                        }
                    }
                }
            }
        });
        let r = Resolved { base: format!("http://127.0.0.1:{port}"), ..with("custom", "off") };
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        let http = Client::new();
        for _ in 0..2 {
            assert_eq!(rt.block_on(chat(&http, &r, "s", "u", None)).unwrap(), "ok");
        }
        assert_eq!(*seen.lock().unwrap(), ["none", "minimal", "low", "low"]);
    }
}
