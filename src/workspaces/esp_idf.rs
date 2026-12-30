use crate::backend::{
    append_bounded, ares_home_dir, ensure_project_files, list_project_files, shell_quote,
    CommandRunner, SerialManager, MAX_LOG_BYTES, NO_PORTS,
};
use crate::bootstrap::app_data_dir;
use crate::theme;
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
use crate::athena::AthenaPanel;
use crate::pinout::{BoardKind, PinoutPanel};

const TARGETS: &[&str] = &["esp32", "esp32s3", "esp32c3", "esp32c6", "esp32c2", "esp32h2"];

#[derive(Clone, Copy, PartialEq, Eq)]
enum Activity {
    Explorer,
    Search,
    SdkConfig,
    Ai,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    Terminal,
    Monitor,
    Problems,
}

struct OpenTab {
    rel_path: String,
    content: String,
    dirty: bool,
}

struct SdkConfig {
    cpu_freq_mhz: u32,
    flash_size: String,
    freertos_hz: u32,
    log_level: String,
    enable_wifi: bool,
    enable_ble: bool,
    partition_table: String,
}

#[derive(Clone, PartialEq, Eq)]
enum EspPhase {
    Ready,
    NeedsInstall,
    NeedsTools,
    MissingDeps(Vec<String>),
    Cloning,
    InstallingTools,
    Failed(String),
}

enum EspEvent {
    Phase(EspPhase, f32, String),
    Progress(f32),
    Line(String),
    Finished(Result<PathBuf, String>),
}

enum EspBannerAction {
    None,
    InstallOrSetup,
    Cancel,
    InstallDeps,
    SaveCustomPath,
    Rescan,
    FixUsb,
    DismissUsb,
}

fn saved_idf_path_file() -> PathBuf {
    app_data_dir().join("esp_idf_path.txt")
}

fn managed_idf_dir() -> PathBuf {
    app_data_dir().join("esp-idf")
}

fn is_valid_idf_dir(dir: &Path) -> bool {
    dir.join("export.sh").is_file() && dir.join("tools").join("idf.py").is_file()
}

fn push_if_valid_idf(list: &mut Vec<PathBuf>, p: PathBuf) {
    if is_valid_idf_dir(&p) && !list.contains(&p) {
        list.push(p);
    }
}

fn command_exists(name: &str) -> bool {
    Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {} >/dev/null 2>&1", shell_quote(name)))
        .status()
        .is_ok_and(|s| s.success())
}

fn missing_esp_prereqs() -> Vec<String> {
    let mut missing = Vec::new();
    for tool in ["git", "python3", "cmake", "ninja", "flex", "bison", "gperf"] {
        if !command_exists(tool) {
            missing.push(tool.to_string());
        }
    }
    if command_exists("python3") {
        let has_venv = Command::new("python3")
            .arg("-c")
            .arg("import venv, ensurepip")
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        if !has_venv {
            missing.push(String::from("python3-venv"));
        }
    }
    missing
}

fn idf_tools_installed() -> bool {
    let root = std::env::var("IDF_TOOLS_PATH")
        .ok()
        .filter(|s| !s.trim().is_empty())
        .map(PathBuf::from)
        .or_else(|| {
            std::env::var("HOME")
                .ok()
                .map(|h| PathBuf::from(h).join(".espressif"))
        });
    let Some(root) = root else {
        return false;
    };
    let tools_dir = root.join("tools");
    let py_env = root.join("python_env");
    if !tools_dir.is_dir() || !py_env.is_dir() {
        return false;
    }
    fs::read_dir(&tools_dir)
        .ok()
        .is_some_and(|mut it| it.any(|e| e.ok().is_some_and(|en| en.path().is_dir())))
}

fn detect_esp_idf() -> (Option<PathBuf>, bool) {
    let in_path = command_exists("idf.py");
    let mut candidates = Vec::new();

    if let Ok(saved) = fs::read_to_string(saved_idf_path_file()) {
        let p = PathBuf::from(saved.trim());
        if !saved.trim().is_empty() {
            push_if_valid_idf(&mut candidates, p);
        }
    }

    if let Ok(env_path) = std::env::var("IDF_PATH") {
        if !env_path.trim().is_empty() {
            push_if_valid_idf(&mut candidates, PathBuf::from(env_path.trim()));
        }
    }

    push_if_valid_idf(&mut candidates, managed_idf_dir());

    if let Ok(home) = std::env::var("HOME") {
        let h = PathBuf::from(home);
        push_if_valid_idf(&mut candidates, h.join("esp").join("esp-idf"));
        push_if_valid_idf(&mut candidates, h.join(".espressif").join("esp-idf"));

        let esp_root = h.join("esp");
        if let Ok(entries) = fs::read_dir(&esp_root) {
            let mut dirs: Vec<PathBuf> = entries
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect();
            dirs.sort();
            dirs.reverse();
            for d in dirs {
                push_if_valid_idf(&mut candidates, d.join("esp-idf"));
                push_if_valid_idf(&mut candidates, d);
            }
        }
    }

    push_if_valid_idf(&mut candidates, PathBuf::from("/opt/esp-idf"));
    push_if_valid_idf(&mut candidates, PathBuf::from("/opt/esp/esp-idf"));

    (candidates.into_iter().next(), in_path)
}

fn os_username() -> String {
    Command::new("id")
        .arg("-un")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| std::env::var("USER").ok())
        .unwrap_or_default()
}

fn upsert_sdkconfig(existing: &str, updates: &[(&str, String)]) -> String {
    let mut out: Vec<String> = Vec::new();
    let mut seen = vec![false; updates.len()];

    for line in existing.lines() {
        let mut replaced = false;
        for (idx, (key, val)) in updates.iter().enumerate() {
            let eq_prefix = format!("{key}=");
            let unset_line = format!("# {key} is not set");
            if line.starts_with(&eq_prefix) || line.trim() == unset_line {
                out.push(val.clone());
                seen[idx] = true;
                replaced = true;
                break;
            }
        }
        if !replaced {
            out.push(line.to_string());
        }
    }

    for (idx, (_, val)) in updates.iter().enumerate() {
        if !seen[idx] {
            out.push(val.clone());
        }
    }

    let mut joined = out.join("\n");
    joined.push('\n');
    joined
}

