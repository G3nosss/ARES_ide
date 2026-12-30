use eframe::egui;
use serialport::SerialPortType;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

pub const NO_PORTS: &str = "No ports found";
pub const MAX_LOG_BYTES: usize = 64 * 1024;
const AUTO_SCAN_INTERVAL: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum WorkspaceKind {
    Arduino,
    Esp,
    Stm,
}

impl WorkspaceKind {
    pub fn as_arg(self) -> &'static str {
        match self {
            WorkspaceKind::Arduino => "arduino",
            WorkspaceKind::Esp => "esp",
            WorkspaceKind::Stm => "stm",
        }
    }

    pub fn from_arg(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "arduino" => Some(WorkspaceKind::Arduino),
            "esp" | "esp-idf" => Some(WorkspaceKind::Esp),
            "stm" | "stm32" => Some(WorkspaceKind::Stm),
            _ => None,
        }
    }

    pub fn title(self) -> &'static str {
        match self {
            WorkspaceKind::Arduino => "ARES IDE — Arduino Workspace",
            WorkspaceKind::Esp => "ARES IDE — ESP-IDF Studio",
            WorkspaceKind::Stm => "ARES IDE — STM32 CubeProgrammer",
        }
    }
}

pub fn spawn_workspace_window(kind: WorkspaceKind, username: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| format!("current_exe failed: {e}"))?;
    Command::new(exe)
        .arg("--workspace")
        .arg(kind.as_arg())
        .arg("--user")
        .arg(username)
        .spawn()
        .map_err(|e| format!("Failed to spawn window: {e}"))?;
    Ok(())
}

pub fn shell_quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub fn ares_home_dir() -> PathBuf {
    if let Ok(home) = std::env::var("HOME") {
        PathBuf::from(home).join("ARES_Projects")
    } else {
        PathBuf::from("ARES_Projects")
    }
}

pub fn ensure_project_files(dir: &Path, files: &[(&str, &str)]) -> std::io::Result<()> {
    fs::create_dir_all(dir)?;
    for (rel, content) in files {
        let full = dir.join(rel);
        if !full.exists() {
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(full, content)?;
        }
    }
    Ok(())
}

pub fn list_project_files(root: &Path) -> Vec<String> {
    let mut out = Vec::new();
    walk_dir(root, root, 0, &mut out);
    out.sort();
    out
}

fn walk_dir(root: &Path, cur: &Path, depth: usize, out: &mut Vec<String>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = fs::read_dir(cur) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if matches!(name.as_str(), "build" | "target" | ".git") {
            continue;
        }
        if path.is_dir() {
            walk_dir(root, &path, depth + 1, out);
        } else if let Ok(rel) = path.strip_prefix(root) {
            out.push(rel.to_string_lossy().replace('\\', "/"));
        }
    }
}

