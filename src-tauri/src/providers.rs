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
    pub spec: &'static Spec,
    pub base: String,
    pub key: String,
    pub model: String,
}

pub fn resolve(cfg: &Config, id: &str) -> Result<Resolved, String> {
    let spec = find(id).ok_or("Pick a model provider in Settings first.")?;
    let saved = cfg.providers.get(id).cloned().unwrap_or_default();
    resolve_with(spec, &saved)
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
    Ok(Resolved { spec, base, key: saved.api_key.trim().to_string(), model: model.to_string() })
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
    let hint_key = format!("{}|{}", r.spec.id, r.model);
    let send = |body: &Value| {
        if anthropic {
            anthropic_headers(http.post(format!("{}/messages", r.base)), &r.key).json(body)
        } else {
            let req = http.post(format!("{}/chat/completions", r.base)).json(body);
            if r.key.is_empty() { req } else { req.bearer_auth(&r.key) }
        }
    };
    let mut res = send(&body).send().await.map_err(|e| connect_error(r, e))?;
    if res.status().as_u16() == 400 {
        let text = res.text().await.unwrap_or_default();
        // The low-effort hint, or streaming itself, is not known to this model.
        if text.contains("stream") {
            let text = chat(http, r, system, user, jpeg_b64).await?;
            on_text(&text);
            return Ok(text);
        }
        if anthropic {
            body.as_object_mut().unwrap().remove("output_config");
        } else {
            NO_HINT.lock().unwrap().push(hint_key);
            let map = body.as_object_mut().unwrap();
            map.remove("reasoning");
            map.remove("reasoning_effort");
        }
        res = send(&body).send().await.map_err(|e| connect_error(r, e))?;
    }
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

/// Models that refused the low-effort hint, by provider and model.
static NO_HINT: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn openai_body(r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Value {
    let user_content = match jpeg_b64 {
        Some(b) => json!([
            {"type": "text", "text": user},
            {"type": "image_url", "image_url": {"url": format!("data:image/jpeg;base64,{b}")}}
        ]),
        None => json!(user),
    };
    let mut body = json!({
        "model": r.model,
        "messages": [
            {"role": "system", "content": system},
            {"role": "user", "content": user_content}
        ]
    });
    // Picking one action needs little deliberation, and long "thinking" is
    // what makes a step slow. Ask for the least the model offers. Providers
    // that do not know the setting refuse it, so it is dropped for that model
    // from then on.
    let hint_key = format!("{}|{}", r.spec.id, r.model);
    if !r.spec.local && !NO_HINT.lock().unwrap().contains(&hint_key) {
        if r.spec.id == "openrouter" {
            body["reasoning"] = json!({"effort": "low"});
        } else {
            body["reasoning_effort"] = json!("low");
        }
    }
    body
}

fn anthropic_body(r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Value {
    let mut content = Vec::new();
    if let Some(b) = jpeg_b64 {
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": b}}));
    }
    content.push(json!({"type": "text", "text": user}));
    // Thinking is on by default on current models and shares max_tokens with the
    // reply, so leave room. Low effort keeps each step quick; models that do not
    // know the field reject it, and the request is then sent again without it.
    json!({
        "model": r.model,
        "max_tokens": 8000,
        "system": system,
        "messages": [{"role": "user", "content": content}],
        "output_config": {"effort": "low"}
    })
}

/// Sends a request and reads the whole answer.
trait AwaitSend {
    async fn await_send(self, r: &Resolved) -> Result<(reqwest::StatusCode, String), String>;
}
impl AwaitSend for reqwest::RequestBuilder {
    async fn await_send(self, r: &Resolved) -> Result<(reqwest::StatusCode, String), String> {
        let res = self.send().await.map_err(|e| connect_error(r, e))?;
        let status = res.status();
        Ok((status, res.text().await.map_err(|e| e.to_string())?))
    }
}

async fn chat_openai(http: &Client, r: &Resolved, system: &str, user: &str, jpeg_b64: Option<&str>) -> Result<String, String> {
    let mut body = openai_body(r, system, user, jpeg_b64);
    let hint_key = format!("{}|{}", r.spec.id, r.model);
    let hinted = body.get("reasoning").is_some() || body.get("reasoning_effort").is_some();
    let send = |body: &Value| {
        let req = http.post(format!("{}/chat/completions", r.base)).json(body);
        if r.key.is_empty() { req } else { req.bearer_auth(&r.key) }
    };
    let mut res = send(&body).await_send(r).await?;
    if hinted && res.0.as_u16() == 400 {
        NO_HINT.lock().unwrap().push(hint_key);
        if let Some(map) = body.as_object_mut() {
            map.remove("reasoning");
            map.remove("reasoning_effort");
        }
        res = send(&body).await_send(r).await?;
    }
    let (status, text) = res;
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
    let mut body = anthropic_body(r, system, user, jpeg_b64);
    let mut retried = false;
    loop {
        let res = anthropic_headers(http.post(format!("{}/messages", r.base)), &r.key)
            .json(&body)
            .send()
            .await
            .map_err(|e| connect_error(r, e))?;
        let status = res.status();
        let text = res.text().await.map_err(|e| e.to_string())?;
        if status.as_u16() == 400 && !retried && (text.contains("effort") || text.contains("output_config")) {
            body.as_object_mut().unwrap().remove("output_config");
            retried = true;
            continue;
        }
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
        return Ok(out);
    }
}
