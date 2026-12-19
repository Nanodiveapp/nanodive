//! Models reached through a command-line program the user has already signed
//! in to (Codex CLI with a ChatGPT plan, Claude Code with a Claude plan).
//! The program only answers; Nanodive does the clicking. The task goes in on
//! standard input, so nothing the user typed is ever part of a command line.
use serde_json::{json, Value};
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::io::AsyncWriteExt;
use tokio::process::Command;

pub fn display_name(kind: &str) -> &'static str {
    if kind == "claude" { "Claude Code" } else { "Codex CLI" }
}

pub fn install_hint(kind: &str) -> String {
    let (package, program) = if kind == "claude" { ("@anthropic-ai/claude-code", "claude") } else { ("@openai/codex", "codex") };
    format!(
        "{} was not found on this computer. Install it with \"npm install -g {package}\", run \"{program}\" once in a terminal to sign in, then try again. If it is installed somewhere unusual, enter its full path.",
        display_name(kind)
    )
}

/// Folders where these programs usually live. Apps started from the Dock or
/// Start menu do not get the PATH a terminal has.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::env::var_os("PATH").map(|p| std::env::split_paths(&p).collect()).unwrap_or_default();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).map(PathBuf::from) {
        for sub in [".local/bin", ".npm-global/bin", ".bun/bin", ".volta/bin", ".claude/local", "AppData/Roaming/npm"] {
            dirs.push(home.join(sub));
        }
        // Node version managers keep one bin folder per version.
        for root in [home.join(".nvm/versions/node"), home.join(".fnm/node-versions")] {
            if let Ok(entries) = std::fs::read_dir(root) {
                for entry in entries.flatten() {
                    dirs.push(entry.path().join("bin"));
                    dirs.push(entry.path().join("installation/bin"));
                }
            }
        }
    }
    for fixed in ["/opt/homebrew/bin", "/usr/local/bin", "/usr/bin"] {
        dirs.push(PathBuf::from(fixed));
    }
    dirs
}

pub fn find(kind: &str, custom: &str) -> Option<PathBuf> {
    let custom = custom.trim();
    if !custom.is_empty() {
        let path = PathBuf::from(custom);
        return path.is_file().then_some(path);
    }
    let program = if kind == "claude" { "claude" } else { "codex" };
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{program}.cmd"), format!("{program}.exe")]
    } else {
        vec![program.to_string()]
    };
    search_dirs().into_iter().flat_map(|dir| names.iter().map(move |n| dir.join(n))).find(|p| p.is_file())
}

fn command(program: &PathBuf) -> Command {
    let mut cmd = Command::new(program);
    // The programs are Node scripts: make sure `node` can be found next to them.
    let mut path = search_dirs();
    if let Some(dir) = program.parent() {
        path.insert(0, dir.to_path_buf());
    }
    if let Ok(joined) = std::env::join_paths(path) {
        cmd.env("PATH", joined);
    }
    cmd.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true);
    cmd
}

/// Only what a model name looks like goes onto a command line.
fn safe_model(model: &str) -> Option<&str> {
    let m = model.trim();
    let ok = !m.is_empty() && m.len() <= 120 && !m.starts_with('-') && m.chars().all(|c| c.is_ascii_alphanumeric() || "._:@/-".contains(c));
    ok.then_some(m)
}

pub async fn version(kind: &str, custom: &str) -> Result<String, String> {
    let program = find(kind, custom).ok_or_else(|| install_hint(kind))?;
    let out = tokio::time::timeout(Duration::from_secs(15), command(&program).arg("--version").stdin(Stdio::null()).output())
        .await
        .map_err(|_| format!("{} did not answer.", display_name(kind)))?
        .map_err(|e| format!("{}: {e}", display_name(kind)))?;
    Ok(format!("{} ({})", String::from_utf8_lossy(&out.stdout).trim(), program.display()))
}

