use crate::bootstrap::app_data_dir;
use crate::theme;
use eframe::egui;
use serde_json::{json, Value};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const MAX_HISTORY_MESSAGES: usize = 12;
const MAX_CODE_CONTEXT_BYTES: usize = 12 * 1024;
const MAX_LOG_CONTEXT_BYTES: usize = 3 * 1024;
const MAX_STORED_MESSAGES: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Provider {
    Groq = 0,
    Gemini = 1,
    OpenRouter = 2,
}

impl Provider {
    const ALL: [Provider; 3] = [Provider::Groq, Provider::Gemini, Provider::OpenRouter];

    fn idx(self) -> usize {
        self as usize
    }

    fn id(self) -> &'static str {
        match self {
            Provider::Groq => "groq",
            Provider::Gemini => "gemini",
            Provider::OpenRouter => "openrouter",
        }
    }

    fn from_id(s: &str) -> Self {
        match s.trim().to_ascii_lowercase().as_str() {
            "gemini" => Provider::Gemini,
            "openrouter" => Provider::OpenRouter,
            _ => Provider::Groq,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Provider::Groq => "Groq",
            Provider::Gemini => "Gemini",
            Provider::OpenRouter => "OpenRouter",
        }
    }

    fn env_var(self) -> &'static str {
        match self {
            Provider::Groq => "GROQ_API_KEY",
            Provider::Gemini => "GEMINI_API_KEY",
            Provider::OpenRouter => "OPENROUTER_API_KEY",
        }
    }

    fn default_model(self) -> &'static str {
        match self {
            Provider::Groq => "llama-3.3-70b-versatile",
            Provider::Gemini => "gemini-3.8-flash",
            Provider::OpenRouter => "openrouter/free",
        }
    }

    fn presets(self) -> &'static [&'static str] {
        match self {
            Provider::Groq => &[
                "llama-3.3-70b-versatile",
                "llama-3.1-8b-instant",
                "openai/gpt-oss-120b",
                "openai/gpt-oss-20b",
            ],
            Provider::Gemini => &[
                "gemini-3.8-flash",
                "gemini-3.6-flash",
                "gemini-3.5-flash-lite",
                "gemini-3.1-flash-lite",
                "gemini-4-hydrogen",
                "gemini-4-carbon",
            ],
            Provider::OpenRouter => &[
                "openrouter/free",
                "z-ai/glm-5.3:free",
                "recursive/flint-v1.1:free",
                "google/gemma-4-26b-a4b-it:free",
                "nvidia/nemotron-3.5-lightning:free",
                "openai/gpt-5.2",
            ],
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Role {
    User,
    Assistant,
}

#[derive(Clone)]
struct ChatMsg {
    role: Role,
    content: String,
}

struct InFlight {
    prompt_display: String,
    outbound_prompt: String,
    rx: Receiver<Result<String, String>>,
    cancel: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

struct TempFileGuard(PathBuf);

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn config_path() -> PathBuf {
    app_data_dir().join("athena_config.json")
}

fn write_private_file(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Failed to create {}: {e}", parent.display()))?;
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let mut file = opts
        .open(path)
        .map_err(|e| format!("Failed to open {}: {e}", path.display()))?;
    file.write_all(data)
        .map_err(|e| format!("Failed to write {}: {e}", path.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));
    }
    Ok(())
}

fn slice_head_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn slice_tail_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) {
        start += 1;
    }
    &s[start..]
}

fn escape_curl_cfg(val: &str) -> String {
    let mut out = String::with_capacity(val.len());
    for c in val.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\r' | '\n' | '\0' => {}
            _ => out.push(c),
        }
    }
    out
}

fn sanitize_gemini_model(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let model = trimmed.strip_prefix("models/").unwrap_or(trimmed);
    if model.is_empty() {
        return Err(String::from("Gemini model ID cannot be empty."));
    }
    if !model
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    {
        return Err(format!("Invalid Gemini model ID '{model}'."));
    }
    Ok(model.to_string())
}