pub fn append_bounded(buf: &mut String, text: &str, max_bytes: usize) {
    buf.push_str(text);
    if buf.len() > max_bytes {
        let mut cut = buf.len() - max_bytes;
        while cut < buf.len() && !buf.is_char_boundary(cut) {
            cut += 1;
        }
        buf.drain(..cut);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DetectedPort {
    pub port_name: String,
    pub label: String,
    pub is_usb: bool,
    pub is_legacy: bool,
    pub vid: Option<u16>,
    pub pid: Option<u16>,
}

impl DetectedPort {
    pub fn display_label(&self) -> String {
        if self.label.is_empty() {
            self.port_name.clone()
        } else {
            format!("{} — {}", self.port_name, self.label)
        }
    }
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let trimmed = s.trim();
    if trimmed.chars().count() <= max_chars {
        trimmed.to_string()
    } else {
        let mut out: String = trimmed.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

fn usb_chip_hint(vid: u16, pid: u16) -> Option<&'static str> {
    match (vid, pid) {
        (0x2341, _) | (0x2A03, _) => Some("Arduino"),
        (0x303A, _) => Some("ESP32 USB"),
        (0x1A86, 0x7523) => Some("CH340"),
        (0x1A86, 0x7522) => Some("CH340K"),
        (0x1A86, 0x55D4) => Some("CH9102"),
        (0x1A86, 0x55D3) => Some("CH343"),
        (0x1A86, _) => Some("WCH Serial"),
        (0x10C4, _) => Some("CP210x"),
        (0x0403, _) => Some("FTDI"),
        (0x0483, _) => Some("STM32 VCP"),
        (0x2E8A, _) => Some("RP2040/Pico"),
        (0x1B4F, _) => Some("SparkFun"),
        _ => None,
    }
}

fn is_usb_port_path(port_name: &str) -> bool {
    port_name.starts_with("/dev/ttyUSB")
        || port_name.starts_with("/dev/ttyACM")
        || port_name.starts_with("/dev/cu.usb")
        || port_name.starts_with("/dev/cu.SLAB_USB")
        || port_name.starts_with("/dev/cu.wchusbserial")
}

fn classify_port(info: serialport::SerialPortInfo) -> DetectedPort {
    let port_name = info.port_name;
    let is_legacy = port_name.starts_with("/dev/ttyS");

    match info.port_type {
        SerialPortType::UsbPort(usb) => {
            let hint = usb_chip_hint(usb.vid, usb.pid);
            let product = usb
                .product
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let mfg = usb
                .manufacturer
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());

            let label = match (usb.vid, hint, product, mfg) {
                (0x2341 | 0x2A03, _, Some(prod), _) => truncate_chars(prod, 22),
                (_, Some(h), _, _) => h.to_string(),
                (_, None, Some(prod), _) => truncate_chars(prod, 22),
                (_, None, None, Some(m)) => truncate_chars(m, 22),
                _ => String::from("USB Serial"),
            };

            DetectedPort {
                port_name,
                label,
                is_usb: true,
                is_legacy: false,
                vid: Some(usb.vid),
                pid: Some(usb.pid),
            }
        }
        SerialPortType::BluetoothPort => DetectedPort {
            port_name,
            label: String::from("Bluetooth"),
            is_usb: false,
            is_legacy: false,
            vid: None,
            pid: None,
        },
        SerialPortType::PciPort => DetectedPort {
            port_name,
            label: String::from(if is_legacy { "Onboard" } else { "PCI Serial" }),
            is_usb: false,
            is_legacy,
            vid: None,
            pid: None,
        },
        SerialPortType::Unknown => {
            let usb_path = is_usb_port_path(&port_name);
            let label = if usb_path {
                "USB Serial"
            } else if is_legacy {
                "Legacy"
            } else {
                ""
            };
            DetectedPort {
                port_name,
                label: label.to_string(),
                is_usb: usb_path,
                is_legacy,
                vid: None,
                pid: None,
            }
        }
    }
}

pub fn list_serial_ports_detailed(include_legacy: bool) -> (Vec<DetectedPort>, Option<String>) {
    match serialport::available_ports() {
        Ok(raw) => {
            let mut list: Vec<DetectedPort> = raw
                .into_iter()
                .map(classify_port)
                .filter(|d| include_legacy || d.is_usb || !d.is_legacy)
                .collect();
            list.sort_by(|a, b| {
                (!a.is_usb)
                    .cmp(&(!b.is_usb))
                    .then_with(|| a.port_name.len().cmp(&b.port_name.len()))
                    .then_with(|| a.port_name.cmp(&b.port_name))
            });
            (list, None)
        }
        Err(e) => (Vec::new(), Some(format!("Port scan failed: {e}"))),
    }
}

pub fn list_serial_ports() -> (Vec<String>, Option<String>) {
    let (detailed, err) = list_serial_ports_detailed(false);
    (detailed.into_iter().map(|d| d.port_name).collect(), err)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum LineEnding {
    None,
    Nl,
    Cr,
    CrLf,
}

impl LineEnding {
    pub fn label(self) -> &'static str {
        match self {
            LineEnding::None => "None",
            LineEnding::Nl => "NL",
            LineEnding::Cr => "CR",
            LineEnding::CrLf => "CRLF",
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            LineEnding::None => "",
            LineEnding::Nl => "\n",
            LineEnding::Cr => "\r",
            LineEnding::CrLf => "\r\n",
        }
    }
}

enum SerialEvent {
    Connected(String, u32),
    Data(String),
    Error(String),
    Disconnected,
}

struct SerialSession {
    cmd_tx: Sender<String>,
    event_rx: Receiver<SerialEvent>,
    stop_flag: Arc<AtomicBool>,
    handle: thread::JoinHandle<()>,
}

fn serial_worker(
    port_name: String,
    baud_rate: u32,
    cmd_rx: Receiver<String>,
    event_tx: Sender<SerialEvent>,
    stop_flag: Arc<AtomicBool>,
    ctx: egui::Context,
) {
    let mut port = match serialport::new(&port_name, baud_rate)
        .timeout(Duration::from_millis(50))
        .open()
    {
        Ok(p) => p,
        Err(e) => {
            let _ = event_tx.send(SerialEvent::Error(format!(
                "Failed to open {port_name}: {e}"
            )));
            let _ = event_tx.send(SerialEvent::Disconnected);
            ctx.request_repaint();
            return;
        }
    };

    let _ = event_tx.send(SerialEvent::Connected(port_name, baud_rate));
    ctx.request_repaint();

    let mut buf = [0u8; 1024];
    while !stop_flag.load(Ordering::Relaxed) {
        loop {
            match cmd_rx.try_recv() {
                Ok(payload) => {
                    if let Err(e) = port.write_all(payload.as_bytes()) {
                        let _ = event_tx.send(SerialEvent::Error(format!("Write failed: {e}")));
                        stop_flag.store(true, Ordering::Relaxed);
                        break;
                    }
                    let _ = port.flush();
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    stop_flag.store(true, Ordering::Relaxed);
                    break;
                }
            }
        }
        if stop_flag.load(Ordering::Relaxed) {
            break;
        }

        match port.read(&mut buf) {
            Ok(n) if n > 0 => {
                let text = String::from_utf8_lossy(&buf[..n]).into_owned();
                if event_tx.send(SerialEvent::Data(text)).is_err() {
                    break;
                }
                ctx.request_repaint();
            }
            Ok(_) => {}
            Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {}
            Err(e) => {
                let _ = event_tx.send(SerialEvent::Error(format!("Read error: {e}")));
                break;
            }
        }
    }

    let _ = event_tx.send(SerialEvent::Disconnected);
    ctx.request_repaint();
}

pub struct SerialManager {
    pub ports: Vec<String>,
    pub detected: Vec<DetectedPort>,
    pub selected_port: String,
    pub show_all_ports: bool,
    pub auto_detect: bool,
    pub baud_rate: u32,
    pub line_ending: LineEnding,
    pub input: String,
    pub auto_scroll: bool,
    pub is_connected: bool,
    last_scan: Option<Instant>,
    session: Option<SerialSession>,
}

impl SerialManager {
    pub fn new(default_baud: u32) -> Self {
        let mut mgr = Self {
            ports: Vec::new(),
            detected: Vec::new(),
            selected_port: String::from(NO_PORTS),
            show_all_ports: false,
            auto_detect: true,
            baud_rate: default_baud,
            line_ending: LineEnding::Nl,
            input: String::new(),
            auto_scroll: true,
            is_connected: false,
            last_scan: None,
            session: None,
        };
        let _ = mgr.refresh_ports();
        mgr
    }

    pub fn is_active(&self) -> bool {
        self.session.is_some()
    }

    pub fn selected_display_text(&self) -> String {
        if self.selected_port == NO_PORTS {
            return if self.show_all_ports {
                String::from(NO_PORTS)
            } else {
                String::from("No USB board")
            };
        }
        if let Some(d) = self.detected.iter().find(|d| d.port_name == self.selected_port) {
            if d.label.is_empty() {
                d.port_name.clone()
            } else {
                format!("{} ({})", d.port_name, d.label)
            }
        } else {
            self.selected_port.clone()
        }
    }

    pub fn refresh_ports(&mut self) -> Option<String> {
        let (list, err) = list_serial_ports_detailed(self.show_all_ports);
        self.detected = list;
        self.ports = self.detected.iter().map(|d| d.port_name.clone()).collect();
        self.last_scan = Some(Instant::now());

        if !self.ports.contains(&self.selected_port) {
            self.selected_port = self
                .detected
                .iter()
                .find(|d| d.is_usb)
                .or_else(|| self.detected.first())
                .map(|d| d.port_name.clone())
                .unwrap_or_else(|| String::from(NO_PORTS));
        }
        err
    }

    pub fn auto_poll(&mut self, ctx: &egui::Context, log: &mut String) {
        if !self.auto_detect || self.is_active() {
            return;
        }
        if let Some(last) = self.last_scan {
            let elapsed = last.elapsed();
            if elapsed < AUTO_SCAN_INTERVAL {
                ctx.request_repaint_after(AUTO_SCAN_INTERVAL - elapsed);
                return;
            }
        }

        let (list, err) = list_serial_ports_detailed(self.show_all_ports);
        self.last_scan = Some(Instant::now());
        ctx.request_repaint_after(AUTO_SCAN_INTERVAL);

        if err.is_some() {
            return;
        }

        let new_usb = list
            .iter()
            .find(|d| d.is_usb && !self.ports.contains(&d.port_name))
            .cloned();
        let prev_sel = self.selected_port.clone();

        self.detected = list;
        self.ports = self.detected.iter().map(|d| d.port_name.clone()).collect();

        if let Some(found) = new_usb {
            self.selected_port = found.port_name.clone();
            append_bounded(
                log,
                &format!("[AUTO-PORT] Detected & selected {}\n", found.display_label()),
                MAX_LOG_BYTES,
            );
        } else if prev_sel != NO_PORTS && !self.ports.contains(&prev_sel) {
            append_bounded(
                log,
                &format!("[AUTO-PORT] Unplugged {prev_sel}\n"),
                MAX_LOG_BYTES,
            );
            if let Some(next) = self
                .detected
                .iter()
                .find(|d| d.is_usb)
                .or_else(|| self.detected.first())
            {
                self.selected_port = next.port_name.clone();
                append_bounded(
                    log,
                    &format!("[AUTO-PORT] Switched to {}\n", next.display_label()),
                    MAX_LOG_BYTES,
                );
            } else {
                self.selected_port = String::from(NO_PORTS);
            }
        } else if prev_sel == NO_PORTS {
            if let Some(next) = self
                .detected
                .iter()
                .find(|d| d.is_usb)
                .or_else(|| self.detected.first())
            {
                self.selected_port = next.port_name.clone();
                append_bounded(
                    log,
                    &format!("[AUTO-PORT] Selected {}\n", next.display_label()),
                    MAX_LOG_BYTES,
                );
            }
        }
    }

    pub fn port_selector_ui(
        &mut self,
        ui: &mut egui::Ui,
        id_salt: &str,
        width: f32,
        log: &mut String,
    ) {
        let selected_txt = self.selected_display_text();
        let mut toggled_legacy = false;

        egui::ComboBox::from_id_salt(id_salt)
            .selected_text(selected_txt)
            .width(width)
            .show_ui(ui, |ui| {
                if self.detected.is_empty() {
                    ui.label(
                        egui::RichText::new("Plug in a board over USB...")
                            .small()
                            .weak(),
                    );
                } else {
                    for d in &self.detected {
                        ui.selectable_value(
                            &mut self.selected_port,
                            d.port_name.clone(),
                            d.display_label(),
                        );
                    }
                }
                ui.separator();
                ui.checkbox(&mut self.auto_detect, "Auto-detect USB boards");
                if ui
                    .checkbox(&mut self.show_all_ports, "Show legacy ttyS* ports")
                    .changed()
                {
                    toggled_legacy = true;
                }
            });

        if toggled_legacy {
            if let Some(e) = self.refresh_ports() {
                append_bounded(log, &format!("[ERR] {e}\n"), MAX_LOG_BYTES);
            }
        }

        if ui.button("⟳").on_hover_text("Refresh serial ports").clicked() {
            if let Some(e) = self.refresh_ports() {
                append_bounded(log, &format!("[ERR] {e}\n"), MAX_LOG_BYTES);
            } else if self.detected.is_empty() {
                append_bounded(
                    log,
                    "[PORT] No USB serial boards found. Toggle 'Show legacy ttyS* ports' in the dropdown to view onboard ports.\n",
                    MAX_LOG_BYTES,
                );
            } else {
                append_bounded(
                    log,
                    &format!(
                        "[PORT] Found {} port(s); selected {}\n",
                        self.detected.len(),
                        self.selected_display_text()
                    ),
                    MAX_LOG_BYTES,
                );
            }
        }
    }

    pub fn connect(&mut self, ctx: &egui::Context, log: &mut String) {
        if self.ports.is_empty() || self.selected_port == NO_PORTS {
            append_bounded(
                log,
                "[ERR] No serial port selected. Plug in a board over USB.\n",
                MAX_LOG_BYTES,
            );
            return;
        }
        self.disconnect(log);
        let port = self.selected_port.clone();
        let baud = self.baud_rate;
        let ctx_c = ctx.clone();

        let (cmd_tx, cmd_rx) = mpsc::channel();
        let (event_tx, event_rx) = mpsc::channel();
        let stop_flag = Arc::new(AtomicBool::new(false));
        let stop_c = Arc::clone(&stop_flag);

        append_bounded(
            log,
            &format!("[SERIAL] Opening {port} @ {baud} baud...\n"),
            MAX_LOG_BYTES,
        );

        let handle = thread::spawn(move || {
            serial_worker(port, baud, cmd_rx, event_tx, stop_c, ctx_c);
        });

        self.session = Some(SerialSession {
            cmd_tx,
            event_rx,
            stop_flag,
            handle,
        });
    }

    pub fn disconnect(&mut self, log: &mut String) {
        if let Some(SerialSession {
            cmd_tx,
            event_rx,
            stop_flag,
            handle,
        }) = self.session.take()
        {
            stop_flag.store(true, Ordering::Relaxed);
            drop(cmd_tx);
            let _ = handle.join();
            while let Ok(ev) = event_rx.try_recv() {
                if let SerialEvent::Error(e) = ev {
                    append_bounded(log, &format!("[ERR] {e}\n"), MAX_LOG_BYTES);
                }
            }
            append_bounded(log, "[SERIAL] Disconnected.\n", MAX_LOG_BYTES);
        }
        self.is_connected = false;
    }

    pub fn poll(&mut self, log: &mut String) -> Vec<String> {
        let mut raw_chunks = Vec::new();
        let mut events = Vec::new();
        if let Some(s) = &self.session {
            while let Ok(ev) = s.event_rx.try_recv() {
                events.push(ev);
            }
        }
        let mut close_now = false;
        for ev in events {
            match ev {
                SerialEvent::Connected(p, b) => {
                    self.is_connected = true;
                    append_bounded(
                        log,
                        &format!("[SERIAL] Connected to {p} @ {b} baud\n"),
                        MAX_LOG_BYTES,
                    );
                }
                SerialEvent::Data(text) => {
                    let clean = text.replace("\r\n", "\n").replace('\r', "");
                    append_bounded(log, &clean, MAX_LOG_BYTES);
                    raw_chunks.push(clean);
                }
                SerialEvent::Error(msg) => {
                    append_bounded(log, &format!("[ERR] {msg}\n"), MAX_LOG_BYTES);
                }
                SerialEvent::Disconnected => close_now = true,
            }
        }
        if close_now {
            if let Some(s) = self.session.take() {
                let _ = s.handle.join();
            }
            self.is_connected = false;
            append_bounded(log, "[SERIAL] Disconnected.\n", MAX_LOG_BYTES);
        }
        raw_chunks
    }

    pub fn send_bar(&mut self, ui: &mut egui::Ui, log: &mut String) {
        ui.horizontal(|ui| {
            let input_w = (ui.available_width() - 210.0).max(100.0);
            let resp = ui.add_enabled(
                self.is_connected,
                egui::TextEdit::singleline(&mut self.input)
                    .hint_text(if self.is_connected {
                        "Send serial command..."
                    } else {
                        "Connect to a port to transmit"
                    })
                    .desired_width(input_w),
            );
            let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));

            egui::ComboBox::from_id_salt("ares_serial_line_end")
                .selected_text(self.line_ending.label())
                .width(56.0)
                .show_ui(ui, |ui| {
                    for e in [
                        LineEnding::None,
                        LineEnding::Nl,
                        LineEnding::Cr,
                        LineEnding::CrLf,
                    ] {
                        ui.selectable_value(&mut self.line_ending, e, e.label());
                    }
                });

            let clicked = ui
                .add_enabled(self.is_connected, egui::Button::new("Send"))
                .clicked();

            if (enter || clicked) && self.is_connected {
                let mut payload = self.input.clone();
                payload.push_str(self.line_ending.as_str());
                if !payload.is_empty() {
                    if let Some(s) = &self.session {
                        if s.cmd_tx.send(payload).is_ok() {
                            if !self.input.is_empty() {
                                append_bounded(
                                    log,
                                    &format!("> {}\n", self.input),
                                    MAX_LOG_BYTES,
                                );
                            }
                            self.input.clear();
                        } else {
                            append_bounded(log, "[ERR] Serial channel closed.\n", MAX_LOG_BYTES);
                        }
                    }
                }
                resp.request_focus();
            }
        });
    }
}

