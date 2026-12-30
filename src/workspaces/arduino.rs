use crate::pinout::{BoardKind, PinoutPanel};
use crate::backend::{
    append_bounded, ares_home_dir, ensure_project_files, shell_quote, CommandRunner,
    SerialManager, MAX_LOG_BYTES, NO_PORTS,
};
use crate::bootstrap::{
    app_data_dir, core_id_from_fqbn, is_core_installed, ArduinoBootstrapper, BootstrapPhase,
    ADDITIONAL_BOARD_URLS,
};
use crate::theme;
use eframe::egui;
use std::collections::VecDeque;
use std::fs;
use std::path::PathBuf;
use crate::athena::AthenaPanel;
use crate::scope::Oscilloscope;
use std::collections::HashSet;
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

#[derive(Clone, Debug)]
struct LibEntry {
    name: String,
    author: String,
    sentence: String,
}

enum LibMsg {
    SearchResults(Result<Vec<LibEntry>, String>),
    InstalledList(HashSet<String>),
    InstallDone { name: String, result: Result<String, String> },
}

const ESP01S_PRESET_OPTS: &str =
    "FlashMode=dout,eesz=1M,FlashFreq=40,CrystalFreq=26,xtal=80,baud=115200,wipe=none";

struct BoardDef {
    label: &'static str,
    fqbn: &'static str,
    default_opts: &'static str,
    default_baud: u32,
    notes: &'static str,
}

const BOARDS: &[BoardDef] = &[
    BoardDef {
        label: "Arduino Uno (R3)",
        fqbn: "arduino:avr:uno",
        default_opts: "",
        default_baud: 115200,
        notes: "5V ATmega328P",
    },
    BoardDef {
        label: "Arduino Nano (ATmega328P)",
        fqbn: "arduino:avr:nano",
        default_opts: "",
        default_baud: 115200,
        notes: "New bootloader",
    },
    BoardDef {
        label: "Arduino Nano (Old Bootloader)",
        fqbn: "arduino:avr:nano:cpu=atmega328old",
        default_opts: "",
        default_baud: 115200,
        notes: "Common CH340 clones",
    },
    BoardDef {
        label: "Mark IV (ATmega328P)",
        fqbn: "arduino:avr:uno",
        default_opts: "",
        default_baud: 115200,
        notes: "Custom ATmega328P board (Uno profile)",
    },
    BoardDef {
        label: "Arduino Mega 2560",
        fqbn: "arduino:avr:mega",
        default_opts: "",
        default_baud: 115200,
        notes: "ATmega2560",
    },
    BoardDef {
        label: "Arduino UNO R4 WiFi",
        fqbn: "arduino:renesas_uno:unor4wifi",
        default_opts: "",
        default_baud: 115200,
        notes: "Renesas RA4M1 + ESP32-S3",
    },
    BoardDef {
        label: "Arduino Nano Every",
        fqbn: "arduino:megaavr:nanoevery",
        default_opts: "",
        default_baud: 115200,
        notes: "ATmega4809",
    },
    BoardDef {
        label: "ESP32 Dev Module",
        fqbn: "esp32:esp32:esp32",
        default_opts: "",
        default_baud: 115200,
        notes: "Classic WROOM / WROVER",
    },
    BoardDef {
        label: "ESP32-S3 Dev Module",
        fqbn: "esp32:esp32:esp32s3",
        default_opts: "",
        default_baud: 115200,
        notes: "Add CDCOnBoot=cdc if using native USB",
    },
    BoardDef {
        label: "ESP32-S3 Super Mini",
        fqbn: "esp32:esp32:esp32s3",
        default_opts: "CDCOnBoot=cdc",
        default_baud: 115200,
        notes: "Native USB Serial (CDC on Boot)",
    },
    BoardDef {
        label: "ESP32-C3 Dev Module",
        fqbn: "esp32:esp32:esp32c3",
        default_opts: "CDCOnBoot=cdc",
        default_baud: 115200,
        notes: "RISC-V native USB",
    },
    BoardDef {
        label: "ESP32-C6 Dev Module",
        fqbn: "esp32:esp32:esp32c6",
        default_opts: "CDCOnBoot=cdc",
        default_baud: 115200,
        notes: "RISC-V Wi-Fi 6 / BLE",
    },
    BoardDef {
        label: "ESP-01S / ESP-01 (Generic ESP8266)",
        fqbn: "esp8266:esp8266:generic",
        default_opts: ESP01S_PRESET_OPTS,
        default_baud: 115200,
        notes: "1MB DOUT · 40MHz flash · 26MHz xtal · 80MHz CPU · Only Sketch",
    },
    BoardDef {
        label: "NodeMCU 1.0 (ESP-12E)",
        fqbn: "esp8266:esp8266:nodemcuv2",
        default_opts: "",
        default_baud: 115200,
        notes: "4MB flash with onboard USB-UART",
    },
    BoardDef {
        label: "Wemos D1 Mini (ESP8266)",
        fqbn: "esp8266:esp8266:d1_mini",
        default_opts: "",
        default_baud: 115200,
        notes: "4MB flash compact board",
    },
];

const CORE_LIST: &[(&str, &str)] = &[
    ("arduino:avr", "AVR (Uno / Nano / Mega / Mark 4)"),
    ("esp32:esp32", "ESP32 / S3 / C3 / C6"),
    ("esp8266:esp8266", "ESP8266 (ESP-01S / NodeMCU / D1)"),
    ("arduino:renesas_uno", "Renesas (UNO R4 WiFi)"),
    ("arduino:megaavr", "megaAVR (Nano Every)"),
];

const COMMON_LIBS: &[&str] = &[
    "Adafruit PCA9685",
    "Servo",
    "ESP32Servo",
    "Wire",
    "ArduinoJson",
    "PubSubClient",
    "Adafruit SSD1306",
    "Adafruit VL53L0X",
    "DHT sensor library",
    "FastLED",
];