async fn run(mut cmd: Command, input: String, name: &str) -> Result<std::process::Output, String> {
    let mut child = cmd.spawn().map_err(|e| format!("{name} could not be started: {e}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        // A program that exits early closes its input; its error text says why.
        let _ = stdin.write_all(input.as_bytes()).await;
        let _ = stdin.shutdown().await;
    }
    tokio::time::timeout(Duration::from_secs(240), child.wait_with_output())
        .await
        .map_err(|_| format!("{name} took too long to answer."))?
        .map_err(|e| format!("{name}: {e}"))
}

fn failure(name: &str, out: &std::process::Output) -> String {
    let stderr = String::from_utf8_lossy(&out.stderr);
    let last: Vec<&str> = stderr.lines().filter(|l| !l.trim().is_empty()).rev().take(3).collect();
    let detail: String = last.into_iter().rev().collect::<Vec<_>>().join(" ").chars().take(400).collect();
    format!("{name} failed. {detail} If you are not signed in, run it once in a terminal.")
}

pub async fn chat(kind: &str, custom: &str, model: &str, system: &str, user: &str, jpeg: Option<&[u8]>) -> Result<String, String> {
    let name = display_name(kind);
    let program = find(kind, custom).ok_or_else(|| install_hint(kind))?;
    if kind == "claude" {
        claude(&program, model, system, user, jpeg, name).await
    } else {
        codex(&program, model, system, user, jpeg, name).await
    }
}

async fn codex(program: &PathBuf, model: &str, system: &str, user: &str, jpeg: Option<&[u8]>, name: &str) -> Result<String, String> {
    // A private folder for the screenshot and the answer, removed afterwards.
    let dir = std::env::temp_dir().join(format!("nanodive-{}", crate::config::random_hex(8)));
    tokio::fs::create_dir_all(&dir).await.map_err(|e| e.to_string())?;
    let answer = dir.join("answer.txt");
    let mut cmd = command(program);
    cmd.arg("exec");
    if let Some(bytes) = jpeg {
        let shot = dir.join("screen.jpg");
        tokio::fs::write(&shot, bytes).await.map_err(|e| e.to_string())?;
        cmd.arg("-i").arg(&shot);
    }
    // Read-only and ephemeral: it may look, it may not touch anything or keep a session.
    cmd.args(["--skip-git-repo-check", "--ephemeral", "-s", "read-only", "-c", "model_reasoning_effort=low"]);
    if let Some(m) = safe_model(model) {
        cmd.args(["-m", m]);
    }
    cmd.arg("-C").arg(&dir).arg("-o").arg(&answer).arg("-");
    let input = format!("{system}\n\nDo not run commands or read files. Answer from the attached screenshot only.\n\n{user}");
    let result = run(cmd, input, name).await;
    let text = tokio::fs::read_to_string(&answer).await.unwrap_or_default();
    let _ = tokio::fs::remove_dir_all(&dir).await;
    let out = result?;
    if !text.trim().is_empty() {
        return Ok(text);
    }
    Err(failure(name, &out))
}

async fn claude(program: &PathBuf, model: &str, system: &str, user: &str, jpeg: Option<&[u8]>, name: &str) -> Result<String, String> {
    use base64::Engine;
    let mut cmd = command(program);
    cmd.args(["-p", "--input-format", "stream-json", "--output-format", "stream-json", "--verbose", "--no-session-persistence"]);
    // No tools: it only answers. An empty argument does not survive the Windows
    // command line, so the read-only planning mode stands in there.
    if cfg!(windows) {
        cmd.args(["--permission-mode", "plan"]);
    } else {
        cmd.args(["--tools", ""]);
    }
    cmd.args(["--system-prompt", system]);
    if let Some(m) = safe_model(model) {
        cmd.args(["--model", m]);
    }
    let mut content = Vec::new();
    if let Some(bytes) = jpeg {
        let data = base64::engine::general_purpose::STANDARD.encode(bytes);
        content.push(json!({"type": "image", "source": {"type": "base64", "media_type": "image/jpeg", "data": data}}));
    }
    content.push(json!({"type": "text", "text": user}));
    let input = json!({"type": "user", "message": {"role": "user", "content": content}}).to_string() + "\n";
    let out = run(cmd, input, name).await?;
    // The last "result" line holds the answer.
    for line in String::from_utf8_lossy(&out.stdout).lines().rev() {
        let Ok(v) = serde_json::from_str::<Value>(line) else { continue };
        if v["type"] != "result" {
            continue;
        }
        let text = v["result"].as_str().unwrap_or_default().to_string();
        if v["is_error"].as_bool().unwrap_or(false) || text.trim().is_empty() {
            return Err(format!("{name}: {}", if text.is_empty() { "no answer".to_string() } else { text }));
        }
        return Ok(text);
    }
    Err(failure(name, &out))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn model_names() {
        assert_eq!(safe_model(" gpt-x-codex "), Some("gpt-x-codex"));
        assert_eq!(safe_model("x; rm -rf ~"), None);
        assert_eq!(safe_model("--dangerous"), None);
        assert_eq!(safe_model(""), None);
    }

    #[test]
    fn missing_custom_path_is_not_found() {
        assert!(find("codex", "/definitely/not/here/codex").is_none());
    }
}

#[cfg(test)]
mod live {
    /// Calls the real Codex CLI once. Run with:
    /// NANODIVE_TEST_IMAGE=/path/to.jpg cargo test live -- --ignored --nocapture
    #[tokio::test]
    #[ignore]
    async fn codex_answers_about_an_image() {
        let image = std::fs::read(std::env::var("NANODIVE_TEST_IMAGE").unwrap()).unwrap();
        let started = std::time::Instant::now();
        let reply = super::chat("codex", "", "", "Reply with one JSON object and nothing else.", "What is the main colour of the picture? Reply as {\"action\":\"done\",\"say\":\"<colour>\"}", Some(&image)).await;
        println!("codex replied in {:?}: {reply:?}", started.elapsed());
        assert!(crate::agent::parse_action(&reply.unwrap()).is_ok());
    }
}