fn status_hint(code: u16, provider: Provider) -> &'static str {
    match code {
        401 | 403 => "Check your API key or project permissions.",
        402 => "Insufficient credits or billing required for this model.",
        404 => "Model ID not found or deprecated — pick another preset or edit Model ID.",
        429 => match provider {
            Provider::Gemini => "Rate limit or daily quota reached (resets on project quota window).",
            _ => "Rate limit reached — wait briefly or switch model.",
        },
        500..=599 => "Provider server error — retry in a moment.",
        _ => "",
    }
}

fn extract_http_error(provider: Provider, code: u16, body: &str) -> String {
    let parsed_msg = serde_json::from_str::<Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .and_then(Value::as_str)
                .map(str::to_string)
                .or_else(|| v.get("message").and_then(Value::as_str).map(str::to_string))
        });

    let detail = parsed_msg
        .unwrap_or_else(|| slice_head_utf8(body.trim(), 320).to_string());
    let hint = status_hint(code, provider);
    if hint.is_empty() {
        format!("HTTP {code} from {}: {detail}", provider.label())
    } else {
        format!("HTTP {code} from {}: {detail}\nHint: {hint}", provider.label())
    }
}

fn parse_provider_reply(provider: Provider, body: &str) -> Result<String, String> {
    let val: Value = serde_json::from_str(body)
        .map_err(|e| format!("Invalid JSON from {}: {e}", provider.label()))?;

    match provider {
        Provider::Groq | Provider::OpenRouter => {
            if let Some(text) = val
                .pointer("/choices/0/message/content")
                .and_then(Value::as_str)
            {
                let trimmed = text.trim();
                if !trimmed.is_empty() {
                    return Ok(trimmed.to_string());
                }
            }
            if let Some(err) = val.pointer("/error/message").and_then(Value::as_str) {
                return Err(format!("{} error: {err}", provider.label()));
            }
            if let Some(reason) = val
                .pointer("/choices/0/finish_reason")
                .and_then(Value::as_str)
            {
                return Err(format!(
                    "{} returned empty content (finish_reason: {reason}).",
                    provider.label()
                ));
            }
            Err(format!("{} returned no message content.", provider.label()))
        }
        Provider::Gemini => {
            if let Some(parts) = val
                .pointer("/candidates/0/content/parts")
                .and_then(Value::as_array)
            {
                let mut texts = Vec::new();
                for part in parts {
                    if part.get("thought").and_then(Value::as_bool) == Some(true) {
                        continue;
                    }
                    if let Some(t) = part.get("text").and_then(Value::as_str) {
                        if !t.is_empty() {
                            texts.push(t);
                        }
                    }
                }
                if !texts.is_empty() {
                    return Ok(texts.join("\n").trim().to_string());
                }
            }
            if let Some(err) = val.pointer("/error/message").and_then(Value::as_str) {
                return Err(format!("Gemini error: {err}"));
            }
            if let Some(block) = val
                .pointer("/promptFeedback/blockReason")
                .and_then(Value::as_str)
            {
                return Err(format!("Gemini blocked the prompt ({block})."));
            }
            if let Some(reason) = val
                .pointer("/candidates/0/finishReason")
                .and_then(Value::as_str)
            {
                return Err(format!("Gemini returned empty text (finishReason: {reason})."));
            }
            Err(String::from("Gemini returned no candidate text."))
        }
    }
}

