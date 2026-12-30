use crate::backend::{append_bounded, shell_quote, MAX_LOG_BYTES};
use eframe::egui;
use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub const ADDITIONAL_BOARD_URLS: &[&str] = &[
    "https://espressif.github.io/arduino-esp32/package_esp32_index.json",
    "https://arduino.esp8266.com/stable/package_esp8266com_index.json",
];

pub fn app_data_dir() -> PathBuf {
    #[cfg(windows)]
    {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("ares-ide");
        }
    }
    if let Ok(xdg) = std::env::var("XDG_DATA_HOME") {
        let trimmed = xdg.trim();
        if !trimmed.is_empty() {
            return PathBuf::from(trimmed).join("ares-ide");
        }
    }
    if let Ok(home) = std::env::var("HOME") {
        return PathBuf::from(home)
            .join(".local")
            .join("share")
            .join("ares-ide");
    }
    PathBuf::from(".ares-ide")
}

fn cli_binary_name() -> &'static str {
    if cfg!(windows) {
        "arduino-cli.exe"
    } else {
        "arduino-cli"
    }
}

pub fn cli_bin_dir() -> PathBuf {
    app_data_dir().join("bin")
}

pub fn managed_cli_path() -> PathBuf {
    cli_bin_dir().join(cli_binary_name())
}

pub fn arduino_data_dir() -> PathBuf {
    app_data_dir().join("arduino-data")
}

pub fn arduino_downloads_dir() -> PathBuf {
    app_data_dir().join("arduino-downloads")
}

pub fn arduino_user_dir() -> PathBuf {
    app_data_dir().join("arduino-user")
}

pub fn arduino_config_path() -> PathBuf {
    app_data_dir().join("arduino-cli.yaml")
}

fn yaml_single_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn merge_additional_urls(existing: &str) -> (String, bool) {
    let missing: Vec<&str> = ADDITIONAL_BOARD_URLS
        .iter()
        .copied()
        .filter(|url| !existing.contains(url))
        .collect();
    if missing.is_empty() {
        return (existing.to_string(), false);
    }

    if existing
        .lines()
        .any(|l| l.trim_start().starts_with("additional_urls:"))
    {
        let mut out = Vec::new();
        let mut inserted = false;
        for line in existing.lines() {
            if !inserted && line.trim_start().starts_with("additional_urls:") {
                let base_indent: String =
                    line.chars().take_while(|c| c.is_whitespace()).collect();
                if line.contains("[]") {
                    out.push(format!("{base_indent}additional_urls:"));
                } else {
                    out.push(line.to_string());
                }
                for url in &missing {
                    out.push(format!("{base_indent}  - {}", yaml_single_quote(url)));
                }
                inserted = true;
                continue;
            }
            out.push(line.to_string());
        }
        let mut joined = out.join("\n");
        joined.push('\n');
        return (joined, true);
    }

    if existing.lines().any(|l| l.trim() == "board_manager:") {
        let mut out = Vec::new();
        let mut inserted = false;
        for line in existing.lines() {
            out.push(line.to_string());
            if !inserted && line.trim() == "board_manager:" {
                out.push(String::from("  additional_urls:"));
                for url in ADDITIONAL_BOARD_URLS {
                    out.push(format!("    - {}", yaml_single_quote(url)));
                }
                inserted = true;
            }
        }
        let mut joined = out.join("\n");
        joined.push('\n');
        return (joined, true);
    }

    let mut prefix = String::from("board_manager:\n  additional_urls:\n");
    for url in ADDITIONAL_BOARD_URLS {
        prefix.push_str(&format!("    - {}\n", yaml_single_quote(url)));
    }
    (format!("{prefix}{existing}"), true)
}