impl Drop for SerialManager {
    fn drop(&mut self) {
        let mut sink = String::new();
        self.disconnect(&mut sink);
    }
}

enum CmdEvent {
    Line(String),
    Done(i32),
}

pub struct CommandRunner {
    rx: Option<Receiver<CmdEvent>>,
    handle: Option<thread::JoinHandle<()>>,
    pub last_exit: Option<i32>,
}

impl CommandRunner {
    pub fn new() -> Self {
        Self {
            rx: None,
            handle: None,
            last_exit: None,
        }
    }

    pub fn is_running(&self) -> bool {
        self.rx.is_some()
    }

    pub fn run_shell(
        &mut self,
        shell_cmd: String,
        cwd: Option<PathBuf>,
        ctx: &egui::Context,
        log: &mut String,
    ) {
        if self.is_running() {
            append_bounded(
                log,
                "[BUSY] Another command is still running.\n",
                MAX_LOG_BYTES,
            );
            return;
        }
        append_bounded(log, &format!("$ {shell_cmd}\n"), MAX_LOG_BYTES);

        let (tx, rx) = mpsc::channel();
        let ctx_c = ctx.clone();

        let handle = thread::spawn(move || {
            let mut cmd = Command::new("sh");
            cmd.arg("-c")
                .arg(&shell_cmd)
                .stdout(Stdio::piped())
                .stderr(Stdio::piped());
            if let Some(dir) = cwd {
                cmd.current_dir(dir);
            }

            let mut child = match cmd.spawn() {
                Ok(c) => c,
                Err(e) => {
                    let _ = tx.send(CmdEvent::Line(format!("[ERR] Failed to start command: {e}\n")));
                    let _ = tx.send(CmdEvent::Done(-1));
                    ctx_c.request_repaint();
                    return;
                }
            };

            let stdout = child.stdout.take();
            let stderr = child.stderr.take();

            let tx1 = tx.clone();
            let c1 = ctx_c.clone();
            let t1 = stdout.map(|s| {
                thread::spawn(move || {
                    for line in BufReader::new(s).lines().map_while(Result::ok) {
                        if tx1.send(CmdEvent::Line(format!("{line}\n"))).is_err() {
                            break;
                        }
                        c1.request_repaint();
                    }
                })
            });

            let tx2 = tx.clone();
            let c2 = ctx_c.clone();
            let t2 = stderr.map(|s| {
                thread::spawn(move || {
                    for line in BufReader::new(s).lines().map_while(Result::ok) {
                        if tx2.send(CmdEvent::Line(format!("[STDERR] {line}\n"))).is_err() {
                            break;
                        }
                        c2.request_repaint();
                    }
                })
            });

            let status = child.wait();
            if let Some(h) = t1 {
                let _ = h.join();
            }
            if let Some(h) = t2 {
                let _ = h.join();
            }
            match status {
                Ok(st) => {
                    let _ = tx.send(CmdEvent::Done(st.code().unwrap_or(-1)));
                }
                Err(e) => {
                    let _ = tx.send(CmdEvent::Line(format!("[ERR] wait failed: {e}\n")));
                    let _ = tx.send(CmdEvent::Done(-1));
                }
            }
            ctx_c.request_repaint();
        });

        self.rx = Some(rx);
        self.handle = Some(handle);
        self.last_exit = None;
    }

    pub fn poll(&mut self, log: &mut String) -> (Vec<String>, Option<i32>) {
        let mut lines = Vec::new();
        let mut finished = None;
        if let Some(rx) = &self.rx {
            while let Ok(ev) = rx.try_recv() {
                match ev {
                    CmdEvent::Line(l) => {
                        append_bounded(log, &l, MAX_LOG_BYTES);
                        lines.push(l);
                    }
                    CmdEvent::Done(code) => finished = Some(code),
                }
            }
        }
        if let Some(code) = finished {
            self.rx = None;
            if let Some(h) = self.handle.take() {
                let _ = h.join();
            }
            self.last_exit = Some(code);
            append_bounded(
                log,
                &format!("[EXIT] Completed with status {code}\n"),
                MAX_LOG_BYTES,
            );
        }
        (lines, finished)
    }
}