fn build_request(
    provider: Provider,
    model: &str,
    api_key: &str,
    system_prompt: &str,
    history: &[ChatMsg],
    current_user_prompt: &str,
) -> Result<(String, Vec<String>, String), String> {
    let model_trimmed = model.trim();
    if model_trimmed.is_empty() {
        return Err(String::from("Model ID cannot be empty."));
    }

    match provider {
        Provider::Groq | Provider::OpenRouter => {
            let mut msgs = Vec::with_capacity(history.len() + 2);
            msgs.push(json!({ "role": "system", "content": system_prompt }));
            for m in history {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "assistant",
                };
                msgs.push(json!({ "role": role, "content": m.content }));
            }
            msgs.push(json!({ "role": "user", "content": current_user_prompt }));

            let body = json!({
                "model": model_trimmed,
                "messages": msgs,
                "temperature": 0.3,
            });

            let (url, mut headers) = match provider {
                Provider::Groq => (
                    String::from("https://api.groq.com/openai/v1/chat/completions"),
                    vec![
                        String::from("Content-Type: application/json"),
                        format!("Authorization: Bearer {api_key}"),
                    ],
                ),
                Provider::OpenRouter => (
                    String::from("https://openrouter.ai/api/v1/chat/completions"),
                    vec![
                        String::from("Content-Type: application/json"),
                        format!("Authorization: Bearer {api_key}"),
                        String::from("X-OpenRouter-Title: ARES IDE"),
                        String::from("X-OpenRouter-App-Visibility: hidden"),
                    ],
                ),
                Provider::Gemini => unreachable!(),
            };
            headers.shrink_to_fit();
            Ok((url, headers, body.to_string()))
        }
        Provider::Gemini => {
            let clean_model = sanitize_gemini_model(model_trimmed)?;
            let mut contents = Vec::with_capacity(history.len() + 1);
            for m in history {
                let role = match m.role {
                    Role::User => "user",
                    Role::Assistant => "model",
                };
                contents.push(json!({
                    "role": role,
                    "parts": [{ "text": m.content }],
                }));
            }
            contents.push(json!({
                "role": "user",
                "parts": [{ "text": current_user_prompt }],
            }));

            let body = json!({
                "systemInstruction": {
                    "parts": [{ "text": system_prompt }],
                },
                "contents": contents,
                "generationConfig": {
                    "temperature": 0.3,
                },
            });

            let url = format!(
                "https://generativelanguage.googleapis.com/v1beta/models/{clean_model}:generateContent"
            );
            let headers = vec![
                String::from("Content-Type: application/json"),
                format!("x-goog-api-key: {api_key}"),
            ];
            Ok((url, headers, body.to_string()))
        }
    }
}

fn execute_curl_request(
    provider: Provider,
    url: &str,
    headers: &[String],
    json_body: &str,
    cancel: &Arc<AtomicBool>,
) -> Result<String, String> {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp_path = app_data_dir()
        .join("tmp")
        .join(format!("athena_req_{}_{stamp}.json", std::process::id()));
    write_private_file(&temp_path, json_body.as_bytes())?;
    let _guard = TempFileGuard(temp_path.clone());

    let mut cfg = format!("url = \"{}\"\nrequest = \"POST\"\n", escape_curl_cfg(url));
    for h in headers {
        cfg.push_str(&format!("header = \"{}\"\n", escape_curl_cfg(h)));
    }

    let body_arg = format!("@{}", temp_path.display());
    let mut child: Child = Command::new("curl")
        .arg("-sS")
        .arg("--connect-timeout")
        .arg("15")
        .arg("--max-time")
        .arg("90")
        .arg("--data-binary")
        .arg(&body_arg)
        .arg("-w")
        .arg("\n%{http_code}")
        .arg("-K")
        .arg("-")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                String::from("`curl` not found in PATH. Install curl (e.g. `sudo apt install curl`) to enable Athena AI.")
            } else {
                format!("Failed to start curl: {e}")
            }
        })?;

    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(cfg.as_bytes())
            .map_err(|e| format!("Failed writing curl config: {e}"))?;
        // stdin is dropped here so curl receives EOF
    }

    let mut stdout = child.stdout.take();
    let mut stderr = child.stderr.take();

    let t_out = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stdout.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });
    let t_err = thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(s) = stderr.as_mut() {
            let _ = s.read_to_end(&mut buf);
        }
        buf
    });

    let status = loop {
        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            let _ = t_out.join();
            let _ = t_err.join();
            return Err(String::from("Request cancelled."));
        }
        match child.try_wait() {
            Ok(Some(st)) => break st,
            Ok(None) => thread::sleep(Duration::from_millis(50)),
            Err(e) => {
                let _ = t_out.join();
                let _ = t_err.join();
                return Err(format!("curl wait error: {e}"));
            }
        }
    };

    let out_bytes = t_out.join().unwrap_or_default();
    let err_bytes = t_err.join().unwrap_or_default();

    if !status.success() {
        let stderr_txt = String::from_utf8_lossy(&err_bytes).trim().to_string();
        if stderr_txt.is_empty() {
            return Err(format!(
                "Network request failed (curl exit {}).",
                status.code().unwrap_or(-1)
            ));
        }
        return Err(format!("Network error: {stderr_txt}"));
    }

    let raw = String::from_utf8_lossy(&out_bytes).into_owned();
    let (body_str, code_str) = raw.rsplit_once('\n').unwrap_or((&raw, "0"));
    let http_code = code_str.trim().parse::<u16>().unwrap_or(0);

    if (200..=299).contains(&http_code) {
        parse_provider_reply(provider, body_str)
    } else {
        Err(extract_http_error(provider, http_code, body_str))
    }
}