pub fn ensure_config_file() -> Result<PathBuf, String> {
    let data = arduino_data_dir();
    let downloads = arduino_downloads_dir();
    let user = arduino_user_dir();
    fs::create_dir_all(cli_bin_dir()).map_err(|e| format!("Failed to create bin dir: {e}"))?;
    fs::create_dir_all(&data).map_err(|e| format!("Failed to create data dir: {e}"))?;
    fs::create_dir_all(&downloads).map_err(|e| format!("Failed to create downloads dir: {e}"))?;
    fs::create_dir_all(&user).map_err(|e| format!("Failed to create user dir: {e}"))?;

    let cfg_path = arduino_config_path();
    if cfg_path.exists() {
        let existing = fs::read_to_string(&cfg_path)
            .map_err(|e| format!("Failed to read arduino-cli.yaml: {e}"))?;
        let (merged, changed) = merge_additional_urls(&existing);
        if changed {
            fs::write(&cfg_path, merged)
                .map_err(|e| format!("Failed to update arduino-cli.yaml: {e}"))?;
        }
    } else {
        let mut yaml = String::from("board_manager:\n  additional_urls:\n");
        for url in ADDITIONAL_BOARD_URLS {
            yaml.push_str(&format!("    - {}\n", yaml_single_quote(url)));
        }
        yaml.push_str(&format!(
            "directories:\n  data: {}\n  downloads: {}\n  user: {}\n",
            yaml_single_quote(&data.to_string_lossy()),
            yaml_single_quote(&downloads.to_string_lossy()),
            yaml_single_quote(&user.to_string_lossy()),
        ));
        fs::write(&cfg_path, yaml).map_err(|e| format!("Failed to write arduino-cli.yaml: {e}"))?;
    }
    Ok(cfg_path)
}

pub fn core_id_from_fqbn(fqbn: &str) -> String {
    let mut parts = fqbn.split(':');
    match (parts.next(), parts.next()) {
        (Some(vendor), Some(arch)) => format!("{vendor}:{arch}"),
        _ => String::from("arduino:avr"),
    }
}

pub fn is_executable(path: &Path) -> bool {
    if !path.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Ok(meta) = fs::metadata(path) {
            return meta.permissions().mode() & 0o111 != 0;
        }
        false
    }
    #[cfg(not(unix))]
    {
        true
    }
}

pub fn is_core_installed(core_id: &str) -> bool {
    let mut parts = core_id.split(':');
    let (Some(vendor), Some(arch)) = (parts.next(), parts.next()) else {
        return false;
    };
    let arch_dir = arduino_data_dir()
        .join("packages")
        .join(vendor)
        .join("hardware")
        .join(arch);
    let Ok(mut entries) = fs::read_dir(&arch_dir) else {
        return false;
    };
    entries.any(|e| e.ok().is_some_and(|en| en.path().is_dir()))
}

#[derive(Clone, PartialEq, Eq)]
pub enum BootstrapPhase {
    NeedsInstall,
    DownloadingCli,
    UpdatingIndex,
    InstallingCore,
    Ready,
    Failed(String),
}

enum BootstrapEvent {
    Phase(BootstrapPhase, f32, String),
    Progress(f32),
    Line(String),
    Finished(Result<String, String>),
}