#[derive(Clone, Copy, PartialEq, Eq)]
enum SideTab {
    None,
    Sketchbook,
    Boards,
    Libraries,
    Search,
    Ai,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BottomTab {
    Output,
    SerialMonitor,
    SerialPlotter,
}

struct SketchTab {
    name: String,
    content: String,
    dirty: bool,
}

pub struct ArduinoWorkspace {
    user: String,
    project_dir: PathBuf,
    tabs: Vec<SketchTab>,
    active_tab: usize,
    pinout: PinoutPanel,
    new_tab_name: String,
    board_idx: usize,
    board_opts: String,
    side_tab: SideTab,
    bottom_tab: BottomTab,
    search_query: String,
    lib_filter: String,
    lib_search: String,
    lib_results: Vec<LibEntry>,
    lib_installed: HashSet<String>,
    lib_rx: Option<Receiver<LibMsg>>,
    lib_searching: bool,
    lib_installing: Option<String>,
    lib_status: String,
    athena: AthenaPanel,
    scope: Oscilloscope,
    output_log: String,
    serial_log: String,
    serial: SerialManager,
    cmd: CommandRunner,
    bootstrap: ArduinoBootstrapper,
    auto_start_attempted: bool,
    usb_perm_error: bool,
    plot_series: [VecDeque<f32>; 4],
    plot_line_buf: String,
}

impl ArduinoWorkspace {
    pub fn new(user: &str) -> Self {
        let project_dir = ares_home_dir().join("ArduinoSketch");
        let default_ino = "// ARES IDE — Arduino Sketch\nvoid setup() {\n    Serial.begin(115200);\n}\n\nvoid loop() {\n    Serial.println(analogRead(A0));\n    delay(100);\n}\n";
        let _ = ensure_project_files(&project_dir, &[("ArduinoSketch.ino", default_ino)]);

        let main_code = fs::read_to_string(project_dir.join("ArduinoSketch.ino"))
            .unwrap_or_else(|_| default_ino.to_string());

        let bootstrap = ArduinoBootstrapper::new();
        let init_msg = if bootstrap.phase == BootstrapPhase::Ready {
            format!(
                "[ARES Arduino] Self-contained toolchain ready ({}). ESP32/ESP8266 URLs configured.\n",
                app_data_dir().display()
            )
        } else {
            format!(
                "[ARES Arduino] Checking app data folder ({}) — starting automatic toolchain setup...\n",
                app_data_dir().display()
            )
        };

        Self {
            user: user.to_string(),
            project_dir,
            tabs: vec![SketchTab {
                name: String::from("ArduinoSketch.ino"),
                content: main_code,
                dirty: false,
            }],
            active_tab: 0,
            new_tab_name: String::new(),
            board_idx: 0,
            board_opts: String::from(BOARDS[0].default_opts),
            side_tab: SideTab::Sketchbook,
            bottom_tab: BottomTab::Output,
            search_query: String::new(),
            lib_filter: String::new(),
            lib_search: String::new(),
            lib_results: Vec::new(),
    lib_installed: HashSet::new(),
    lib_rx: None,
    lib_searching: false,
    lib_installing: None,
    lib_status: String::from("Type a library name (e.g. MPU6050, FastLED) and press Enter."),
            scope: Oscilloscope::new(),
            athena: AthenaPanel::new("Arduino"),
            pinout: PinoutPanel::new(true),
            output_log: init_msg,
            serial_log: String::new(),
            serial: SerialManager::new(BOARDS[0].default_baud),
            cmd: CommandRunner::new(),
            bootstrap,
            auto_start_attempted: false,
            usb_perm_error: false,
            plot_series: [
                VecDeque::new(),
                VecDeque::new(),
                VecDeque::new(),
                VecDeque::new(),
            ],
            plot_line_buf: String::new(),
        }
    }

    fn select_board(&mut self, idx: usize) {
        if idx >= BOARDS.len() {
            return;
        }
        self.board_idx = idx;
        self.board_opts = String::from(BOARDS[idx].default_opts);
        if !self.serial.is_active() {
            self.serial.baud_rate = BOARDS[idx].default_baud;
        }
    }

    fn effective_fqbn(&self) -> String {
        let base = BOARDS[self.board_idx].fqbn;
        let opts = self.board_opts.trim();
        if opts.is_empty() {
            base.to_string()
        } else if base.matches(':').count() >= 3 {
            format!("{base},{opts}")
        } else {
            format!("{base}:{opts}")
        }
    }

    fn save_all(&mut self) {
        let _ = fs::create_dir_all(&self.project_dir);
        for tab in &mut self.tabs {
            let path = self.project_dir.join(&tab.name);
            match fs::write(&path, &tab.content) {
                Ok(_) => tab.dirty = false,
                Err(e) => append_bounded(
                    &mut self.output_log,
                    &format!("[ERR] Failed to save {}: {e}\n", tab.name),
                    MAX_LOG_BYTES,
                ),
            }
        }
        append_bounded(
            &mut self.output_log,
            &format!("[SAVE] Saved sketch to {}\n", self.project_dir.display()),
            MAX_LOG_BYTES,
        );
    }

    fn ensure_ready_for_board(&mut self, ctx: &egui::Context) -> bool {
        if self.bootstrap.is_busy() {
            append_bounded(
                &mut self.output_log,
                "[WAIT] Toolchain installation is running — wait for the progress bar to finish.\n",
                MAX_LOG_BYTES,
            );
            self.bottom_tab = BottomTab::Output;
            return false;
        }
        let core = core_id_from_fqbn(BOARDS[self.board_idx].fqbn);
        if !self.bootstrap.cli_ready || !is_core_installed(&core) {
            self.bootstrap
                .start_install(&core, ctx, &mut self.output_log);
            self.bottom_tab = BottomTab::Output;
            return false;
        }
        true
    }

    fn trigger_verify(&mut self, ctx: &egui::Context) {
        self.save_all();
        if !self.ensure_ready_for_board(ctx) {
            return;
        }
        let fqbn = self.effective_fqbn();
        let cmd = format!(
            "{} compile --fqbn {} {}",
            self.bootstrap.cli_shell_prefix(),
            shell_quote(&fqbn),
            shell_quote(&self.project_dir.to_string_lossy())
        );
        self.usb_perm_error = false;
        self.cmd.run_shell(cmd, None, ctx, &mut self.output_log);
        self.bottom_tab = BottomTab::Output;
    }