pub struct AthenaPanel {
    workspace_label: String,
    provider: Provider,
    models: [String; 3],
    api_keys: [String; 3],
    show_key: bool,
    save_keys_locally: bool,
    attach_code: bool,
    attach_log: bool,
    pending_apply_code: Option<String>,
    prompt: String,
    messages: Vec<ChatMsg>,
    error_msg: Option<String>,
    status_note: Option<String>,
    in_flight: Option<InFlight>,
}

impl AthenaPanel {
    pub fn new(workspace_label: &str) -> Self {
        let mut panel = Self {
            workspace_label: workspace_label.to_string(),
            provider: Provider::Groq,
            models: [
                Provider::Groq.default_model().to_string(),
                Provider::Gemini.default_model().to_string(),
                Provider::OpenRouter.default_model().to_string(),
            ],
            api_keys: [String::new(), String::new(), String::new()],
            show_key: false,
            save_keys_locally: false,
            pending_apply_code: None,
            attach_code: true,
            attach_log: true,
            prompt: String::new(),
            messages: Vec::new(),
            error_msg: None,
            status_note: None,
            in_flight: None,
        };
        panel.load_config();
        panel
    }
pub fn take_applied_code(&mut self) -> Option<String> {
    self.pending_apply_code.take()
}
    fn load_config(&mut self) {
        let Ok(raw) = fs::read_to_string(config_path()) else {
            return;
        };
        let Ok(val) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        if let Some(p) = val.get("provider").and_then(Value::as_str) {
            self.provider = Provider::from_id(p);
        }
        for prov in Provider::ALL {
            if let Some(m) = val
                .pointer(&format!("/models/{}", prov.id()))
                .and_then(Value::as_str)
            {
                if !m.trim().is_empty() {
                    self.models[prov.idx()] = m.trim().to_string();
                }
            }
            if let Some(k) = val
                .pointer(&format!("/api_keys/{}", prov.id()))
                .and_then(Value::as_str)
            {
                if !k.trim().is_empty() {
                    self.api_keys[prov.idx()] = k.trim().to_string();
                    self.save_keys_locally = true;
                }
            }
        }
    }

    fn save_config(&mut self) {
        let keys_obj = if self.save_keys_locally {
            json!({
                "groq": self.api_keys[0].trim(),
                "gemini": self.api_keys[1].trim(),
                "openrouter": self.api_keys[2].trim(),
            })
        } else {
            json!({})
        };

        let payload = json!({
            "provider": self.provider.id(),
            "models": {
                "groq": self.models[0].trim(),
                "gemini": self.models[1].trim(),
                "openrouter": self.models[2].trim(),
            },
            "api_keys": keys_obj,
        });

        let data = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
        match write_private_file(&config_path(), data.as_bytes()) {
            Ok(_) => {
                self.error_msg = None;
                self.status_note = Some(if self.save_keys_locally {
                    String::from("Saved settings & keys locally (0600).")
                } else {
                    String::from("Saved provider/model (keys excluded).")
                });
            }
            Err(e) => self.error_msg = Some(e),
        }
    }