struct EspBootstrapper {
    idf_dir: Option<PathBuf>,
    in_path: bool,
    tools_ready: bool,
    phase: EspPhase,
    progress: f32,
    status_text: String,
    branch_input: String,
    custom_path_input: String,
    rx: Option<Receiver<EspEvent>>,
    cancel_flag: Arc<AtomicBool>,
    handle: Option<thread::JoinHandle<()>>,
}

impl EspBootstrapper {
    fn new() -> Self {
        let mut s = Self {
            idf_dir: None,
            in_path: false,
            tools_ready: false,
            phase: EspPhase::NeedsInstall,
            progress: 0.0,
            status_text: String::new(),
            branch_input: String::new(),
            custom_path_input: String::new(),
            rx: None,
            cancel_flag: Arc::new(AtomicBool::new(false)),
            handle: None,
        };
        s.detect();
        s
    }

    fn is_busy(&self) -> bool {
        matches!(self.phase, EspPhase::Cloning | EspPhase::InstallingTools)
    }

    fn is_ready(&self) -> bool {
        matches!(self.phase, EspPhase::Ready)
    }

    fn detect(&mut self) {
        let (dir, in_path) = detect_esp_idf();
        let tools_ready = in_path || idf_tools_installed();
        self.idf_dir = dir.clone();
        self.in_path = in_path;
        self.tools_ready = tools_ready;

        if let Some(d) = &dir {
            self.custom_path_input = d.display().to_string();
        }

        if in_path {
            self.phase = EspPhase::Ready;
            self.progress = 1.0;
            self.status_text = String::from("idf.py is active in environment.");
        } else if let Some(d) = dir {
            if tools_ready {
                self.phase = EspPhase::Ready;
                self.progress = 1.0;
                self.status_text = format!("Detected ESP-IDF at {}", d.display());
            } else {
                self.phase = EspPhase::NeedsTools;
                self.progress = 0.35;
                self.status_text = format!(
                    "Found ESP-IDF at {}, but compilers/venv tools are missing.",
                    d.display()
                );
            }
        } else {
            let missing = missing_esp_prereqs();
            if missing.is_empty() {
                self.phase = EspPhase::NeedsInstall;
                self.progress = 0.0;
                self.status_text =
                    String::from("ESP-IDF not found. Click Install to set it up inside app data.");
            } else {
                self.phase = EspPhase::MissingDeps(missing.clone());
                self.progress = 0.0;
                self.status_text = format!(
                    "Missing system build tools: {}",
                    missing.join(", ")
                );
            }
        }
    }

    fn export_script_path(&self) -> Option<PathBuf> {
        self.idf_dir
            .as_ref()
            .map(|d| d.join("export.sh"))
            .filter(|p| p.is_file())
    }

    fn start_setup(&mut self, target: &str, ctx: &egui::Context, log: &mut String) {
        if self.is_busy() || self.rx.is_some() {
            return;
        }
        let missing = missing_esp_prereqs();
        if !missing.is_empty() {
            self.phase = EspPhase::MissingDeps(missing.clone());
            self.status_text = format!("Missing system build tools: {}", missing.join(", "));
            append_bounded(
                log,
                &format!(
                    "[ESP SETUP] Install required build packages first: {}\n",
                    missing.join(", ")
                ),
                MAX_LOG_BYTES,
            );
            return;
        }

        let target_dir = self.idf_dir.clone().unwrap_or_else(managed_idf_dir);
        let branch = self.branch_input.trim().to_string();
        let target_chip = target.to_string();

        self.cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel = Arc::clone(&self.cancel_flag);
        let (tx, rx) = mpsc::channel();
        let ctx_c = ctx.clone();

        self.phase = if is_valid_idf_dir(&target_dir) {
            EspPhase::InstallingTools
        } else {
            EspPhase::Cloning
        };
        self.progress = if is_valid_idf_dir(&target_dir) {
            0.40
        } else {
            0.05
        };
        self.status_text = format!("Setting up ESP-IDF for {target_chip}...");
        append_bounded(
            log,
            &format!(
                "[ESP SETUP] Target dir: {} | Chip: {target_chip}\n",
                target_dir.display()
            ),
            MAX_LOG_BYTES,
        );

        let handle = thread::spawn(move || {
            let res = run_esp_install_worker(&target_dir, &branch, &target_chip, &cancel, &tx, &ctx_c);
            let _ = tx.send(EspEvent::Finished(res));
            ctx_c.request_repaint();
        });

        self.rx = Some(rx);
        self.handle = Some(handle);
    }

    fn request_cancel(&mut self) {
        if self.is_busy() {
            self.cancel_flag.store(true, Ordering::Relaxed);
            self.status_text = String::from("Cancelling ESP-IDF setup...");
        }
    }

    fn poll(&mut self, ctx: &egui::Context, log: &mut String) {
        let mut events = Vec::new();
        if let Some(rx) = &self.rx {
            while let Ok(ev) = rx.try_recv() {
                events.push(ev);
            }
        }

        for ev in events {
            match ev {
                EspEvent::Phase(phase, pct, status) => {
                    self.phase = phase;
                    self.progress = pct.clamp(0.0, 1.0);
                    self.status_text = status;
                }
                EspEvent::Progress(pct) => {
                    if pct > self.progress {
                        self.progress = pct.clamp(0.0, 0.99);
                    }
                }
                EspEvent::Line(line) => {
                    append_bounded(log, &line, MAX_LOG_BYTES);
                }
                EspEvent::Finished(res) => {
                    self.rx = None;
                    if let Some(h) = self.handle.take() {
                        let _ = h.join();
                    }
                    match res {
                        Ok(dir) => {
                            let _ = fs::create_dir_all(app_data_dir());
                            let _ = fs::write(saved_idf_path_file(), dir.display().to_string());
                            self.detect();
                            self.phase = EspPhase::Ready;
                            self.progress = 1.0;
                            self.status_text =
                                format!("ESP-IDF ready at {}", dir.display());
                            append_bounded(
                                log,
                                &format!("[ESP SETUP] Complete ({})\n", dir.display()),
                                MAX_LOG_BYTES,
                            );
                        }
                        Err(err) => {
                            self.phase = EspPhase::Failed(err.clone());
                            self.status_text = err.clone();
                            append_bounded(log, &format!("[ESP ERR] {err}\n"), MAX_LOG_BYTES);
                        }
                    }
                }
            }
        }

        if self.is_busy() {
            ctx.request_repaint_after(Duration::from_millis(120));
        }
    }
}

impl Drop for EspBootstrapper {
    fn drop(&mut self) {
        self.cancel_flag.store(true, Ordering::Relaxed);
        if let Some(h) = self.handle.take() {
            let _ = h.join();
        }
    }
}