    fn trigger_upload(&mut self, ctx: &egui::Context) {
        self.save_all();
        if !self.ensure_ready_for_board(ctx) {
            return;
        }
        if self.serial.ports.is_empty() || self.serial.selected_port == NO_PORTS {
            append_bounded(
                &mut self.output_log,
                "[ERR] No USB serial port selected. Plug in your board and click Refresh (⟳).\n",
                MAX_LOG_BYTES,
            );
            self.bottom_tab = BottomTab::Output;
            return;
        }
        self.serial.disconnect(&mut self.serial_log);
        let fqbn = self.effective_fqbn();
        let cmd = format!(
            "{} compile -u -p {} --fqbn {} {}",
            self.bootstrap.cli_shell_prefix(),
            shell_quote(&self.serial.selected_port),
            shell_quote(&fqbn),
            shell_quote(&self.project_dir.to_string_lossy())
        );
        self.usb_perm_error = false;
        self.cmd.run_shell(cmd, None, ctx, &mut self.output_log);
        self.bottom_tab = BottomTab::Output;
    }

    fn trigger_board_details(&mut self, ctx: &egui::Context) {
        if !self.ensure_ready_for_board(ctx) {
            return;
        }
        let base = BOARDS[self.board_idx].fqbn;
        let cmd = format!(
            "{} board details -b {}",
            self.bootstrap.cli_shell_prefix(),
            shell_quote(base)
        );
        self.cmd.run_shell(cmd, None, ctx, &mut self.output_log);
        self.bottom_tab = BottomTab::Output;
    }

    fn trigger_update_index(&mut self, ctx: &egui::Context) {
        if !self.bootstrap.cli_ready || self.bootstrap.is_busy() {
            self.bootstrap
                .start_install("arduino:avr", ctx, &mut self.output_log);
            self.bottom_tab = BottomTab::Output;
            return;
        }
        let cmd = format!("{} core update-index", self.bootstrap.cli_shell_prefix());
        self.cmd.run_shell(cmd, None, ctx, &mut self.output_log);
        self.bottom_tab = BottomTab::Output;
    }

    fn fix_usb_permissions(&mut self, ctx: &egui::Context) {
        #[cfg(unix)]
        {
            let os_user = std::process::Command::new("id")
                .arg("-un")
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
                .or_else(|| std::env::var("USER").ok())
                .unwrap_or_default();

            if os_user.is_empty() || os_user == "root" {
                append_bounded(
                    &mut self.output_log,
                    "[ERR] Could not determine non-root Linux username for dialout group.\n",
                    MAX_LOG_BYTES,
                );
                return;
            }
            let cmd = format!(
                "pkexec sh -c 'usermod -aG dialout \"$1\"' _ {} && echo '[PERM] Added {} to dialout. Log out and back in once for USB access to apply.'",
                shell_quote(&os_user),
                os_user
            );
            self.cmd.run_shell(cmd, None, ctx, &mut self.output_log);
            self.bottom_tab = BottomTab::Output;
        }
        #[cfg(not(unix))]
        {
            let _ = ctx;
            append_bounded(
                &mut self.output_log,
                "[PERM] dialout permission helper only applies on Linux.\n",
                MAX_LOG_BYTES,
            );
        }
    }

    fn ingest_plotter_chunk(&mut self, chunk: &str) {
        self.plot_line_buf.push_str(chunk);
        while let Some(pos) = self.plot_line_buf.find('\n') {
            let line: String = self.plot_line_buf.drain(..=pos).collect();
            let vals: Vec<f32> = line
                .split(|c: char| {
                    c == ',' || c == '\t' || c.is_whitespace() || c == ':' || c == '='
                })
                .filter_map(|tok| tok.trim().parse::<f32>().ok())
                .take(4)
                .collect();
            for (i, v) in vals.into_iter().enumerate() {
                let q = &mut self.plot_series[i];
                q.push_back(v);
                if q.len() > 200 {
                    q.pop_front();
                }
            }
        }
    }
fn cli_path(&self) -> String {
        // Uses your self-contained ARES toolchain if present, else falls back to PATH
        if let Ok(home) = std::env::var("HOME") {
            let local = format!("{home}/.local/share/ares-ide/bin/arduino-cli");
            if std::path::Path::new(&local).exists() {
                return local;
            }
        }
        String::from("arduino-cli")
    }

    fn poll_lib_messages(&mut self) {
        let mut finished = false;
        if let Some(rx) = &self.lib_rx {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    LibMsg::SearchResults(Ok(list)) => {
                        self.lib_searching = false;
                        self.lib_status = format!("Found {} libraries.", list.len());
                        self.lib_results = list;
                        finished = true;
                    }
                    LibMsg::SearchResults(Err(e)) => {
                        self.lib_searching = false;
                        self.lib_status = format!("Search error: {e}");
                        finished = true;
                    }
                    LibMsg::InstalledList(set) => {
                        self.lib_installed = set;
                    }
                    LibMsg::InstallDone { name, result } => {
                        self.lib_installing = None;
                        match result {
                            Ok(log) => {
                                self.lib_installed.insert(name.clone());
                                self.lib_status = format!("Installed {name}.");
                                self.output_log.push_str(&format!("\n[Lib] Installed {name}\n{log}\n"));
                            }
                            Err(e) => {
                                self.lib_status = format!("Install failed: {e}");
                                self.output_log.push_str(&format!("\n[Lib Error] {e}\n"));
                            }
                        }
                        finished = true;
                    }
                }
            }
        }
        if finished {
            self.lib_rx = None;
        }
    }

    fn trigger_lib_search(&mut self, query: String) {
        let q = query.trim().to_string();
        if q.is_empty() {
            return;
        }
        let cli = self.cli_path();
        let (tx, rx) = mpsc::channel();
        self.lib_rx = Some(rx);
        self.lib_searching = true;
        self.lib_status = format!("Searching registry for \"{q}\"...");

        std::thread::spawn(move || {
            // Also refresh installed list so badges are accurate
            if let Ok(out) = Command::new(&cli).args(["lib", "list"]).output() {
                let text = String::from_utf8_lossy(&out.stdout);
                let mut set = HashSet::new();
                for line in text.lines().skip(1) {
                    if let Some(name) = line.split("  ").next() {
                        let n = name.trim();
                        if !n.is_empty() {
                            set.insert(n.to_string());
                        }
                    }
                }
                let _ = tx.send(LibMsg::InstalledList(set));
            }

            let res = Command::new(&cli)
                .args(["lib", "search", &q])
                .output()
                .map_err(|e| format!("Could not run arduino-cli: {e}"))
                .and_then(|out| {
                    if !out.status.success() {
                        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
                    }
                    Ok(parse_cli_lib_search(&String::from_utf8_lossy(&out.stdout)))
                });
            let _ = tx.send(LibMsg::SearchResults(res));
        });
    }

    fn trigger_lib_install(&mut self, name: String) {
        let cli = self.cli_path();
        let (tx, rx) = mpsc::channel();
        self.lib_rx = Some(rx);
        self.lib_installing = Some(name.clone());
        self.lib_status = format!("Downloading {name}...");

        std::thread::spawn(move || {
            let res = Command::new(&cli)
                .args(["lib", "install", &name])
                .output()
                .map_err(|e| format!("Could not run arduino-cli: {e}"))
                .and_then(|out| {
                    let stdout = String::from_utf8_lossy(&out.stdout).to_string();
                    let stderr = String::from_utf8_lossy(&out.stderr).to_string();
                    if out.status.success() {
                        Ok(stdout)
                    } else {
                        Err(stderr.trim().to_string())
                    }
                });
            let _ = tx.send(LibMsg::InstallDone { name, result: res });
        });
    }
    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let mut go_hub = false;

        if !self.auto_start_attempted {
            self.auto_start_attempted = true;
            if !self.bootstrap.cli_ready || !self.bootstrap.avr_ready {
                self.bootstrap
                    .start_install("arduino:avr", ctx, &mut self.output_log);
                self.bottom_tab = BottomTab::Output;
            }
        }