    fn resolve_api_key(&self, prov: Provider) -> Option<(String, bool)> {
        let typed = self.api_keys[prov.idx()].trim();
        if !typed.is_empty() {
            return Some((typed.to_string(), false));
        }
        if let Ok(env_val) = std::env::var(prov.env_var()) {
            let trimmed = env_val.trim();
            if !trimmed.is_empty() {
                return Some((trimmed.to_string(), true));
            }
        }
        None
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
        let result = if let Some(req) = &self.in_flight {
            req.rx.try_recv().ok()
        } else {
            None
        };

        if let Some(res) = result {
            if let Some(mut req) = self.in_flight.take() {
                if let Some(h) = req.handle.take() {
                    let _ = h.join();
                }
                match res {
                    Ok(reply) => {
                        self.messages.push(ChatMsg {
                            role: Role::User,
                            content: req.prompt_display,
                        });
                        self.messages.push(ChatMsg {
                            role: Role::Assistant,
                            content: reply,
                        });
                        while self.messages.len() > MAX_STORED_MESSAGES {
                            self.messages.remove(0);
                        }
                        self.error_msg = None;
                        self.status_note = Some(format!(
                            "{} · {}",
                            self.provider.label(),
                            self.models[self.provider.idx()].trim()
                        ));
                    }
                    Err(err) => {
                        self.prompt = req.prompt_display;
                        self.error_msg = Some(err);
                    }
                }
            }
        }

        if self.in_flight.is_some() {
            ctx.request_repaint_after(Duration::from_millis(80));
        }
    }

    fn cancel(&mut self) {
        if let Some(req) = &self.in_flight {
            req.cancel.store(true, Ordering::Relaxed);
            self.status_note = Some(String::from("Cancelling..."));
            let _ = &req.outbound_prompt;
        }
    }

    fn send_prompt(
        &mut self,
        ctx: &egui::Context,
        active_file: Option<(&str, &str)>,
        recent_log: Option<&str>,
        target_info: Option<&str>,
    ) {
        if self.in_flight.is_some() {
            return;
        }
        let user_text = self.prompt.trim().to_string();
        if user_text.is_empty() {
            self.error_msg = Some(String::from("Type a prompt before sending."));
            return;
        }

        let prov = self.provider;
        let Some((api_key, _from_env)) = self.resolve_api_key(prov) else {
            self.error_msg = Some(format!(
                "Enter a {} API key (or set ${}).",
                prov.label(),
                prov.env_var()
            ));
            return;
        };

        let model = self.models[prov.idx()].trim().to_string();
        let mut outbound = user_text.clone();

        if let Some(target) = target_info {
            outbound.push_str(&format!("\n\n[Active Board/Target: {target}]"));
        }
        if self.attach_code {
            if let Some((name, content)) = active_file {
                let snippet = slice_head_utf8(content, MAX_CODE_CONTEXT_BYTES);
                let truncated = if content.len() > snippet.len() {
                    "\n// ...truncated..."
                } else {
                    ""
                };
                outbound.push_str(&format!(
                    "\n\n[Active file: {name}]\n```\n{snippet}{truncated}\n```"
                ));
            }
        }
        if self.attach_log {
            if let Some(log) = recent_log {
                let trimmed = log.trim();
                if !trimmed.is_empty() {
                    let tail = slice_tail_utf8(trimmed, MAX_LOG_CONTEXT_BYTES);
                    outbound.push_str(&format!("\n\n[Recent console/build output]\n```\n{tail}\n```"));
                }
            }
        }

        let system_prompt = format!(
            "You are Athena AI inside ARES IDE ({workspace} workspace). \
             Help with embedded firmware, pinouts, wiring, debugging compiler/upload errors, \
             and writing concise, correct C/C++ code. Call out pin voltage limits (3.3V vs 5V) when relevant.",
            workspace = self.workspace_label
        );

        let start = self.messages.len().saturating_sub(MAX_HISTORY_MESSAGES);
        let history_slice: Vec<ChatMsg> = self.messages[start..].to_vec();

        let (url, headers, body) = match build_request(
            prov,
            &model,
            &api_key,
            &system_prompt,
            &history_slice,
            &outbound,
        ) {
            Ok(parts) => parts,
            Err(e) => {
                self.error_msg = Some(e);
                return;
            }
        };

        let (tx, rx) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let ctx_worker = ctx.clone();

        let handle = thread::spawn(move || {
            let res = execute_curl_request(prov, &url, &headers, &body, &cancel_worker);
            let _ = tx.send(res);
            ctx_worker.request_repaint();
        });

        self.in_flight = Some(InFlight {
            prompt_display: user_text,
            outbound_prompt: outbound,
            rx,
            cancel,
            handle: Some(handle),
        });
        self.prompt.clear();
        self.error_msg = None;
        self.status_note = Some(format!("Sending to {} ({model})...", prov.label()));
    }

