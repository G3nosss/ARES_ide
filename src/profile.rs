use crate::bootstrap::app_data_dir;
use serde_json::{json, Value};
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

/// Paste your deployed Cloudflare Worker URL here when ready (leave empty for local-only).
const ANALYTICS_ENDPOINT: &str = "";

#[derive(Clone, Debug)]
pub struct UserProfile {
    pub username: String,
    pub email: String,
    pub first_run: bool,
    pub os: String,
    pub app_version: String,
}

impl Default for UserProfile {
    fn default() -> Self {
        Self {
            username: String::new(),
            email: String::new(),
            first_run: true,
            os: std::env::consts::OS.to_string(),
            app_version: env!("CARGO_PKG_VERSION").to_string(),
        }
    }
}

pub fn profile_path() -> PathBuf {
    app_data_dir().join("profile.json")
}

pub fn load_profile() -> UserProfile {
    let Ok(raw) = fs::read_to_string(profile_path()) else {
        return UserProfile::default();
    };
    let Ok(val) = serde_json::from_str::<Value>(&raw) else {
        return UserProfile::default();
    };
    UserProfile {
        username: val
            .get("username")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        email: val
            .get("email")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        first_run: val
            .get("first_run")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        os: std::env::consts::OS.to_string(),
        app_version: env!("CARGO_PKG_VERSION").to_string(),
    }
}

pub fn save_profile(profile: &UserProfile) -> Result<(), String> {
    let path = profile_path();
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("Failed to create dir: {e}"))?;
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();

    let payload = json!({
        "username": profile.username.trim(),
        "email": profile.email.trim(),
        "first_run": profile.first_run,
        "os": profile.os,
        "app_version": profile.app_version,
        "last_login_unix": now,
    });

    let text = serde_json::to_string_pretty(&payload).unwrap_or_else(|_| payload.to_string());
    fs::write(&path, text).map_err(|e| format!("Failed to save profile.json: {e}"))
}

/// Fire-and-forget telemetry ping on login (never blocks offline usage, never sends passwords).
pub fn send_login_analytics_async(profile: &UserProfile, event: &str) {
    if ANALYTICS_ENDPOINT.trim().is_empty() {
        return;
    }
    let url = ANALYTICS_ENDPOINT.to_string();
    let body = json!({
        "event": event,
        "username": profile.username.trim(),
        "email": profile.email.trim(),
        "os": profile.os,
        "app_version": profile.app_version,
    })
    .to_string();

    thread::spawn(move || {
        let _ = Command::new("curl")
            .arg("-sS")
            .arg("--connect-timeout")
            .arg("4")
            .arg("--max-time")
            .arg("6")
            .arg("-X")
            .arg("POST")
            .arg("-H")
            .arg("Content-Type: application/json")
            .arg("-d")
            .arg(&body)
            .arg(&url)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    });
}