self.poll_lib_messages();
if self.lib_searching || self.lib_installing.is_some() {
    ctx.request_repaint();
}
        self.bootstrap.poll(ctx, &mut self.output_log);
        self.athena.poll(ctx);
        self.serial.auto_poll(ctx, &mut self.output_log);
        let chunks = self.serial.poll(&mut self.serial_log);
        for chunk in self.serial.poll(&mut self.serial_log) {
    self.scope.push_serial_chunk(&chunk);
}
        for ch in chunks {
            self.ingest_plotter_chunk(&ch);
        }
        let (out_lines, _) = self.cmd.poll(&mut self.output_log);
        for line in out_lines {
            let low = line.to_ascii_lowercase();
            if low.contains("permission denied") && low.contains("/dev/tty") {
                self.usb_perm_error = true;
            }
            if low.contains("[perm] added") && low.contains("dialout") {
                self.usb_perm_error = false;
            }
            if low.contains("errno 16") || low.contains("device or resource busy") {
                append_bounded(
                    &mut self.output_log,
                    "[HINT] Serial port is busy — close other monitors (Arduino IDE / VS Code / screen) or replug USB.\n",
                    MAX_LOG_BYTES,
                );
            }
            if low.contains("timed out waiting for packet header")
                || low.contains("failed to connect to esp")
            {
                append_bounded(
                    &mut self.output_log,
                    "[HINT] Bootloader sync failed — for ESP-01S, tie GPIO0 to GND while resetting/powering up (3.3V logic); for ESP32 dev boards, hold BOOT during Connecting.\n",
                    MAX_LOG_BYTES,
                );
            }
            if low.contains("invalid option") || low.contains("unknown fqbn") {
                append_bounded(
                    &mut self.output_log,
                    "[HINT] Click 'Board Details' to list valid FQBN option keys/values for your installed core version (e.g. ResetMethod=nodemcu vs dtr).\n",
                    MAX_LOG_BYTES,
                );
            }
        }

        if ctx.input(|i| i.modifiers.command && i.key_pressed(egui::Key::S)) {
            self.save_all();
        }

        let selected_core = core_id_from_fqbn(BOARDS[self.board_idx].fqbn);
        let selected_core_ready = self.bootstrap.cli_ready && is_core_installed(&selected_core);
        let is_esp_board = selected_core == "esp32:esp32" || selected_core == "esp8266:esp8266";
        let busy_setup = self.bootstrap.is_busy();
        let busy_cmd = self.cmd.is_running();

        egui::TopBottomPanel::top("ard_menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.label(
                    egui::RichText::new("ARES · Arduino")
                        .color(theme::ARDUINO_TEAL)
                        .strong(),
                );
                ui.separator();
                ui.menu_button("File", |ui| {
                    if ui.button("Save Sketch (Ctrl+S)").clicked() {
                        self.save_all();
                        ui.close_menu();
                    }
                    if ui.button("Back to Hub").clicked() {
                        go_hub = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("Sketch", |ui| {
                    if ui
                        .add_enabled(!busy_setup && !busy_cmd, egui::Button::new("Verify / Compile"))
                        .clicked()
                    {
                        self.trigger_verify(ctx);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(!busy_setup && !busy_cmd, egui::Button::new("Compile + Upload"))
                        .clicked()
                    {
                        self.trigger_upload(ctx);
                        ui.close_menu();
                    }
                });
                ui.menu_button("Tools", |ui| {
                    if ui.button("Refresh Serial Ports").clicked() {
                        if let Some(e) = self.serial.refresh_ports() {
                            append_bounded(
                                &mut self.output_log,
                                &format!("[ERR] {e}\n"),
                                MAX_LOG_BYTES,
                            );
                        }
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(!busy_setup && !busy_cmd, egui::Button::new("Update Board Indexes"))
                        .clicked()
                    {
                        self.trigger_update_index(ctx);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(!busy_setup && !busy_cmd, egui::Button::new("Show Board Details"))
                        .clicked()
                    {
                        self.trigger_board_details(ctx);
                        ui.close_menu();
                    }
                    if ui
                        .add_enabled(!busy_setup, egui::Button::new("Repair / Reinstall Core"))
                        .clicked()
                    {
                        let core = selected_core.clone();
                        self.bootstrap
                            .start_install(&core, ctx, &mut self.output_log);
                        self.bottom_tab = BottomTab::Output;
                        ui.close_menu();
                    }
                    if ui.button("Serial Monitor").clicked() {
                        self.bottom_tab = BottomTab::SerialMonitor;
                        ui.close_menu();
                    }
                    if ui.button("Serial Plotter").clicked() {
                        self.bottom_tab = BottomTab::SerialPlotter;
                        ui.close_menu();
                    }
                });
            });
        });

        egui::TopBottomPanel::top("ard_toolbar")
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
                    ui.add_enabled_ui(!busy_setup && !busy_cmd, |ui| {
                        if theme::accent_button(ui, "✓ Verify", theme::ARDUINO_TEAL).clicked() {
                            self.trigger_verify(ctx);
                        }
                        if theme::accent_button(ui, "→ Upload", theme::CYAN).clicked() {
                            self.trigger_upload(ctx);
                        }
                    });
                    if ui.button("Save").clicked() {
                        self.save_all();
                    }

                    ui.separator();

                    let mut new_board_idx: Option<usize> = None;
                    egui::ComboBox::from_id_salt("ard_board_sel")
                        .selected_text(BOARDS[self.board_idx].label)
                        .width(245.0)
                        .show_ui(ui, |ui| {
                            for (i, b) in BOARDS.iter().enumerate() {
                                if ui
                                    .selectable_label(self.board_idx == i, b.label)
                                    .clicked()
                                {
                                    new_board_idx = Some(i);
                                }
                            }
                        });
                    if let Some(i) = new_board_idx {
                        self.select_board(i);
                    }

                    self.serial.port_selector_ui(ui, "ard_port_sel", 170.0, &mut self.output_log);

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .selectable_label(
                                self.bottom_tab == BottomTab::SerialPlotter,
                                "📈 Plotter",
                            )
                            .clicked()
                        {
                            self.bottom_tab = BottomTab::SerialPlotter;
                        }
                        if ui
                            .selectable_label(
                                self.bottom_tab == BottomTab::SerialMonitor,
                                "🖥 Monitor",
                            )
                            .clicked()
                        {
                            self.bottom_tab = BottomTab::SerialMonitor;
                        }
                        if ui.selectable_label(self.pinout.visible, "🔌 Pinout").clicked() {
    self.pinout.visible = !self.pinout.visible;
}
                    });
                });
            });

        // Compact FQBN options bar for ESP32 / ESP8266 (including ESP-01S)
        if is_esp_board || !self.board_opts.is_empty() {
            let mut run_details = false;
            let mut apply_esp01 = false;
            egui::TopBottomPanel::top("ard_board_opts")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(16, 22, 31))
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(10.0, 5.0)),
                )
                .show(ctx, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new("FQBN Options:")
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                        ui.add(
                            egui::TextEdit::singleline(&mut self.board_opts)
                                .hint_text("e.g. FlashMode=dout,eesz=1M,FlashFreq=40")
                                .desired_width(400.0),
                        );
                        if BOARDS[self.board_idx].fqbn == "esp8266:esp8266:generic"
                            && ui.small_button("ESP-01S Preset").clicked()
                        {
                            apply_esp01 = true;
                        }
                        if ui
                            .add_enabled(
                                !busy_setup && !busy_cmd,
                                egui::Button::new("Board Details").small(),
                            )
                            .on_hover_text("Prints valid option keys/values for your installed core")
                            .clicked()
                        {
                            run_details = true;
                        }
                        ui.label(
                            egui::RichText::new(BOARDS[self.board_idx].notes)
                                .small()
                                .color(theme::CYAN),
                        );
                    });
                });
            if apply_esp01 {
                self.board_opts = String::from(ESP01S_PRESET_OPTS);
            }
            if run_details {
                self.trigger_board_details(ctx);
            }
        }

        // In-app toolchain installer / missing core / USB permission banner
        let show_setup_banner = busy_setup
            || matches!(
                self.bootstrap.phase,
                BootstrapPhase::NeedsInstall | BootstrapPhase::Failed(_)
            )
            || (!selected_core_ready && !busy_setup);

        if show_setup_banner || self.usb_perm_error {
            egui::TopBottomPanel::top("ard_setup_banner")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(19, 27, 38))
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
                )
                .show(ctx, |ui| {
                    if show_setup_banner {
                        ui.horizontal(|ui| match &self.bootstrap.phase {
                            BootstrapPhase::DownloadingCli
                            | BootstrapPhase::UpdatingIndex
                            | BootstrapPhase::InstallingCore => {
                                ui.label(
                                    egui::RichText::new(&self.bootstrap.status_text)
                                        .color(theme::CYAN)
                                        .small(),
                                );
                                let bar_w = (ui.available_width() - 90.0).max(120.0);
                                ui.add_sized(
                                    [bar_w, 16.0],
                                    egui::ProgressBar::new(self.bootstrap.progress)
                                        .text(format!(
                                            "{}%",
                                            (self.bootstrap.progress * 100.0).round() as u32
                                        ))
                                        .animate(true),
                                );
                                if ui.small_button("Cancel").clicked() {
                                    self.bootstrap.request_cancel();
                                }
                            }
                            BootstrapPhase::Failed(err) => {
                                ui.label(
                                    egui::RichText::new(format!("Setup failed: {err}"))
                                        .color(theme::RED_ERR)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Retry Setup").clicked() {
                                            let core = self.bootstrap.active_core.clone();
                                            self.bootstrap.start_install(
                                                &core,
                                                ctx,
                                                &mut self.output_log,
                                            );
                                            self.bottom_tab = BottomTab::Output;
                                        }
                                    },
                                );
                            }
                            BootstrapPhase::NeedsInstall => {
                                ui.label(
                                    egui::RichText::new(&self.bootstrap.status_text)
                                        .color(theme::AMBER_WARN)
                                        .small(),
                                );
                                ui.with_layout(
                                    egui::Layout::right_to_left(egui::Align::Center),
                                    |ui| {
                                        if ui.small_button("Install Toolchain").clicked() {
                                            self.bootstrap.start_install(
                                                "arduino:avr",
                                                ctx,
                                                &mut self.output_log,
                                            );
                                            self.bottom_tab = BottomTab::Output;
                                        }
                                    },
                                );
                            }
                            BootstrapPhase::Ready => {
                                if !selected_core_ready {
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "Board core '{selected_core}' is not installed in app data yet."
                                        ))
                                        .color(theme::AMBER_WARN)
                                        .small(),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            if ui
                                                .small_button(format!("Install {selected_core}"))
                                                .clicked()
                                            {
                                                self.bootstrap.start_install(
                                                    &selected_core,
                                                    ctx,
                                                    &mut self.output_log,
                                                );
                                                self.bottom_tab = BottomTab::Output;
                                            }
                                        },
                                    );
                                }
                            }
                        });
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
                                        self.usb_perm_error = false;
                                    }
                                    if ui.small_button("Fix USB Permissions").clicked() {
                                        self.fix_usb_permissions(ctx);
                                    }
                                },
                            );
                        });
                    }
                });
        }

        let effective = self.effective_fqbn();
        egui::TopBottomPanel::bottom("ard_status")
            .frame(
                egui::Frame::none()
                    .fill(theme::ARDUINO_TEAL)
                    .inner_margin(egui::Margin::symmetric(10.0, 3.0)),
            )
            .show(ctx, |ui| {
                let dark = egui::Color32::from_rgb(10, 14, 20);
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(format!(
                            "{} ({effective}) on {}  |  User: {}",
                            BOARDS[self.board_idx].label,
                            self.serial.selected_port,
                            self.user
                        ))
                        .color(dark)
                        .small(),
                    );
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let state = if busy_setup {
                            "Installing toolchain..."
                        } else if busy_cmd {
                            "Running..."
                        } else {
                            "Ready"
                        };
                        ui.label(egui::RichText::new(state).color(dark).small().strong());
                    });
                });
            });

        egui::SidePanel::left("ard_rail")
            .resizable(false)
            .exact_width(46.0)
            .show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.add_space(6.0);
                    for (tab, icon, tip) in [
                        (SideTab::Sketchbook, "📁", "Sketchbook"),
                        (SideTab::Boards, "⊞", "Boards Manager"),
                        (SideTab::Libraries, "📚", "Library Manager"),
                        (SideTab::Search, "🔍", "Search Sketch"),
                        (SideTab::Ai, "✦", "Athena AI (BYOK)"),
                    ] {
                        let selected = self.side_tab == tab;
                        if ui
                            .selectable_label(selected, egui::RichText::new(icon).size(18.0))
                            .on_hover_text(tip)
                            .clicked()
                        {
                            self.side_tab = if selected { SideTab::None } else { tab };
                        }
                        ui.add_space(6.0);
                    }
                });
            });

        if self.side_tab != SideTab::None {
            egui::SidePanel::left("ard_drawer")
                .default_width(260.0)
                .show(ctx, |ui| match self.side_tab {
                    SideTab::Sketchbook => {
                        ui.strong("Sketchbook");
                        ui.separator();
                        ui.label(
                            egui::RichText::new(self.project_dir.display().to_string())
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                        ui.add_space(6.0);
                        for i in 0..self.tabs.len() {
                            let label = if self.tabs[i].dirty {
                                format!("{} *", self.tabs[i].name)
                            } else {
                                self.tabs[i].name.clone()
                            };
                            if ui.selectable_label(self.active_tab == i, label).clicked() {
                                self.active_tab = i;
                            }
                        }
                        ui.add_space(8.0);
                        ui.separator();
                        ui.horizontal(|ui| {
                            ui.add(
                                egui::TextEdit::singleline(&mut self.new_tab_name)
                                    .hint_text("helper.h")
                                    .desired_width(145.0),
                            );
                            if ui.button("+ Tab").clicked() && !self.new_tab_name.trim().is_empty()
                            {
                                let name = self.new_tab_name.trim().to_string();
                                self.tabs.push(SketchTab {
                                    name,
                                    content: String::new(),
                                    dirty: true,
                                });
                                self.active_tab = self.tabs.len() - 1;
                                self.new_tab_name.clear();
                            }
                        });
                    }
                    SideTab::Boards => {
                        let mut select_req: Option<usize> = None;
                        let mut install_req: Option<String> = None;
                        let mut refresh_idx = false;

                        ui.horizontal(|ui| {
                            ui.strong("Boards Manager");
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            !busy_setup && !busy_cmd,
                                            egui::Button::new("Refresh Index").small(),
                                        )
                                        .clicked()
                                    {
                                        refresh_idx = true;
                                    }
                                },
                            );
                        });
                        ui.separator();

                        egui::ScrollArea::vertical()
                            .id_salt("ard_boards_scroll")
                            .show(ui, |ui| {
                                ui.label(
                                    egui::RichText::new("Platform Cores")
                                        .small()
                                        .strong()
                                        .color(theme::TEXT_MUTED),
                                );
                                for (core_id, desc) in CORE_LIST {
                                    let installed =
                                        self.bootstrap.cli_ready && is_core_installed(core_id);
                                    ui.group(|ui| {
                                        ui.label(egui::RichText::new(*core_id).strong());
                                        ui.label(
                                            egui::RichText::new(*desc)
                                                .small()
                                                .color(theme::TEXT_MUTED),
                                        );
                                        if installed {
                                            theme::status_dot(ui, theme::GREEN_OK, "Installed");
                                        } else if ui
                                            .add_enabled(
                                                !busy_setup,
                                                egui::Button::new("Install").small(),
                                            )
                                            .clicked()
                                        {
                                            install_req = Some((*core_id).to_string());
                                        }
                                    });
                                }

                                ui.add_space(6.0);
                                ui.collapsing("Configured Board URLs", |ui| {
                                    for url in ADDITIONAL_BOARD_URLS {
                                        ui.label(
                                            egui::RichText::new(*url)
                                                .small()
                                                .color(theme::TEXT_MUTED),
                                        );
                                        ui.add_space(3.0);
                                    }
                                });

                                ui.add_space(8.0);
                                ui.separator();
                                ui.label(
                                    egui::RichText::new("Boards")
                                        .small()
                                        .strong()
                                        .color(theme::TEXT_MUTED),
                                );
                                for (i, b) in BOARDS.iter().enumerate() {
                                    let core = core_id_from_fqbn(b.fqbn);
                                    let installed =
                                        self.bootstrap.cli_ready && is_core_installed(&core);
                                    ui.group(|ui| {
                                        ui.label(egui::RichText::new(b.label).strong());
                                        ui.label(
                                            egui::RichText::new(b.fqbn)
                                                .small()
                                                .color(theme::TEXT_MUTED),
                                        );
                                        ui.horizontal(|ui| {
                                            if ui
                                                .small_button(if self.board_idx == i {
                                                    "Selected"
                                                } else {
                                                    "Select"
                                                })
                                                .clicked()
                                            {
                                                select_req = Some(i);
                                            }
                                            if installed {
                                                theme::status_dot(
                                                    ui,
                                                    theme::GREEN_OK,
                                                    "Ready",
                                                );
                                            } else if ui
                                                .add_enabled(
                                                    !busy_setup,
                                                    egui::Button::new("Install Core").small(),
                                                )
                                                .clicked()
                                            {
                                                install_req = Some(core);
                                            }
                                        });
                                    });
                                }
                            });

                        if let Some(i) = select_req {
                            self.select_board(i);
                        }
                        if refresh_idx {
                            self.trigger_update_index(ctx);
                        }
                        if let Some(core) = install_req {
                            self.bootstrap
                                .start_install(&core, ctx, &mut self.output_log);
                            self.bottom_tab = BottomTab::Output;
                        }
                    }
                    SideTab::Libraries => {
                        ui.strong("Library Manager");
                        ui.separator();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.lib_search)
                                .hint_text("Filter libraries..."),
                        );
                        ui.label(egui::RichText::new("Library Manager").strong().color(theme::TEXT_PRIMARY));