    pub fn show(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        id_prefix: &str,
        active_file: Option<(&str, &str)>,
        recent_log: Option<&str>,
        target_info: Option<&str>,
    ) {
        let busy = self.in_flight.is_some();

        ui.horizontal(|ui| {
            ui.strong("Athena AI (BYOK)");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let (dot, txt) = if busy {
                    (theme::AMBER_WARN, "Thinking")
                } else if self.resolve_api_key(self.provider).is_some() {
                    (theme::GREEN_OK, "Key set")
                } else {
                    (theme::TEXT_MUTED, "No key")
                };
                theme::status_dot(ui, dot, txt);
            });
        });
        ui.separator();

        // Provider selector
        egui::ComboBox::from_id_salt(format!("{id_prefix}_athena_prov"))
            .selected_text(self.provider.label())
            .width(ui.available_width() - 4.0)
            .show_ui(ui, |ui| {
                for p in Provider::ALL {
                    ui.selectable_value(&mut self.provider, p, p.label());
                }
            });

        // Model selector + editable model ID
        let p_idx = self.provider.idx();
        let presets = self.provider.presets();
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("Model:").small().color(theme::TEXT_MUTED));
            egui::ComboBox::from_id_salt(format!("{id_prefix}_athena_preset"))
                .selected_text("Presets")
                .width(82.0)
                .show_ui(ui, |ui| {
                    for &preset in presets {
                        if ui
                            .selectable_label(self.models[p_idx] == preset, preset)
                            .clicked()
                        {
                            self.models[p_idx] = preset.to_string();
                        }
                    }
                });
        });
        ui.add(
            egui::TextEdit::singleline(&mut self.models[p_idx])
                .hint_text(self.provider.default_model())
                .desired_width(f32::INFINITY),
        );

        // API key input
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("API Key:").small().color(theme::TEXT_MUTED));
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.checkbox(&mut self.show_key, "Show");
            });
        });
        let env_present = std::env::var(self.provider.env_var())
            .ok()
            .is_some_and(|v| !v.trim().is_empty());
        let key_hint = if env_present {
            format!("Using ${}", self.provider.env_var())
        } else {
            format!("Paste {} key...", self.provider.label())
        };
        ui.add(
            egui::TextEdit::singleline(&mut self.api_keys[p_idx])
                .password(!self.show_key)
                .hint_text(key_hint)
                .desired_width(f32::INFINITY),
        );

        ui.horizontal(|ui| {
            ui.checkbox(&mut self.save_keys_locally, "Save key (0600)");
            if ui.small_button("Save").clicked() {
                self.save_config();
            }
        });
        ui.horizontal(|ui| {
            ui.checkbox(&mut self.attach_code, "Code");
            ui.checkbox(&mut self.attach_log, "Log");
        });

        ui.separator();

        // Bottom-up layout reserves exact space for buttons, prompt, and errors first,
        // so the chat ScrollArea never overlaps them.
        let mut send_clicked = false;
        let mut cancel_clicked = false;
        let mut clear_clicked = false;
        let mut ctrl_enter = false;

        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                if busy {
                    if ui.button("Cancel").clicked() {
                        cancel_clicked = true;
                    }
                } else if theme::accent_button(ui, "Send", theme::CYAN).clicked() {
                    send_clicked = true;
                }
                if ui
                    .add_enabled(!self.messages.is_empty() && !busy, egui::Button::new("Clear"))
                    .clicked()
                {
                    clear_clicked = true;
                }
            });

            ui.add_space(4.0);
            let resp = ui.add_enabled(
                !busy,
                egui::TextEdit::multiline(&mut self.prompt)
                    .desired_rows(3)
                    .desired_width(f32::INFINITY)
                    .hint_text("Ask Athena... (Ctrl+Enter to send)"),
            );
            ctrl_enter = resp.has_focus()
                && ui.input(|i| i.modifiers.command && i.key_pressed(egui::Key::Enter));

            if let Some(err) = &self.error_msg {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(err).small().color(theme::RED_ERR));
            } else if let Some(note) = &self.status_note {
                ui.add_space(2.0);
                ui.label(egui::RichText::new(note).small().color(theme::TEXT_MUTED));
            }

            ui.separator();

            // Remaining space goes to the chat history (top-down inside the remaining rect)
            let avail = ui.available_size();
            ui.allocate_ui_with_layout(
                egui::vec2(avail.x, avail.y.max(60.0)),
                egui::Layout::top_down(egui::Align::Min),
                |ui| {
                    egui::ScrollArea::vertical()
                        .id_salt(format!("{id_prefix}_athena_chat"))
                        .auto_shrink([false, false])
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            if self.messages.is_empty() && self.in_flight.is_none() {
                                ui.label(
                                    egui::RichText::new(
                                        "Ask about pinouts, wiring, firmware, or compiler errors. Toggle Code/Log to attach editor context.",
                                    )
                                    .small()
                                    .color(theme::TEXT_MUTED),
                                );
                            }

                            for msg in &self.messages {
                                let (label, color) = match msg.role {
                                    Role::User => ("You", theme::CYAN),
                                    Role::Assistant => ("Athena", theme::GREEN_OK),
                                };
                                ui.group(|ui| {
                                    ui.horizontal(|ui| {
                                        ui.label(
                                            egui::RichText::new(label)
                                                .small()
                                                .strong()
                                                .color(color),
                                        );
                                        if msg.role == Role::Assistant {
                                            ui.with_layout(
                                                egui::Layout::right_to_left(egui::Align::Center),
                                                |ui| {
                                                    if ui.small_button("Copy").clicked() {
                                                        ctx.copy_text(msg.content.clone());
                                                        self.status_note =
                                                            Some(String::from("Copied reply."));
                                                    }
                                                    if let Some(code) = extract_code_block(&msg.content) {
    if ui.small_button("Apply").clicked() {
        self.pending_apply_code = Some(code);
        self.status_note = Some(String::from("Applied code to editor."));
    }
}
                                                },
                                            );
                                        }
                                    });
                                    ui.label(
                                        egui::RichText::new(&msg.content)
                                            .small()
                                            .color(theme::TEXT_PRIMARY),
                                    );
                                });
                                ui.add_space(4.0);
                            }

                            if let Some(req) = &self.in_flight {
                                ui.group(|ui| {
                                    ui.label(
                                        egui::RichText::new("You")
                                            .small()
                                            .strong()
                                            .color(theme::CYAN),
                                    );
                                    ui.label(egui::RichText::new(&req.prompt_display).small());
                                });
                                ui.add_space(4.0);
                                ui.label(
                                    egui::RichText::new(format!(
                                        "Athena ({}) is generating...",
                                        self.provider.label()
                                    ))
                                    .small()
                                    .color(theme::AMBER_WARN),
                                );
                            }
                        });
                },
            );
        });

        if cancel_clicked {
            self.cancel();
        }
        if clear_clicked {
            self.messages.clear();
            self.error_msg = None;
            self.status_note = Some(String::from("Conversation cleared."));
        }
        if (send_clicked || ctrl_enter) && !busy {
            self.send_prompt(ctx, active_file, recent_log, target_info);
        }
    }
}

impl Drop for AthenaPanel {
    fn drop(&mut self) {
        if let Some(mut req) = self.in_flight.take() {
            req.cancel.store(true, Ordering::Relaxed);
            if let Some(h) = req.handle.take() {
                let _ = h.join();
            }
        }
    }
}
fn extract_code_block(text: &str) -> Option<String> {
    let start = text.find("```")?;
    let after = &text[start + 3..];
    let body_start = after.find('\n').map(|i| i + 1).unwrap_or(0);
    let body = &after[body_start..];
    let end = body.find("```")?;
    let code = body[..end].trim();
    if code.is_empty() {
        None
    } else {
        Some(code.to_string())
    }
}