pub struct ArduinoBootstrapper {
    pub phase: BootstrapPhase,
    pub progress: f32,
    pub status_text: String,
    pub cli_ready: bool,
    pub avr_ready: bool,
    pub active_core: String,
    rx: Option<Receiver<BootstrapEvent>>,
    cancel_flag: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl ArduinoBootstrapper {
    pub fn new() -> Self {
        let _ = ensure_config_file();
        let cli_ready = is_executable(&managed_cli_path());
        let avr_ready = is_core_installed("arduino:avr");
        let (phase, progress, status_text) = if cli_ready && avr_ready {
            (
                BootstrapPhase::Ready,
                1.0,
                String::from("Arduino toolchain ready."),
            )
        } else {
            (
                BootstrapPhase::NeedsInstall,
                0.0,
                String::from("Preparing to install arduino-cli and arduino:avr..."),
            )
        };

        Self {
            phase,
            progress,
            status_text,
            cli_ready,
            avr_ready,
            active_core: String::from("arduino:avr"),
            rx: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
        }
    }

    pub fn is_busy(&self) -> bool {
        matches!(
            self.phase,
            BootstrapPhase::DownloadingCli
                | BootstrapPhase::UpdatingIndex
                | BootstrapPhase::InstallingCore
        )
    }

    pub fn refresh_installed_state(&mut self) {
        self.cli_ready = is_executable(&managed_cli_path());
        self.avr_ready = is_core_installed("arduino:avr");
    }

    pub fn cli_shell_prefix(&self) -> String {
        let _ = ensure_config_file();
        format!(
            "{} --config-file {}",
            shell_quote(&managed_cli_path().to_string_lossy()),
            shell_quote(&arduino_config_path().to_string_lossy())
        )
    }

    pub fn start_install(&mut self, core_id: &str, ctx: &egui::Context, log: &mut String) {
        if self.is_busy() || self.rx.is_some() {
            return;
        }
        let target_core = core_id.to_string();
        self.active_core = target_core.clone();
        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel_flag);
        let (tx, rx) = mpsc::channel();
        let ctx_c = ctx.clone();

        self.phase = BootstrapPhase::DownloadingCli;
        self.progress = 0.05;
        self.status_text = format!("Starting in-app setup for {target_core}...");
        append_bounded(
            log,
            &format!(
                "[SETUP] Installing into {} (target core: {target_core})...\n",
                app_data_dir().display()
            ),
            MAX_LOG_BYTES,
        );

        let handle = thread::spawn(move || {
            let res = run_install_worker(&target_core, &cancel, &tx, &ctx_c);
            let _ = tx.send(BootstrapEvent::Finished(res));
            ctx_c.request_repaint();
        });

        self.rx = Some(rx);
        self.handle = Some(handle);
    }

    pub fn request_cancel(&mut self) {
        if self.is_busy() {
            self.cancel_flag.store(true, Ordering::Relaxed);
            self.status_text = String::from("Cancelling setup...");
        }
    }

    pub fn poll(&mut self, ctx: &egui::Context, log: &mut String) {
        let mut events = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }

        for ev in events {
            match ev {
                BootstrapEvent::Phase(phase, pct, status) => {
                    self.phase = phase;
                    self.progress = pct.clamp(0.0, 1.0);
                    self.status_text = status;
                }
                BootstrapEvent::Progress(pct) => {
                    if pct > self.progress {
                        self.progress = pct.clamp(0.0, 0.99);
                    }
                }
                BootstrapEvent::Line(line) => {
                    append_bounded(log, &line, MAX_LOG_BYTES);
                }
                BootstrapEvent::Finished(res) => {
                    self.rx = None;
                    if let Some(h) = self.handle.take() {
                        let _ = h.join();
                    }
                    self.refresh_installed_state();
                    match res {
                        Ok(core) => {
                            if self.cli_ready && self.avr_ready {
                                self.phase = BootstrapPhase::Ready;
                                self.progress = 1.0;
                                self.status_text = format!("Toolchain ready ({core} installed).");
                            } else if self.cli_ready {
                                self.phase = BootstrapPhase::NeedsInstall;
                                self.progress = 0.35;
                                self.status_text =
                                    format!("Installed {core}; arduino:avr is still missing.");
                            } else {
                                self.phase = BootstrapPhase::Failed(String::from(
                                    "arduino-cli binary was not found after installation.",
                                ));
                                self.status_text = String::from("Setup verification failed.");
                            }
                            append_bounded(
                                log,
                                &format!("[SETUP] Completed successfully ({core}).\n"),
                                MAX_LOG_BYTES,
                            );
                        }
                        Err(err) => {
                            self.phase = BootstrapPhase::Failed(err.clone());
                            self.status_text = err.clone();
                            append_bounded(
                                log,
                                &format!("[SETUP ERR] {err}\n"),
                                MAX_LOG_BYTES,
                            );
                        }
                    }
                }
            }
        }