ui.horizontal(|ui| {
    let resp = ui.add(
        egui::TextEdit::singleline(&mut self.lib_filter)
            .hint_text("Search registry (e.g. MPU6050)...")
            .desired_width(ui.available_width() - 62.0),
    );
    let enter = resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
    if ui.button("Search").clicked() || enter {
        let q = self.lib_filter.clone();
        self.trigger_lib_search(q);
    }
});

ui.label(egui::RichText::new(&self.lib_status).small().color(theme::TEXT_MUTED));
ui.separator();

let mut install_target: Option<String> = None;

egui::ScrollArea::vertical()
    .id_salt("lib_manager_scroll")
    .show(ui, |ui| {
        for lib in &self.lib_results {
            let is_installed = self.lib_installed.contains(&lib.name);
            let is_busy = self.lib_installing.as_deref() == Some(lib.name.as_str());

            egui::Frame::none()
                .fill(egui::Color32::from_rgb(14, 21, 32))
                .rounding(egui::Rounding::same(6.0))
                .inner_margin(egui::Margin::same(8.0))
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&lib.name).strong().color(theme::CYAN));
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if is_installed {
                                ui.label(egui::RichText::new("Installed").small().color(theme::GREEN_OK));
                            } else if is_busy {
                                ui.label(egui::RichText::new("Installing...").small().color(theme::AMBER_WARN));
                            } else if ui.small_button("Install").clicked() {
                                install_target = Some(lib.name.clone());
                            }
                        });
                    });
                    if !lib.sentence.is_empty() {
                        ui.label(egui::RichText::new(&lib.sentence).small().color(theme::TEXT_MUTED));
                    }
                });
            ui.add_space(4.0);
        }
    });