fn run_esp_install_worker(
    idf_dir: &Path,
    branch: &str,
    target_chip: &str,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<EspEvent>,
    ctx: &egui::Context,
) -> Result<PathBuf, String> {
    if !is_valid_idf_dir(idf_dir) {
        if let Some(parent) = idf_dir.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("Failed to create parent dir: {e}"))?;
        }
        let _ = tx.send(EspEvent::Phase(
            EspPhase::Cloning,
            0.08,
            String::from("Cloning ESP-IDF repository (this can take several minutes)..."),
        ));
        ctx.request_repaint();

        let mut git_cmd = Command::new("git");
        git_cmd
            .arg("clone")
            .arg("--progress")
            .arg("--depth")
            .arg("1")
            .arg("--recursive")
            .arg("--shallow-submodules");
        if !branch.is_empty() {
            git_cmd.arg("-b").arg(branch);
        }
        git_cmd
            .arg("https://github.com/espressif/esp-idf.git")
            .arg(idf_dir);

        let mut pct = 0.10_f32;
        run_esp_child(git_cmd, cancel, tx, ctx, |line| {
            let low = line.to_ascii_lowercase();
            if low.contains("receiving objects") || low.contains("submodule") {
                pct = (pct + 0.02).min(0.46);
                let _ = tx.send(EspEvent::Progress(pct));
            }
        })?;

        if !is_valid_idf_dir(idf_dir) {
            return Err(format!(
                "ESP-IDF clone finished, but export.sh/tools/idf.py missing in {}.",
                idf_dir.display()
            ));
        }
    }

    let _ = tx.send(EspEvent::Phase(
        EspPhase::InstallingTools,
        0.50,
        format!("Installing ESP-IDF compilers & Python environment for {target_chip}..."),
    ));
    ctx.request_repaint();

    let mut inst_cmd = Command::new("bash");
    inst_cmd
        .arg(idf_dir.join("install.sh"))
        .arg(target_chip)
        .current_dir(idf_dir);

    let mut pct = 0.52_f32;
    run_esp_child(inst_cmd, cancel, tx, ctx, |line| {
        let low = line.to_ascii_lowercase();
        if low.contains("downloading") || low.contains("installing") {
            pct = (pct + 0.03).min(0.90);
            let _ = tx.send(EspEvent::Progress(pct));
        } else if low.contains("python") || low.contains("virtualenv") {
            pct = pct.max(0.84);
            let _ = tx.send(EspEvent::Progress(pct));
        } else if low.contains("all done") {
            let _ = tx.send(EspEvent::Progress(0.98));
        }
    })?;

    Ok(idf_dir.to_path_buf())
}