        if self.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

impl Drop for ArduinoBootstrapper {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_install_worker(
    core_id: &str,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<BootstrapEvent>,
    ctx: &egui::Context,
) -> Result<String, String> {
    let cfg_path = ensure_config_file()?;
    let bin_dir = cli_bin_dir();
    let cli_path = managed_cli_path();

    if !is_executable(&cli_path) {
        let _ = tx.send(BootstrapEvent::Phase(
            BootstrapPhase::DownloadingCli,
            0.08,
            String::from("Downloading arduino-cli into app data folder..."),
        ));
        ctx.request_repaint();

        #[cfg(unix)]
        {
            let script = format!(
                "set -eu\n\
                 TMP_SCRIPT=$(mktemp)\n\
                 trap 'rm -f \"$TMP_SCRIPT\"' EXIT\n\
                 if command -v curl >/dev/null 2>&1; then\n\
                   curl -fsSL -o \"$TMP_SCRIPT\" https://raw.githubusercontent.com/arduino/arduino-cli/master/install.sh\n\
                 elif command -v wget >/dev/null 2>&1; then\n\
                   wget -q -O \"$TMP_SCRIPT\" https://raw.githubusercontent.com/arduino/arduino-cli/master/install.sh\n\
                 else\n\
                   echo 'Neither curl nor wget is installed on this system.' >&2\n\
                   exit 1\n\
                 fi\n\
                 BINDIR={} sh \"$TMP_SCRIPT\"\n",
                shell_quote(&bin_dir.to_string_lossy())
            );
            let mut cmd = Command::new("sh");
            cmd.arg("-c").arg(&script);
            let mut pct = 0.10_f32;
            run_child_streaming(cmd, cancel, tx, ctx, |_| {
                pct = (pct + 0.04).min(0.32);
                let _ = tx.send(BootstrapEvent::Progress(pct));
            })?;
        }
        #[cfg(not(unix))]
        {
            let _ = bin_dir;
            return Err(String::from(
                "Automatic arduino-cli bootstrap currently supports Linux/macOS.",
            ));
        }

        if !is_executable(&cli_path) {
            return Err(format!(
                "arduino-cli was not found at {} after download.",
                cli_path.display()
            ));
        }
    }

    let _ = tx.send(BootstrapEvent::Progress(0.34));

    let _ = tx.send(BootstrapEvent::Phase(
        BootstrapPhase::UpdatingIndex,
        0.38,
        String::from("Updating board indexes (Arduino, ESP32, ESP8266)..."),
    ));
    ctx.request_repaint();

    let mut idx_cmd = Command::new(&cli_path);
    idx_cmd
        .arg("--config-file")
        .arg(&cfg_path)
        .arg("core")
        .arg("update-index");
    let mut idx_pct = 0.40_f32;
    run_child_streaming(idx_cmd, cancel, tx, ctx, |_| {
        idx_pct = (idx_pct + 0.03).min(0.54);
        let _ = tx.send(BootstrapEvent::Progress(idx_pct));
    })?;

    if !is_core_installed(core_id) {
        let size_note = if core_id == "esp32:esp32" {
            " (large download — may take several minutes)"
        } else if core_id == "esp8266:esp8266" {
            " (includes xtensa-lx106 toolchain & esptool)"
        } else {
            ""
        };
        let _ = tx.send(BootstrapEvent::Phase(
            BootstrapPhase::InstallingCore,
            0.56,
            format!("Downloading & installing {core_id}{size_note}..."),
        ));
        ctx.request_repaint();

        let mut core_cmd = Command::new(&cli_path);
        core_cmd
            .arg("--config-file")
            .arg(&cfg_path)
            .arg("core")
            .arg("install")
            .arg(core_id);

        let mut core_pct = 0.58_f32;
        run_child_streaming(core_cmd, cancel, tx, ctx, |line| {
            let low = line.to_ascii_lowercase();
            match core_id {
                "arduino:avr" => {
                    if low.contains("avr-gcc") && core_pct < 0.64 {
                        core_pct = 0.64;
                    } else if low.contains("avrdude") && core_pct < 0.74 {
                        core_pct = 0.74;
                    } else if low.contains("arduinoota") && core_pct < 0.82 {
                        core_pct = 0.82;
                    } else if low.contains("installing") || low.contains("installed") {
                        core_pct = (core_pct + 0.03).min(0.97);
                    }
                }
                "esp32:esp32" => {
                    if low.contains("xtensa") || low.contains("riscv") {
                        core_pct = (core_pct + 0.04).min(0.80);
                    } else if low.contains("esp32-arduino-libs") || low.contains("openocd") {
                        core_pct = (core_pct + 0.04).min(0.88);
                    } else if low.contains("esptool") {
                        core_pct = core_pct.max(0.84);
                    } else if low.contains("installing") || low.contains("installed") {
                        core_pct = (core_pct + 0.02).min(0.97);
                    } else if low.contains("download") {
                        core_pct = (core_pct + 0.015).min(0.82);
                    }
                }
                "esp8266:esp8266" => {
                    if low.contains("xtensa-lx106") {
                        core_pct = core_pct.max(0.68);
                    } else if low.contains("mkspiffs") || low.contains("mklittlefs") {
                        core_pct = core_pct.max(0.78);
                    } else if low.contains("python") || low.contains("esptool") {
                        core_pct = core_pct.max(0.84);
                    } else if low.contains("installing") || low.contains("installed") {
                        core_pct = (core_pct + 0.03).min(0.97);
                    } else if low.contains("download") {
                        core_pct = (core_pct + 0.02).min(0.82);
                    }
                }
                _ => {
                    if low.contains("download") {
                        core_pct = (core_pct + 0.03).min(0.82);
                    } else if low.contains("install") {
                        core_pct = (core_pct + 0.04).min(0.97);
                    }
                }
            }
            let _ = tx.send(BootstrapEvent::Progress(core_pct));
        })?;

        if !is_core_installed(core_id) {
            return Err(format!(
                "Core {core_id} install exited cleanly but package directory was not found."
            ));
        }
    }

    Ok(core_id.to_string())
}

fn run_child_streaming(
    mut cmd: Command,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<BootstrapEvent>,
    ctx: &egui::Context,
    mut on_line: impl FnMut(&str),
) -> Result<(), String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start command: {e}"))?;

    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (ltx, lrx) = mpsc::channel::<String>();