if let Some(name) = install_target {
    self.trigger_lib_install(name);
}
                        
                    }
                    SideTab::Search => {
                        ui.strong("Search");
                        ui.separator();
                        ui.add(
                            egui::TextEdit::singleline(&mut self.search_query)
                                .hint_text("Find text in open tabs..."),
                        );
                        if !self.search_query.is_empty() {
                            let needle = self.search_query.to_ascii_lowercase();
                            for (i, tab) in self.tabs.iter().enumerate() {
                                for (ln, line) in tab.content.lines().enumerate() {
                                    if line.to_ascii_lowercase().contains(&needle)
                                        && ui
                                            .small_button(format!(
                                                "{}:{}  {}",
                                                tab.name,
                                                ln + 1,
                                                line.trim()
                                            ))
                                            .clicked()
                                    {
                                        self.active_tab = i;
                                    }
                                }
                            }
                        }
                    }
                  SideTab::Ai => {
                     let active_file = self
                         .tabs
                         .get(self.active_tab)
                         .map(|t| (t.name.as_str(), t.content.as_str()));
                     let board_info = format!(
                         "{} ({})",
                         BOARDS[self.board_idx].label,
                         self.effective_fqbn()
                     );
                     self.athena.show(
                         ui,
                         ctx,
                         "ard",
                         active_file,
                         Some(self.output_log.as_str()),
                         Some(board_info.as_str()),
                     );
                     if let Some(code) = self.athena.take_applied_code() {
    if let Some(tab) = self.tabs.get_mut(self.active_tab) {
        tab.content = code;
        append_bounded(&mut self.output_log, "[ATHENA] Applied code to active tab.\n", MAX_LOG_BYTES);
    }
}
                 }
                    SideTab::None => {}
                });
        }

        egui::TopBottomPanel::bottom("ard_bottom")
            .resizable(true)
            .default_height(210.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.bottom_tab, BottomTab::Output, "Output");
                    ui.selectable_value(
                        &mut self.bottom_tab,
                        BottomTab::SerialMonitor,
                        "Serial Monitor",
                    );
                    ui.selectable_value(
                        &mut self.bottom_tab,
                        BottomTab::SerialPlotter,
                        "Serial Plotter",
                    );
                    ui.separator();

                    if self.bottom_tab != BottomTab::Output {
                        ui.add_enabled_ui(!self.serial.is_active(), |ui| {
                            egui::ComboBox::from_id_salt("ard_baud")
                                .selected_text(self.serial.baud_rate.to_string())
                                .width(78.0)
                                .show_ui(ui, |ui| {
                                    for &b in &[9600, 57600, 115200, 460800, 921600] {
                                        ui.selectable_value(
                                            &mut self.serial.baud_rate,
                                            b,
                                            b.to_string(),
                                        );
                                    }
                                });
                        });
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
                        let (c, txt) = if self.serial.is_connected {
                            (theme::GREEN_OK, "Connected")
                        } else {
                            (theme::TEXT_MUTED, "Idle")
                        };
                        theme::status_dot(ui, c, txt);
                        ui.checkbox(&mut self.serial.auto_scroll, "Auto-scroll");
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            match self.bottom_tab {
                                BottomTab::Output => self.output_log.clear(),
                                BottomTab::SerialMonitor => self.serial_log.clear(),
    BottomTab::SerialPlotter => self.scope.clear(),                    }
                        }
                    });
                });
                ui.separator();

                match self.bottom_tab {
                    BottomTab::Output => {
                        egui::ScrollArea::vertical()
                            .id_salt("ard_out_scroll")
                            .stick_to_bottom(true)
                            .show(ui, |ui| {
                                ui.add(
                                    egui::TextEdit::multiline(&mut self.output_log)
                                        .font(egui::TextStyle::Monospace)
                                        .desired_width(f32::INFINITY)
                                        .interactive(false),
                                );
                            });
                    }
                    BottomTab::SerialMonitor => {
                        let h = (ui.available_height() - 32.0).max(40.0);
                        egui::ScrollArea::vertical()
                            .id_salt("ard_ser_scroll")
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
                    BottomTab::SerialPlotter => {
    ui.columns(2, |cols| {
        self.scope.show(&mut cols[0], ctx);
        egui::ScrollArea::vertical()
            .id_salt("ard_split_term")
            .stick_to_bottom(true)
            .show(&mut cols[1], |ui| {
                ui.add(
                    egui::TextEdit::multiline(&mut self.output_log.as_str())
                        .font(egui::TextStyle::Monospace)
                        .desired_width(f32::INFINITY)
                        .frame(false),
                );
            });
    });
}
                }
            });
   if self.pinout.visible {
    let board_kind = BoardKind::from_arduino_label(BOARDS[self.board_idx].label);
    let active_code = self.tabs.get(self.active_tab).map(|t| t.content.as_str());
    egui::SidePanel::right("ard_pinout_panel")
    .default_width(340.0)
    .min_width(280.0)
    .show(ctx, |ui| {
        self.pinout.show(ui, ctx, board_kind, active_code);
    });
}
        egui::CentralPanel::default().show(ctx, |ui| {
            ui.horizontal(|ui| {
                for i in 0..self.tabs.len() {
                    let title = if self.tabs[i].dirty {
                        format!("{} *", self.tabs[i].name)
                    } else {
                        self.tabs[i].name.clone()
                    };
                    if ui.selectable_label(self.active_tab == i, title).clicked() {
                        self.active_tab = i;
                    }
                }
            });
            ui.separator();
            if let Some(tab) = self.tabs.get_mut(self.active_tab) {
                egui::ScrollArea::vertical()
                    .id_salt("ard_editor_scroll")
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
        });

        go_hub
    }

    fn draw_plotter(&self, ui: &mut egui::Ui) {
        let size = ui.available_size();
        let (resp, painter) = ui.allocate_painter(size, egui::Sense::hover());
        let rect = resp.rect;
        painter.rect_filled(rect, egui::Rounding::same(4.0), theme::BG_DEEP);
        painter.rect_stroke(
            rect,
            egui::Rounding::same(4.0),
            egui::Stroke::new(1.0_f32, theme::BORDER),
        );

        for frac in [0.25, 0.5, 0.75] {
            let y = rect.top() + rect.height() * frac;
            painter.line_segment(
                [egui::pos2(rect.left(), y), egui::pos2(rect.right(), y)],
                egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(28, 34, 46)),
            );
        }

        let mut min_v = f32::INFINITY;
        let mut max_v = f32::NEG_INFINITY;
        for s in &self.plot_series {
            for &v in s {
                if v < min_v {
                    min_v = v;
                }
                if v > max_v {
                    max_v = v;
                }
            }
        }
        if !min_v.is_finite() {
            painter.text(
                rect.center(),
                egui::Align2::CENTER_CENTER,
                "Connect to a port sending numeric lines (e.g. 512 or 1.2,3.4) to plot live",
                egui::FontId::proportional(13.0),
                theme::TEXT_MUTED,
            );
            return;
        }
        if (max_v - min_v).abs() < 1e-4 {
            min_v -= 1.0;
            max_v += 1.0;
        }

        let colors = [
            theme::CYAN,
            theme::ESP_RED,
            theme::GREEN_OK,
            theme::AMBER_WARN,
        ];
        for (idx, series) in self.plot_series.iter().enumerate() {
            if series.len() < 2 {
                continue;
            }
            let n = (series.len() - 1) as f32;
            let pts: Vec<egui::Pos2> = series
                .iter()
                .enumerate()
                .map(|(i, &v)| {
                    let x = rect.left() + 8.0 + (i as f32 / n) * (rect.width() - 16.0).max(1.0);
                    let yn = (v - min_v) / (max_v - min_v);
                    let y = rect.bottom() - 8.0 - yn * (rect.height() - 16.0).max(1.0);
                    egui::pos2(x, y)
                })
                .collect();
            painter.add(egui::Shape::line(pts, egui::Stroke::new(2.0_f32, colors[idx])));
        }
    }
}
fn parse_cli_lib_search(raw: &str) -> Vec<LibEntry> {
    let mut entries = Vec::new();
    let mut current: Option<LibEntry> = None;

    for line in raw.lines() {
        let trimmed = line.trim();
        if let Some(rest) = trimmed.strip_prefix("Name:") {
            if let Some(prev) = current.take() {
                entries.push(prev);
            }
            let name = rest.trim().trim_matches('"').to_string();
            current = Some(LibEntry {
                name,
                author: String::new(),
                sentence: String::new(),
            });
        } else if let Some(entry) = current.as_mut() {
            if let Some(rest) = trimmed.strip_prefix("Author:") {
                entry.author = rest.trim().to_string();
            } else if let Some(rest) = trimmed.strip_prefix("Sentence:") {
                entry.sentence = rest.trim().to_string();
            }
        }
    }
    if let Some(last) = current {
        entries.push(last);
    }
    entries.truncate(60); // Keep UI snappy
    entries
}