fn run_esp_child(
    mut cmd: Command,
    cancel: &Arc<AtomicBool>,
    tx: &Sender<EspEvent>,
    ctx: &egui::Context,
    mut on_line: impl FnMut(&str),
) -> Result<(), String> {
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child: Child = cmd
        .spawn()
        .map_err(|e| format!("Failed to launch process: {e}"))?;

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
            let _ = tx.send(EspEvent::Line(format!("{line}\n")));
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
            Ok(None) => thread::sleep(Duration::from_millis(80)),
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
        let _ = tx.send(EspEvent::Line(format!("{line}\n")));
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

pub struct EspIdfWorkspace {
    user: String,
    project_dir: PathBuf,
    files: Vec<String>,
    tabs: Vec<OpenTab>,
    active_tab: Option<usize>,
    show_menuconfig_tab: bool,
    new_file_name: String,
    activity: Activity,
    bottom_tab: BottomTab,
    target: String,
    sdk: SdkConfig,
    search_text: String,
    athena: AthenaPanel,
    pinout: PinoutPanel,
    build_log: String,
    serial_log: String,
    problems: Vec<String>,
    serial: SerialManager,
    cmd: CommandRunner,
    esp_boot: EspBootstrapper,
    pending_rescan: bool,
    usb_perm_error: bool,
}

impl EspIdfWorkspace {
    pub fn new(user: &str) -> Self {
        let project_dir = ares_home_dir().join("EspIdfProject");
        let root_cmake = "cmake_minimum_required(VERSION 3.16)\ninclude($ENV{IDF_PATH}/tools/cmake/project.cmake)\nproject(ares_esp_app)\n";
        let main_cmake = "idf_component_register(SRCS \"main.c\" INCLUDE_DIRS \".\")\n";
        let main_c = "#include <stdio.h>\n#include \"freertos/FreeRTOS.h\"\n#include \"freertos/task.h\"\n\nvoid app_main(void) {\n    printf(\"ARES ESP-IDF Ready\\n\");\n    while (1) {\n        vTaskDelay(pdMS_TO_TICKS(1000));\n    }\n}\n";
        let sdkconfig = "# ARES IDE initial sdkconfig\nCONFIG_IDF_TARGET=\"esp32s3\"\nCONFIG_ESP_DEFAULT_CPU_FREQ_MHZ=240\nCONFIG_ESPTOOLPY_FLASHSIZE=\"8MB\"\nCONFIG_FREERTOS_HZ=1000\nCONFIG_LOG_DEFAULT_LEVEL=3\nCONFIG_LOG_DEFAULT_LEVEL_INFO=y\nCONFIG_ESP_WIFI_ENABLED=y\nCONFIG_BT_ENABLED=y\n";

        let _ = ensure_project_files(
            &project_dir,
            &[
                ("CMakeLists.txt", root_cmake),
                ("main/CMakeLists.txt", main_cmake),
                ("main/main.c", main_c),
                ("sdkconfig", sdkconfig),
            ],
        );

        let files = list_project_files(&project_dir);
        let initial_c = fs::read_to_string(project_dir.join("main/main.c"))
            .unwrap_or_else(|_| main_c.to_string());

        let esp_boot = EspBootstrapper::new();
        let init_log = format!("[ESP-IDF Studio] {}\n", esp_boot.status_text);

        Self {
            user: user.to_string(),
            project_dir,
            files,
            tabs: vec![OpenTab {
                rel_path: String::from("main/main.c"),
                content: initial_c,
                dirty: false,
            }],
            active_tab: Some(0),
            show_menuconfig_tab: false,
            new_file_name: String::new(),
            activity: Activity::Explorer,
            bottom_tab: BottomTab::Terminal,
            target: String::from("esp32s3"),
            sdk: SdkConfig {
                cpu_freq_mhz: 240,
                flash_size: String::from("8MB"),
                freertos_hz: 1000,
                log_level: String::from("Info"),
                enable_wifi: true,
                enable_ble: true,
                partition_table: String::from("Single factory (no OTA)"),
            },
            search_text: String::new(),
            athena: AthenaPanel::new("ESP-IDF"),
            pinout: PinoutPanel::new(true),
            build_log: init_log,
            serial_log: String::new(),
            problems: Vec::new(),
            serial: SerialManager::new(115200),
            cmd: CommandRunner::new(),
            esp_boot,
            pending_rescan: false,
            usb_perm_error: false,
        }
    }

    fn open_file(&mut self, rel: &str) {
        self.show_menuconfig_tab = false;
        if let Some(pos) = self.tabs.iter().position(|t| t.rel_path == rel) {
            self.active_tab = Some(pos);
            return;
        }
        let path = self.project_dir.join(rel);
        match fs::read_to_string(&path) {
            Ok(content) => {
                self.tabs.push(OpenTab {
                    rel_path: rel.to_string(),
                    content,
                    dirty: false,
                });
                self.active_tab = Some(self.tabs.len() - 1);
            }
            Err(e) => append_bounded(
                &mut self.build_log,
                &format!("[ERR] Cannot read {rel}: {e}\n"),
                MAX_LOG_BYTES,
            ),
        }
    }

    fn save_all(&mut self) {
        for tab in &mut self.tabs {
            let path = self.project_dir.join(&tab.rel_path);
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            match fs::write(&path, &tab.content) {
                Ok(_) => tab.dirty = false,
                Err(e) => append_bounded(
                    &mut self.build_log,
                    &format!("[ERR] Failed to save {}: {e}\n", tab.rel_path),
                    MAX_LOG_BYTES,
                ),
            }
        }
        append_bounded(
            &mut self.build_log,
            "[SAVE] All open files saved.\n",
            MAX_LOG_BYTES,
        );
    }

    fn save_sdkconfig(&mut self) {
        let path = self.project_dir.join("sdkconfig");
        let existing = fs::read_to_string(&path).unwrap_or_default();

        let level_num = match self.sdk.log_level.as_str() {
            "None" => 0,
            "Error" => 1,
            "Warn" => 2,
            "Info" => 3,
            "Debug" => 4,
            "Verbose" => 5,
            _ => 3,
        };
        let level_entry = |name: &str| {
            let key = format!("CONFIG_LOG_DEFAULT_LEVEL_{name}");
            if self.sdk.log_level.eq_ignore_ascii_case(name) {
                format!("{key}=y")
            } else {
                format!("# {key} is not set")
            }
        };

        let updates = vec![
            (
                "CONFIG_IDF_TARGET",
                format!("CONFIG_IDF_TARGET=\"{}\"", self.target),
            ),
            (
                "CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ",
                format!("CONFIG_ESP_DEFAULT_CPU_FREQ_MHZ={}", self.sdk.cpu_freq_mhz),
            ),
            (
                "CONFIG_ESPTOOLPY_FLASHSIZE",
                format!("CONFIG_ESPTOOLPY_FLASHSIZE=\"{}\"", self.sdk.flash_size),
            ),
            (
                "CONFIG_FREERTOS_HZ",
                format!("CONFIG_FREERTOS_HZ={}", self.sdk.freertos_hz),
            ),
            (
                "CONFIG_LOG_DEFAULT_LEVEL",
                format!("CONFIG_LOG_DEFAULT_LEVEL={level_num}"),
            ),
            ("CONFIG_LOG_DEFAULT_LEVEL_NONE", level_entry("NONE")),
            ("CONFIG_LOG_DEFAULT_LEVEL_ERROR", level_entry("ERROR")),
            ("CONFIG_LOG_DEFAULT_LEVEL_WARN", level_entry("WARN")),
            ("CONFIG_LOG_DEFAULT_LEVEL_INFO", level_entry("INFO")),
            ("CONFIG_LOG_DEFAULT_LEVEL_DEBUG", level_entry("DEBUG")),
            ("CONFIG_LOG_DEFAULT_LEVEL_VERBOSE", level_entry("VERBOSE")),
            (
                "CONFIG_ESP_WIFI_ENABLED",
                if self.sdk.enable_wifi {
                    String::from("CONFIG_ESP_WIFI_ENABLED=y")
                } else {
                    String::from("# CONFIG_ESP_WIFI_ENABLED is not set")
                },
            ),
            (
                "CONFIG_BT_ENABLED",
                if self.sdk.enable_ble {
                    String::from("CONFIG_BT_ENABLED=y")
                } else {
                    String::from("# CONFIG_BT_ENABLED is not set")
                },
            ),
            (
                "CONFIG_PARTITION_TABLE_SINGLE_APP",
                if self.sdk.partition_table.starts_with("Single") {
                    String::from("CONFIG_PARTITION_TABLE_SINGLE_APP=y")
                } else {
                    String::from("# CONFIG_PARTITION_TABLE_SINGLE_APP is not set")
                },
            ),
            (
                "CONFIG_PARTITION_TABLE_TWO_OTA",
                if self.sdk.partition_table.starts_with("Two") {
                    String::from("CONFIG_PARTITION_TABLE_TWO_OTA=y")
                } else {
                    String::from("# CONFIG_PARTITION_TABLE_TWO_OTA is not set")
                },
            ),
        ];

        let updated = upsert_sdkconfig(&existing, &updates);
        match fs::write(&path, &updated) {
            Ok(_) => {
                append_bounded(
                    &mut self.build_log,
                    &format!("[SDK] Updated {} (preserved existing keys)\n", path.display()),
                    MAX_LOG_BYTES,
                );
                if let Some(tab) = self.tabs.iter_mut().find(|t| t.rel_path == "sdkconfig") {
                    tab.content = updated;
                    tab.dirty = false;
                }
            }
            Err(e) => append_bounded(
                &mut self.build_log,
                &format!("[ERR] sdkconfig write failed: {e}\n"),
                MAX_LOG_BYTES,
            ),
        }
    }

    fn run_idf(&mut self, args: &str, ctx: &egui::Context) {
        self.save_all();
        if self.esp_boot.is_busy() {
            append_bounded(
                &mut self.build_log,
                "[WAIT] ESP-IDF setup is still running.\n",
                MAX_LOG_BYTES,
            );
            self.bottom_tab = BottomTab::Terminal;
            return;
        }
        if !self.esp_boot.is_ready() {
            let target = self.target.clone();
            self.esp_boot.start_setup(&target, ctx, &mut self.build_log);
            self.bottom_tab = BottomTab::Terminal;
            return;
        }

        self.problems.clear();
        self.usb_perm_error = false;
        self.bottom_tab = BottomTab::Terminal;

        let shell_cmd = if self.esp_boot.in_path {
            format!("idf.py {args}")
        } else if let Some(export_path) = self.esp_boot.export_script_path() {
            let export_q = shell_quote(&export_path.to_string_lossy());
            let inner = format!(
                "source {export_q} >/tmp/ares_idf_env.log 2>&1 || {{ cat /tmp/ares_idf_env.log >&2; rm -f /tmp/ares_idf_env.log; exit 1; }}; rm -f /tmp/ares_idf_env.log; idf.py {args}"
            );
            format!("bash -c {}", shell_quote(&inner))
        } else {
            format!("idf.py {args}")
        };

        self.cmd
            .run_shell(shell_cmd, Some(self.project_dir.clone()), ctx, &mut self.build_log);
    }

    fn install_system_deps(&mut self, ctx: &egui::Context) {
        let cmd = "pkexec sh -c 'apt-get update && apt-get install -y git wget flex bison gperf python3 python3-pip python3-venv cmake ninja-build ccache libffi-dev libssl-dev dfu-util libusb-1.0-0'";
        self.pending_rescan = true;
        self.bottom_tab = BottomTab::Terminal;
        self.cmd
            .run_shell(cmd.to_string(), None, ctx, &mut self.build_log);
    }

    fn fix_usb_permissions(&mut self, ctx: &egui::Context) {
        let user = os_username();
        if user.is_empty() || user == "root" {
            append_bounded(
                &mut self.build_log,
                "[ERR] Could not determine non-root Linux username for dialout group.\n",
                MAX_LOG_BYTES,
            );
            return;
        }
        let cmd = format!(
            "pkexec sh -c 'usermod -aG dialout \"$1\"' _ {} && echo '[PERM] Added {} to dialout. Log out and back in once for USB access to apply.'",
            shell_quote(&user),
            user
        );
        self.bottom_tab = BottomTab::Terminal;
        self.cmd.run_shell(cmd, None, ctx, &mut self.build_log);
    }

    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let mut go_hub = false;

        self.esp_boot.poll(ctx, &mut self.build_log);
        self.athena.poll(ctx);
        self.serial.auto_poll(ctx, &mut self.build_log);
        self.serial.poll(&mut self.serial_log);
        let (lines, done) = self.cmd.poll(&mut self.build_log);
        for l in lines {
            let low = l.to_ascii_lowercase();
            if low.contains("error:") || low.contains("warning:") {
                self.problems.push(l.trim().to_string());
            }
            if low.contains("permission denied") && low.contains("/dev/tty") {
                self.usb_perm_error = true;
            }
            if low.contains("errno 16") || low.contains("device or resource busy") {
                append_bounded(
                    &mut self.build_log,
                    "[HINT] Port is busy — close other serial monitors (Arduino IDE / VS Code) or replug USB.\n",
                    MAX_LOG_BYTES,
                );
            }
            if low.contains("[perm] added") && low.contains("dialout") {
                self.usb_perm_error = false;
            }
        }
        if done.is_some() && self.pending_rescan {
            self.pending_rescan = false;
            self.esp_boot.detect();
        }

        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save_all();
        }

        let busy_setup = self.esp_boot.is_busy();

        egui::TopBottomPanel::top("esp_top")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_CARD)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(10.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("← Hub").clicked() {
                        go_hub = true;
                    }
                    ui.label(
                        egui::RichText::new("ESP-IDF Studio")
                            .color(theme::ESP_RED)
                            .strong(),
                    );
                    ui.separator();

                    egui::ComboBox::from_id_salt("esp_target")
                        .selected_text(&self.target)
                        .width(86.0)
                        .show_ui(ui, |ui| {
                            for &t in TARGETS {
                                ui.selectable_value(&mut self.target, t.to_string(), t);
                            }
                        });
                    ui.add_enabled_ui(!busy_setup && !self.cmd.is_running(), |ui| {
                        if ui.small_button("Set Target").clicked() {
                            let t = self.target.clone();
                            self.run_idf(&format!("set-target {t}"), ctx);
                        }
                    });

                    ui.separator();
                    self.serial.port_selector_ui(ui, "esp_port", 170.0, &mut self.build_log);
                    egui::ComboBox::from_id_salt("esp_baud")
                        .selected_text(self.serial.baud_rate.to_string())
                        .width(74.0)
                        .show_ui(ui, |ui| {
                            for &b in &[115200, 460800, 921600] {
                                ui.selectable_value(&mut self.serial.baud_rate, b, b.to_string());
                            }
                        });

                    ui.separator();
                    if ui.button("⚙ menuconfig").clicked() {
                        self.show_menuconfig_tab = true;
                    }
                    ui.add_enabled_ui(!busy_setup && !self.cmd.is_running(), |ui| {
                        if theme::accent_button(ui, "🔨 Build", theme::ESP_RED).clicked() {
                            self.run_idf("build", ctx);
                        }
                        if theme::accent_button(ui, "⚡ Flash", theme::CYAN).clicked() {
                            if self.serial.ports.is_empty()
                                || self.serial.selected_port == NO_PORTS
                            {
                                append_bounded(
                                    &mut self.build_log,
                                    "[ERR] No serial port selected. Plug in your ESP board and click Refresh (⟳).\n",
                                    MAX_LOG_BYTES,
                                );
                                self.bottom_tab = BottomTab::Terminal;
                            } else {
                                self.serial.disconnect(&mut self.serial_log);
                                let p = shell_quote(&self.serial.selected_port);
                                let b = self.serial.baud_rate;
                                self.run_idf(&format!("-p {p} -b {b} flash"), ctx);
                            }
                        }
                        if ui.button("🧹 Fullclean").clicked() {
                            self.run_idf("fullclean", ctx);
                        }
                    });
                    if ui.button("🖥 Monitor").clicked() {
                        self.bottom_tab = BottomTab::Monitor;
                        if !self.serial.is_active() {
                            self.serial.connect(ctx, &mut self.serial_log);
                        }
                    }
                    if ui.selectable_label(self.pinout.visible, "🔌 Pinout").clicked() {
    self.pinout.visible = !self.pinout.visible;
}
                });
            });

        // In-app ESP-IDF detection / installer / USB permission banner
        let show_banner = !self.esp_boot.is_ready() || self.usb_perm_error;
        let mut banner_action = EspBannerAction::None;

        if show_banner {
            let phase_snap = self.esp_boot.phase.clone();
            let status_snap = self.esp_boot.status_text.clone();
            let prog_snap = self.esp_boot.progress;

            egui::TopBottomPanel::top("esp_setup_banner")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(28, 19, 22))
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
                )
                .show(ctx, |ui| {
                    if !self.esp_boot.is_ready() {
                        ui.horizontal(|ui| match phase_snap {
                            EspPhase::Cloning | EspPhase::InstallingTools => {
                                ui.label(
                                    egui::RichText::new(&status_snap)
                                        .color(theme::CYAN)
                                        .small(),
                                );
                                let bar_w = (ui.available_width() - 90.0).max(120.0);
                                ui.add_sized(
                                    [bar_w, 16.0],
                                    egui::ProgressBar::new(prog_snap)
                                        .text(format!("{}%", (prog_snap * 100.0).round() as u32))
                                        .animate(true),
                                );
                                if ui.small_button("Cancel").clicked() {
                                    banner_action = EspBannerAction::Cancel;
                                }
                            }
                            EspPhase::MissingDeps(_) => {
                                ui.label(
                                    egui::RichText::new(&status_snap)
                                        .color(theme::AMBER_WARN)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Re-scan").clicked() {
                                            banner_action = EspBannerAction::Rescan;
                                        }
                                        if ui.small_button("Install Build Deps").clicked() {
                                            banner_action = EspBannerAction::InstallDeps;
                                        }
                                    },
                                );
                            }
                            EspPhase::NeedsInstall => {
                                ui.label(
                                    egui::RichText::new(&status_snap)
                                        .color(theme::AMBER_WARN)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button(format!("Install ESP-IDF ({})", self.target))
                                            .clicked()
                                        {
                                            banner_action = EspBannerAction::InstallOrSetup;
                                        }
                                        if ui.small_button("Re-scan").clicked() {
                                            banner_action = EspBannerAction::Rescan;
                                        }
                                    },
                                );
                            }
                            EspPhase::NeedsTools => {
                                ui.label(
                                    egui::RichText::new(&status_snap)
                                        .color(theme::AMBER_WARN)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui
                                            .small_button(format!("Install Tools ({})", self.target))
                                            .clicked()
                                        {
                                            banner_action = EspBannerAction::InstallOrSetup;
                                        }
                                        if ui.small_button("Re-scan").clicked() {
                                            banner_action = EspBannerAction::Rescan;
                                        }
                                    },
                                );
                            }
                            EspPhase::Failed(_) => {
                                ui.label(
                                    egui::RichText::new(format!("ESP-IDF setup failed: {status_snap}"))
                                        .color(theme::RED_ERR)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Retry Setup").clicked() {
                                            banner_action = EspBannerAction::InstallOrSetup;
                                        }
                                        if ui.small_button("Re-scan").clicked() {
                                            banner_action = EspBannerAction::Rescan;
                                        }
                                    },
                                );
                            }
                            EspPhase::Ready => {}
                        });

                        if !busy_setup {
                            ui.horizontal(|ui| {
                                ui.label(
                                    egui::RichText::new("Existing ESP-IDF path:")
                                        .small()
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.esp_boot.custom_path_input)
                                        .hint_text("~/esp/esp-idf")
                                        .desired_width(240.0),
                                );
                                if ui.small_button("Use Path").clicked() {
                                    banner_action = EspBannerAction::SaveCustomPath;
                                }
                                ui.separator();
                                ui.label(
                                    egui::RichText::new("Branch/tag (optional):")
                                        .small()
                                        .color(theme::TEXT_MUTED),
                                );
                                ui.add(
                                    egui::TextEdit::singleline(&mut self.esp_boot.branch_input)
                                        .hint_text("default branch")
                                        .desired_width(120.0),
                                );
                            });
                        }
                    }

                    if self.usb_perm_error {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Linux blocked access to the USB serial port (dialout group required).",
                                )
                                .color(theme::AMBER_WARN)
                                .small(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        banner_action = EspBannerAction::DismissUsb;
                                    }
                                    if ui.small_button("Fix USB Permissions").clicked() {
                                        banner_action = EspBannerAction::FixUsb;
                                    }
                                },
                            );
                        });
                    }
                });
        }

        match banner_action {
            EspBannerAction::None => {}
            EspBannerAction::InstallOrSetup => {
                let target = self.target.clone();
                self.esp_boot.start_setup(&target, ctx, &mut self.build_log);
                self.bottom_tab = BottomTab::Terminal;
            }
            EspBannerAction::Cancel => self.esp_boot.request_cancel(),
            EspBannerAction::InstallDeps => self.install_system_deps(ctx),
            EspBannerAction::SaveCustomPath => {
                let p = PathBuf::from(self.esp_boot.custom_path_input.trim());
                if is_valid_idf_dir(&p) {
                    let _ = fs::create_dir_all(app_data_dir());
                    let _ = fs::write(saved_idf_path_file(), p.display().to_string());
                    self.esp_boot.detect();
                    append_bounded(
                        &mut self.build_log,
                        &format!("[ESP] Using ESP-IDF at {}\n", p.display()),
                        MAX_LOG_BYTES,
                    );
                } else {
                    append_bounded(
                        &mut self.build_log,
                        &format!(
                            "[ERR] '{}' does not contain export.sh and tools/idf.py.\n",
                            p.display()
                        ),
                        MAX_LOG_BYTES,
                    );
                }
            }
            EspBannerAction::Rescan => {
                self.esp_boot.detect();
                append_bounded(
                    &mut self.build_log,
                    &format!("[ESP] Re-scan: {}\n", self.esp_boot.status_text),
                    MAX_LOG_BYTES,
                );
            }
            EspBannerAction::FixUsb => self.fix_usb_permissions(ctx),
            EspBannerAction::DismissUsb => self.usb_perm_error = false,
        }

        egui::TopBottomPanel::bottom("esp_status")
            .frame(
                egui::Frame::none()
                    .fill(egui::Color32::from_rgb(138, 36, 36))
                    .inner_margin(egui::Margin::symmetric(10.0, 3.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "ESP-IDF  |  Target: {}  |  Flash: {}  |  Port: {}  |  Problems: {}  |  {}",
                            self.target,
                            self.sdk.flash_size,
                            self.serial.selected_port,
                            self.problems.len(),
                            self.user
                        ))
                        .color(egui::Color32::WHITE)
                        .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let txt = if busy_setup {
                            "Setting up ESP-IDF..."
                        } else if self.cmd.is_running() {
                            "Running..."
                        } else if self.esp_boot.is_ready() {
                            "Ready"
                        } else {
                            "Setup needed"
                        };
                        ui.label(
                            egui::RichText::new(txt)
                                .color(egui::Color32::WHITE)
                                .small()
                                .strong(),
                        );
                    });
                });
            });

        egui::SidePanel::left("esp_activity")
            .resizable(false)
            .exact_width(46.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    for (act, icon, tip) in [
                        (Activity::Explorer, "📁", "Project Explorer"),
                        (Activity::Search, "🔍", "Search Files"),
                        (Activity::SdkConfig, "⚙", "SDK Configuration (menuconfig)"),
                        (Activity::Ai, "✦", "Athena AI (BYOK)"),
                    ] {
                        if ui
                            .selectable_label(
                                self.activity == act,
                                egui::RichText::new(icon).size(18.0),
                            )
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.activity = act;
                            if act == Activity::SdkConfig {
                                self.show_menuconfig_tab = true;
                            }
                        }
                        ui.add_space(6.0);
                    }
                });
            });

        egui::SidePanel::left("esp_sidebar")
            .default_width(240.0)
            .show(ctx, |ui| match self.activity {
                Activity::Explorer => {
                    ui.horizontal(|ui| {
                        ui.strong("EXPLORER");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.small_button("⟳").on_hover_text("Refresh tree").clicked() {
                                self.files = list_project_files(&self.project_dir);
                            }
                            if ui.small_button("Save").clicked() {
                                self.save_all();
                            }
                        });
                    });
                    ui.separator();
                    ui.label(
                        egui::RichText::new("EspIdfProject")
                            .strong()
                            .color(theme::TEXT_MUTED),
                    );

                    let mut clicked_file: Option<String> = None;
                    for f in &self.files {
                        let is_active = !self.show_menuconfig_tab
                            && self
                                .active_tab
                                .and_then(|i| self.tabs.get(i))
                                .is_some_and(|t| t.rel_path == *f);
                        if ui.selectable_label(is_active, format!("  {f}")).clicked() {
                            clicked_file = Some(f.clone());
                        }
                    }
                    if let Some(f) = clicked_file {
                        self.open_file(&f);
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.new_file_name)
                                .hint_text("main/sensor.c")
                                .desired_width(150.0),
                        );
                        if ui.button("+").clicked() && !self.new_file_name.trim().is_empty() {
                            let rel = self.new_file_name.trim().to_string();
                            let full = self.project_dir.join(&rel);
                            if let Some(p) = full.parent() {
                                let _ = fs::create_dir_all(p);
                            }
                            if fs::write(&full, "").is_ok() {
                                self.files = list_project_files(&self.project_dir);
                                self.open_file(&rel);
                                self.new_file_name.clear();
                            }
                        }
                    });
                }
                Activity::Search => {
                    ui.strong("SEARCH");
                    ui.separator();
                    ui.add(
                        egui::TextEdit::singleline(&mut self.search_text)
                            .hint_text("Search open tabs..."),
                    );
                    if !self.search_text.is_empty() {
                        let q = self.search_text.to_ascii_lowercase();
                        for (i, t) in self.tabs.iter().enumerate() {
                            for (ln, line) in t.content.lines().enumerate() {
                                if line.to_ascii_lowercase().contains(&q)
                                    && ui
                                        .small_button(format!(
                                            "{}:{} {}",
                                            t.rel_path,
                                            ln + 1,
                                            line.trim()
                                        ))
                                        .clicked()
                                {
                                    self.show_menuconfig_tab = false;
                                    self.active_tab = Some(i);
                                }
                            }
                        }
                    }
                }
                Activity::SdkConfig => {
                    ui.strong("SDK CONFIG");
                    ui.separator();
                    ui.label("Edit component options in the center tab.");
                    if ui.button("Open Menuconfig Tab").clicked() {
                        self.show_menuconfig_tab = true;
                    }
                    if ui.button("Save sdkconfig").clicked() {
                        self.save_sdkconfig();
                    }
                    ui.add_space(10.0);
                    ui.separator();
                    ui.strong("Toolchain");
                    ui.label(
                        egui::RichText::new(&self.esp_boot.status_text)
                            .small()
                            .color(theme::TEXT_MUTED),
                    );
                    if ui
                        .add_enabled(!busy_setup, egui::Button::new("Re-scan ESP-IDF").small())
                        .clicked()
                    {
                        self.esp_boot.detect();
                    }
                }
              Activity::Ai => {
                 let active_file = self
                     .active_tab
                     .and_then(|i| self.tabs.get(i))
                     .map(|t| (t.rel_path.as_str(), t.content.as_str()));
                 self.athena.show(
                     ui,
                     ctx,
                     "esp",
                     active_file,
                     Some(self.build_log.as_str()),
                     Some(self.target.as_str()),
                 );
             }
            });

        egui::TopBottomPanel::bottom("esp_bottom")
            .resizable(true)
            .default_height(210.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.bottom_tab, BottomTab::Terminal, "Build Terminal");
                    ui.selectable_value(&mut self.bottom_tab, BottomTab::Monitor, "Serial Monitor");
                    ui.selectable_value(
                        &mut self.bottom_tab,
                        BottomTab::Problems,
                        format!("Problems ({})", self.problems.len()),
                    );
                    ui.separator();
                    if self.bottom_tab == BottomTab::Monitor {
                        if ui
                            .button(if self.serial.is_active() {
                                "Disconnect"
                            } else {
                                "Connect"
                            })
                            .clicked()
                        {
                            if self.serial.is_active() {
                                self.serial.disconnect(&mut self.serial_log);
                            } else {
                                self.serial.connect(ctx, &mut self.serial_log);
                            }
                        }
                        let (c, s) = if self.serial.is_connected {
                            (theme::GREEN_OK, "Live")
                        } else {
                            (theme::TEXT_MUTED, "Idle")
                        };
                        theme::status_dot(ui, c, s);
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            match self.bottom_tab {
                                BottomTab::Terminal => self.build_log.clear(),
                                BottomTab::Monitor => self.serial_log.clear(),
                                BottomTab::Problems => self.problems.clear(),
                            }
                        }
                    });
                });
                ui.separator();

                match self.bottom_tab {
                    BottomTab::Terminal => {
                        egui::ScrollArea::vertical()
                            .id_salt("esp_build_scroll")
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.build_log)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .interactive(false),
                                );
                            });
                    }
                    BottomTab::Monitor => {
                        let h = (ui.available_height() - 32.0).max(40.0);
                        egui::ScrollArea::vertical()
                            .id_salt("esp_ser_scroll")
                            .max_height(h)
                            .stick_to_bottom(self.serial.auto_scroll)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.serial_log)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .interactive(false),
                                );
                            });
                        ui.add_space(4.0);
                        self.serial.send_bar(ui, &mut self.serial_log);
                    }
                    BottomTab::Problems => {
                        egui::ScrollArea::vertical()
                            .id_salt("esp_prob_scroll")
                            .show(ui, |ui| {
                                if self.problems.is_empty() {
                                    ui.label(
                                        egui::RichText::new("No warnings or errors captured yet.")
                                            .color(theme::TEXT_MUTED),
                                    );
                                } else {
                                    for p in &self.problems {
                                        let col = if p.to_ascii_lowercase().contains("error:") {
                                            theme::RED_ERR
                                        } else {
                                            theme::AMBER_WARN
                                        };
                                        ui.monospace(egui::RichText::new(p).color(col));
                                    }
                                }
                            });
                    }
                }
            });
        if self.pinout.visible {
    let board_kind = BoardKind::from_esp_target(&self.target);
    let active_code = self
        .active_tab
        .and_then(|i| self.tabs.get(i))
        .map(|t| t.content.as_str());
    egui::SidePanel::right("esp_pinout_panel")
        .default_width(250.0)
        .show(ctx, |ui| {
            self.pinout.show(ui, ctx, board_kind, active_code);
        });
}
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                for i in 0..self.tabs.len() {
                    let lbl = if self.tabs[i].dirty {
                        format!("{} *", self.tabs[i].rel_path)
                    } else {
                        self.tabs[i].rel_path.clone()
                    };
                    if ui
                        .selectable_label(
                            !self.show_menuconfig_tab && self.active_tab == Some(i),
                            lbl,
                        )
                        .clicked()
                    {
                        self.show_menuconfig_tab = false;
                        self.active_tab = Some(i);
                    }
                }
                if ui
                    .selectable_label(self.show_menuconfig_tab, "⚙ sdkconfig (GUI)")
                    .clicked()
                {
                    self.show_menuconfig_tab = true;
                }
            });
            ui.separator();

            if self.show_menuconfig_tab {
                egui::ScrollArea::vertical()
                    .id_salt("esp_menuconfig_scroll")
                    .show(ui, |ui| {
                        ui.heading("ESP-IDF Component Configuration");
                        ui.label(
                            egui::RichText::new(
                                "Updates matching keys in sdkconfig while preserving other ESP-IDF settings.",
                            )
                            .small()
                            .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(10.0);
                        egui::Grid::new("esp_sdk_grid")
                            .num_columns(2)
                            .spacing([20.0, 10.0])
                            .striped(true)
                            .show(ui, |ui| {
                                ui.label("CPU Frequency (MHz)");
                                egui::ComboBox::from_id_salt("sdk_cpu")
                                    .selected_text(format!("{} MHz", self.sdk.cpu_freq_mhz))
                                    .show_ui(ui, |ui| {
                                        for f in [80, 160, 240] {
                                            ui.selectable_value(
                                                &mut self.sdk.cpu_freq_mhz,
                                                f,
                                                format!("{f} MHz"),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("Flash Size");
                                egui::ComboBox::from_id_salt("sdk_flash")
                                    .selected_text(&self.sdk.flash_size)
                                    .show_ui(ui, |ui| {
                                        for s in ["2MB", "4MB", "8MB", "16MB"] {
                                            ui.selectable_value(
                                                &mut self.sdk.flash_size,
                                                s.to_string(),
                                                s,
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("FreeRTOS Tick Rate (Hz)");
                                egui::ComboBox::from_id_salt("sdk_rtos")
                                    .selected_text(self.sdk.freertos_hz.to_string())
                                    .show_ui(ui, |ui| {
                                        for hz in [100, 1000] {
                                            ui.selectable_value(
                                                &mut self.sdk.freertos_hz,
                                                hz,
                                                hz.to_string(),
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("Default Log Level");
                                egui::ComboBox::from_id_salt("sdk_log")
                                    .selected_text(&self.sdk.log_level)
                                    .show_ui(ui, |ui| {
                                        for l in ["None", "Error", "Warn", "Info", "Debug", "Verbose"]
                                        {
                                            ui.selectable_value(
                                                &mut self.sdk.log_level,
                                                l.to_string(),
                                                l,
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("Partition Table");
                                egui::ComboBox::from_id_salt("sdk_part")
                                    .selected_text(&self.sdk.partition_table)
                                    .show_ui(ui, |ui| {
                                        for p in ["Single factory (no OTA)", "Two OTA", "Custom CSV"]
                                        {
                                            ui.selectable_value(
                                                &mut self.sdk.partition_table,
                                                p.to_string(),
                                                p,
                                            );
                                        }
                                    });
                                ui.end_row();

                                ui.label("Wi-Fi Stack");
                                ui.checkbox(&mut self.sdk.enable_wifi, "Enable Wi-Fi");
                                ui.end_row();

                                ui.label("Bluetooth / BLE");
                                ui.checkbox(&mut self.sdk.enable_ble, "Enable BLE Controller");
                                ui.end_row();
                            });

                        ui.add_space(16.0);
                        if theme::accent_button(ui, "Save sdkconfig", theme::ESP_RED).clicked() {
                            self.save_sdkconfig();
                        }
                    });
            } else if let Some(idx) = self.active_tab {
                if let Some(tab) = self.tabs.get_mut(idx) {
                    egui::ScrollArea::vertical()
                        .id_salt("esp_editor_scroll")
                        .show(ui, |ui| {
                            let resp = ui.add_sized(
                                ui.available_size(),
                                egui::TextEdit::multiline(&mut tab.content)
                                    .code_editor()
                                    .desired_width(f32::INFINITY),
                            );
                            if resp.changed() {
                                tab.dirty = true;
                            }
                        });
                }
            }
        });

        go_hub
    }
}