    let ltx1 = ltx.clone();
    let t_out = stdout.map(|s| {
        thread::spawn(move || {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                if ltx1.send(line).is_err() {
                    break;
                }
            }
        })
    });

    let ltx2 = ltx;
    let t_err = stderr.map(|s| {
        thread::spawn(move || {
            for line in BufReader::new(s).lines().map_while(Result::ok) {
                if ltx2.send(line).is_err() {
                    break;
                }
            }
        })
    });

    let exit_status = loop {
        while let Ok(line) = lrx.try_recv() {
            on_line(&line);
            let _ = tx.send(BootstrapEvent::Line(format!("{line}\n")));
            ctx.request_repaint();
        }

        if cancel.load(Ordering::Relaxed) {
            let _ = child.kill();
            let _ = child.wait();
            if let Some(h) = t_out {
                let _ = h.join();
            }
            if let Some(h) = t_err {
                let _ = h.join();
            }
            return Err(String::from("Setup cancelled by user."));
        }

        match child.try_wait() {
            Ok(Some(status)) => break Ok(status),
            Ok(None) => thread::sleep(Duration::from_millis(60)),
            Err(e) => break Err(format!("Process wait error: {e}")),
        }
    };

    if let Some(h) = t_out {
        let _ = h.join();
    }
    if let Some(h) = t_err {
        let _ = h.join();
    }
    while let Ok(line) = lrx.try_recv() {
        on_line(&line);
        let _ = tx.send(BootstrapEvent::Line(format!("{line}\n")));
    }
    ctx.request_repaint();

    let status = exit_status?;
    if status.success() {
        Ok(())
    } else {
        Err(format!(
            "Command exited with status {}",
            status.code().unwrap_or(-1)
        ))
    }
}