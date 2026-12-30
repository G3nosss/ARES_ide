use crate::backend::{
    append_bounded, list_serial_ports, shell_quote, CommandRunner, MAX_LOG_BYTES, NO_PORTS,
};
use crate::bootstrap::{app_data_dir, is_executable};
use crate::theme;
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use crate::pinout::{BoardKind, PinoutPanel};

#[derive(Clone, Copy, PartialEq, Eq)]
enum CubeSection {
    MemoryView,
    ErasingProgramming,
    OptionBytes,
    Security,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Interface {
    Swd,
    Jtag,
    Uart,
    Dfu,
}

impl Interface {
    fn label(self) -> &'static str {
        match self {
            Interface::Swd => "ST-LINK (SWD)",
            Interface::Jtag => "ST-LINK (JTAG)",
            Interface::Uart => "UART (Bootloader)",
            Interface::Dfu => "USB (DFU)",
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BackendPref {
    Auto,
    CubeCli,
    OpenSource,
}

impl BackendPref {
    fn label(self) -> &'static str {
        match self {
            BackendPref::Auto => "Auto",
            BackendPref::CubeCli => "STM32_Programmer_CLI",
            BackendPref::OpenSource => "Open-Source Tools",
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum PendingOp {
    None,
    Connect,
    ReadDump(PathBuf),
    Flash,
    Erase,
    Verify,
    OptionBytes,
    InstallTools,
    FixPermissions,
}

enum StmBannerAction {
    None,
    InstallOpenSource,
    OpenStDownload,
    SaveCustomCli,
    Rescan,
    FixUsb,
    DismissUsb,
}

#[derive(Default)]
struct StmTooling {
    cube_cli: Option<PathBuf>,
    st_flash: Option<PathBuf>,
    st_info: Option<PathBuf>,
    stm32flash: Option<PathBuf>,
    dfu_util: Option<PathBuf>,
}

fn saved_cli_path_file() -> PathBuf {
    app_data_dir().join("stm32_cli_path.txt")
}

fn which_path(name: &str) -> Option<PathBuf> {
    let out = Command::new("sh")
        .arg("-c")
        .arg(format!("command -v {}", shell_quote(name)))
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if s.is_empty() {
        None
    } else {
        Some(PathBuf::from(s))
    }
}

fn detect_stm_tooling() -> StmTooling {
    let mut cube_cli = None;

    if let Ok(saved) = fs::read_to_string(saved_cli_path_file()) {
        let p = PathBuf::from(saved.trim());
        if !saved.trim().is_empty() && is_executable(&p) {
            cube_cli = Some(p);
        }
    }
    if cube_cli.is_none() {
        cube_cli = which_path("STM32_Programmer_CLI");
    }
    if cube_cli.is_none() {
        let mut known = vec![
            PathBuf::from("/usr/local/STMicroelectronics/STM32Cube/STM32CubeProgrammer/bin/STM32_Programmer_CLI"),
            PathBuf::from("/opt/st/stm32cubeprogrammer/bin/STM32_Programmer_CLI"),
            app_data_dir().join("bin").join("STM32_Programmer_CLI"),
        ];
        if let Ok(home) = std::env::var("HOME") {
            known.insert(
                1,
                PathBuf::from(home)
                    .join("STMicroelectronics/STM32Cube/STM32CubeProgrammer/bin/STM32_Programmer_CLI"),
            );
        }
        cube_cli = known.into_iter().find(|p| is_executable(p));
    }

    StmTooling {
        cube_cli,
        st_flash: which_path("st-flash"),
        st_info: which_path("st-info"),
        stm32flash: which_path("stm32flash"),
        dfu_util: which_path("dfu-util"),
    }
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

pub struct StmCubeWorkspace {
    user: String,
    section: CubeSection,
    interface: Interface,
    backend_pref: BackendPref,
    tools: StmTooling,
    custom_cli_input: String,
    serial_ports: Vec<String>,
    selected_uart: String,
    uart_baud: u32,
    swd_freq_khz: u32,
    conn_mode: String,
    reset_mode: String,
    connected: bool,
    pinout: PinoutPanel,
    pending_op: PendingOp,
    usb_perm_error: bool,
    start_addr_str: String,
    read_size_str: String,
    fw_file_path: String,
    verify_after: bool,
    run_after: bool,
    skip_erase: bool,
    full_erase_first: bool,
    rdp_level: String,
    bor_level: String,
    wdg_sw: bool,
    nrst_stop: bool,
    nrst_stdby: bool,
    nboot1: bool,
    ob_extra_args: String,
    wrp_sectors: [bool; 8],
    memory_bytes: Vec<u8>,
    progress: f32,
    log: String,
    cmd: CommandRunner,
}

impl StmCubeWorkspace {
    pub fn new(user: &str) -> Self {
        let (ports, _) = list_serial_ports();
        let first = ports
            .first()
            .cloned()
            .unwrap_or_else(|| String::from(NO_PORTS));

        let tools = detect_stm_tooling();
        let custom_cli_input = tools
            .cube_cli
            .as_ref()
            .map(|p| p.display().to_string())
            .unwrap_or_default();

        let status_summary = if let Some(p) = &tools.cube_cli {
            format!("Detected STM32_Programmer_CLI at {}", p.display())
        } else if tools.st_flash.is_some() || tools.stm32flash.is_some() || tools.dfu_util.is_some() {
            String::from("Using open-source STM32 flashers (st-flash / stm32flash / dfu-util).")
        } else {
            String::from(
                "No STM32 flasher detected. Click Install Open-Source Tools above, or point to STM32_Programmer_CLI.",
            )
        };

        let preview = vec![
            0x00, 0x50, 0x00, 0x20, 0x59, 0x01, 0x00, 0x08, 0xD1, 0x01, 0x00, 0x08, 0xD3, 0x01, 0x00, 0x08,
            0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
            0x41, 0x52, 0x45, 0x53, 0x20, 0x53, 0x54, 0x4D, 0x33, 0x32, 0x20, 0x52, 0x45, 0x41, 0x44, 0x59,
            0x00, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF,
        ];

        Self {
            user: user.to_string(),
            pinout: PinoutPanel::new(true),
            section: CubeSection::MemoryView,
            interface: Interface::Swd,
            backend_pref: BackendPref::Auto,
            tools,
            custom_cli_input,
            serial_ports: ports,
            selected_uart: first,
            uart_baud: 115200,
            swd_freq_khz: 4000,
            conn_mode: String::from("Normal"),
            reset_mode: String::from("SWrst"),
            connected: false,
            pending_op: PendingOp::None,
            usb_perm_error: false,
            start_addr_str: String::from("0x08000000"),
            read_size_str: String::from("0x400"),
            fw_file_path: String::new(),
            verify_after: true,
            run_after: true,
            skip_erase: false,
            full_erase_first: false,
            rdp_level: String::from("AA (Level 0 - Unlocked)"),
            bor_level: String::from("0"),
            wdg_sw: true,
            nrst_stop: true,
            nrst_stdby: true,
            nboot1: true,
            ob_extra_args: String::new(),
            wrp_sectors: [false; 8],
            memory_bytes: preview,
            progress: 0.0,
            log: format!("[ARES STM32] {status_summary}\n"),
            cmd: CommandRunner::new(),
        }
    }

    fn effective_use_cube(&self) -> bool {
        match self.backend_pref {
            BackendPref::Auto => self.tools.cube_cli.is_some(),
            BackendPref::CubeCli => true,
            BackendPref::OpenSource => false,
        }
    }

    fn active_tool_ready(&self) -> bool {
        if self.effective_use_cube() {
            self.tools.cube_cli.is_some()
        } else {
            match self.interface {
                Interface::Swd | Interface::Jtag => {
                    self.tools.st_flash.is_some() && self.tools.st_info.is_some()
                }
                Interface::Uart => self.tools.stm32flash.is_some(),
                Interface::Dfu => self.tools.dfu_util.is_some(),
            }
        }
    }

    fn cube_bin(&self) -> Option<String> {
        self.tools
            .cube_cli
            .as_ref()
            .map(|p| shell_quote(&p.to_string_lossy()))
    }

    fn conn_args(&self) -> String {
        match self.interface {
            Interface::Swd => format!(
                "port=SWD freq={} mode={} reset={}",
                self.swd_freq_khz, self.conn_mode, self.reset_mode
            ),
            Interface::Jtag => format!(
                "port=JTAG freq={} mode={} reset={}",
                self.swd_freq_khz, self.conn_mode, self.reset_mode
            ),
            Interface::Uart => format!(
                "port={} br={}",
                shell_quote(&self.selected_uart),
                self.uart_baud
            ),
            Interface::Dfu => String::from("port=USB1"),
        }
    }

    fn parse_hex_u32(s: &str, fallback: u32) -> u32 {
        let trimmed = s.trim();
        let stripped = trimmed
            .strip_prefix("0x")
            .or_else(|| trimmed.strip_prefix("0X"))
            .unwrap_or(trimmed);
        u32::from_str_radix(stripped, 16).unwrap_or(fallback)
    }

    fn load_bin_file(&mut self) {
        let path = PathBuf::from(self.fw_file_path.trim());
        match fs::read(&path) {
            Ok(bytes) => {
                let len = bytes.len();
                self.memory_bytes = bytes;
                append_bounded(
                    &mut self.log,
                    &format!("[FILE] Loaded {} ({len} bytes)\n", path.display()),
                    MAX_LOG_BYTES,
                );
            }
            Err(e) => append_bounded(
                &mut self.log,
                &format!("[ERR] Failed to open {}: {e}\n", path.display()),
                MAX_LOG_BYTES,
            ),
        }
    }

    fn uart_ready(&mut self) -> bool {
        if self.serial_ports.is_empty() || self.selected_uart == NO_PORTS {
            append_bounded(
                &mut self.log,
                "[ERR] No UART serial port selected. Plug in your USB-UART adapter and click Refresh (⟳).\n",
                MAX_LOG_BYTES,
            );
            return false;
        }
        true
    }

    fn install_open_source_tools(&mut self, ctx: &egui::Context) {
        let cmd = "pkexec sh -c 'apt-get update && apt-get install -y stlink-tools stm32flash dfu-util'";
        self.pending_op = PendingOp::InstallTools;
        self.cmd.run_shell(cmd.to_string(), None, ctx, &mut self.log);
    }

    fn fix_usb_permissions(&mut self, ctx: &egui::Context) {
        let user = os_username();
        if user.is_empty() || user == "root" {
            append_bounded(
                &mut self.log,
                "[ERR] Could not determine non-root Linux username.\n",
                MAX_LOG_BYTES,
            );
            return;
        }
        let cmd = format!(
            "pkexec sh -c 'usermod -aG dialout,plugdev \"$1\" && printf \"SUBSYSTEM==\\\"usb\\\", ATTR{{idVendor}}==\\\"0483\\\", MODE=\\\"0660\\\", GROUP=\\\"plugdev\\\", TAG+=\\\"uaccess\\\"\\n\" > /etc/udev/rules.d/49-ares-stm32.rules && udevadm control --reload-rules && udevadm trigger' _ {} && echo '[PERM] ST-LINK udev rule installed and {} added to dialout/plugdev. Replug USB (and log out/in once for UART dialout).'",
            shell_quote(&user),
            user
        );
        self.pending_op = PendingOp::FixPermissions;
        self.cmd.run_shell(cmd, None, ctx, &mut self.log);
    }

    fn trigger_connect(&mut self, ctx: &egui::Context) {
        if self.interface == Interface::Uart && !self.uart_ready() {
            return;
        }
        self.connected = false;
        self.usb_perm_error = false;
        if self.effective_use_cube() {
            let Some(bin) = self.cube_bin() else {
                append_bounded(
                    &mut self.log,
                    "[ERR] STM32_Programmer_CLI not found. Switch backend to Auto/Open-Source or set CLI path.\n",
                    MAX_LOG_BYTES,
                );
                return;
            };
            let cli = format!("{bin} -c {}", self.conn_args());
            self.pending_op = PendingOp::Connect;
            self.cmd.run_shell(cli, None, ctx, &mut self.log);
        } else {
            let cli = match self.interface {
                Interface::Swd | Interface::Jtag => {
                    if self.tools.st_info.is_none() {
                        append_bounded(
                            &mut self.log,
                            "[ERR] st-info not installed. Click Install Open-Source Tools above.\n",
                            MAX_LOG_BYTES,
                        );
                        return;
                    }
                    String::from("st-info --probe")
                }
                Interface::Uart => {
                    if self.tools.stm32flash.is_none() {
                        append_bounded(
                            &mut self.log,
                            "[ERR] stm32flash not installed. Click Install Open-Source Tools above.\n",
                            MAX_LOG_BYTES,
                        );
                        return;
                    }
                    format!(
                        "stm32flash -b {} {}",
                        self.uart_baud,
                        shell_quote(&self.selected_uart)
                    )
                }
                Interface::Dfu => {
                    if self.tools.dfu_util.is_none() {
                        append_bounded(
                            &mut self.log,
                            "[ERR] dfu-util not installed. Click Install Open-Source Tools above.\n",
                            MAX_LOG_BYTES,
                        );
                        return;
                    }
                    String::from("dfu-util -l")
                }
            };
            self.pending_op = PendingOp::Connect;
            self.cmd.run_shell(cli, None, ctx, &mut self.log);
        }
    }

    fn trigger_read(&mut self, ctx: &egui::Context) {
        if self.interface == Interface::Uart && !self.uart_ready() {
            return;
        }
        let addr = Self::parse_hex_u32(&self.start_addr_str, 0x0800_0000);
        let sz = Self::parse_hex_u32(&self.read_size_str, 0x400).max(16);
        let dump = PathBuf::from("/tmp/ares_dump.bin");
        let _ = fs::remove_file(&dump);

        let cli = if self.effective_use_cube() {
            let Some(bin) = self.cube_bin() else {
                append_bounded(
                    &mut self.log,
                    "[ERR] STM32_Programmer_CLI not found.\n",
                    MAX_LOG_BYTES,
                );
                return;
            };
            format!(
                "{bin} -c {} -u 0x{addr:08X} 0x{sz:X} {}",
                self.conn_args(),
                shell_quote(&dump.to_string_lossy())
            )
        } else {
            match self.interface {
                Interface::Swd | Interface::Jtag => {
                    format!("st-flash read {} 0x{addr:08X} {sz}", shell_quote(&dump.to_string_lossy()))
                }
                Interface::Uart => {
                    format!(
                        "stm32flash -b {} -r {} -S 0x{addr:08X}:{sz} {}",
                        self.uart_baud,
                        shell_quote(&dump.to_string_lossy()),
                        shell_quote(&self.selected_uart)
                    )
                }
                Interface::Dfu => {
                    format!(
                        "dfu-util -a 0 -s 0x{addr:08X}:{sz} -U {}",
                        shell_quote(&dump.to_string_lossy())
                    )
                }
            }
        };

        self.pending_op = PendingOp::ReadDump(dump);
        self.cmd.run_shell(cli, None, ctx, &mut self.log);
    }

    fn trigger_flash(&mut self, ctx: &egui::Context) {
    if self.fw_file_path.trim().is_empty() {
            append_bounded(
                &mut self.log,
                "[ERR] Provide a firmware file path first.\n",
                MAX_LOG_BYTES,
            );
            return;
        }
        if self.interface == Interface::Uart && !self.uart_ready() {
            return;
          }
        let path_trim = self.fw_file_path.trim();
        let addr = Self::parse_hex_u32(&self.start_addr_str, 0x0800_0000);
        let path_q = shell_quote(path_trim);
        let ext = Path::new(path_trim)
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_ascii_lowercase())
            .unwrap_or_default();

        let cli = if self.effective_use_cube() {
            let Some(bin) = self.cube_bin() else {
                append_bounded(
                    &mut self.log,
                    "[ERR] STM32_Programmer_CLI not found.\n",
                    MAX_LOG_BYTES,
                );
                return;
            };
            let mut cmd = format!("{bin} -c {}", self.conn_args());
            if self.full_erase_first {
                cmd.push_str(" -e all");
            }
            if matches!(ext.as_str(), "hex" | "ihex" | "elf") {
                cmd.push_str(&format!(" -w {path_q}"));
            } else {
                cmd.push_str(&format!(" -w {path_q} 0x{addr:08X}"));
            }
            if self.skip_erase {
                cmd.push_str(" --skipErase");
            }
            if self.verify_after {
                cmd.push_str(" -v");
            }
            if self.run_after {
                cmd.push_str(" -rst");
            }
            cmd
        } else {
            match self.interface {
                Interface::Swd | Interface::Jtag => {
                    if ext == "elf" {
                        append_bounded(
                            &mut self.log,
                            "[ERR] st-flash expects .bin or .hex (convert .elf with arm-none-eabi-objcopy or install STM32_Programmer_CLI).\n",
                            MAX_LOG_BYTES,
                        );
                        return;
                    }
                    let mut parts = Vec::new();
                    if self.full_erase_first {
                        parts.push(String::from("st-flash erase"));
                    }
                    let reset_flag = if self.run_after { "--reset " } else { "" };
                    if matches!(ext.as_str(), "hex" | "ihex") {
                        parts.push(format!("st-flash --format ihex {reset_flag}write {path_q}"));
                    } else {
                        parts.push(format!("st-flash {reset_flag}write {path_q} 0x{addr:08X}"));
                    }
                    parts.join(" && ")
                }
                Interface::Uart => {
                    if self.skip_erase {
                        append_bounded(
                            &mut self.log,
                            "[NOTE] stm32flash auto-erases required pages; Skip Erase only applies to STM32_Programmer_CLI.\n",
                            MAX_LOG_BYTES,
                        );
                    }
                    let mut parts = Vec::new();
                    if self.full_erase_first {
                        parts.push(format!(
                            "stm32flash -b {} -o {}",
                            self.uart_baud,
                            shell_quote(&self.selected_uart)
                        ));
                    }
                    let v_flag = if self.verify_after { " -v" } else { "" };
                    let g_flag = if self.run_after {
                        format!(" -g 0x{addr:08X}")
                    } else {
                        String::new()
                    };
                    parts.push(format!(
                        "stm32flash -b {} -w {path_q} -S 0x{addr:08X}{v_flag}{g_flag} {}",
                        self.uart_baud,
                        shell_quote(&self.selected_uart)
                    ));
                    parts.join(" && ")
                }
                Interface::Dfu => {
                    if matches!(ext.as_str(), "hex" | "ihex" | "elf") {
                        append_bounded(
                            &mut self.log,
                            "[ERR] dfu-util flashes raw .bin images (use STM32_Programmer_CLI for .hex/.elf).\n",
                            MAX_LOG_BYTES,
                        );
                        return;
                    }
                    let leave = if self.run_after { ":leave" } else { "" };
                    format!("dfu-util -a 0 -s 0x{addr:08X}{leave} -D {path_q}")
                }
            }
        };

        self.progress = 0.20;
        self.pending_op = PendingOp::Flash;
        self.cmd.run_shell(cli, None, ctx, &mut self.log);
    }

    fn trigger_erase(&mut self, ctx: &egui::Context) {
        if self.interface == Interface::Uart && !self.uart_ready() {
            return;
        }
        let cli = if self.effective_use_cube() {
            let Some(bin) = self.cube_bin() else {
                append_bounded(
                    &mut self.log,
                    "[ERR] STM32_Programmer_CLI not found.\n",
                    MAX_LOG_BYTES,
                );
                return;
            };
            format!("{bin} -c {} -e all", self.conn_args())
        } else {
            match self.interface {
                Interface::Swd | Interface::Jtag => String::from("st-flash erase"),
                Interface::Uart => format!(
                    "stm32flash -b {} -o {}",
                    self.uart_baud,
                    shell_quote(&self.selected_uart)
                ),
                Interface::Dfu => {
                    append_bounded(
                        &mut self.log,
                        "[INFO] Full chip erase is not standardized in dfu-util; use SWD, UART, or STM32_Programmer_CLI.\n",
                        MAX_LOG_BYTES,
                    );
                    return;
                }
            }
        };
        self.pending_op = PendingOp::Erase;
        self.cmd.run_shell(cli, None, ctx, &mut self.log);
    }

    pub fn show(&mut self, ctx: &egui::Context) -> bool {
        let mut go_hub = false;

        let (lines, done) = self.cmd.poll(&mut self.log);
        for l in lines {
            let low = l.to_ascii_lowercase();
            if low.contains("permission denied")
                || low.contains("libusb_error_access")
                || low.contains("access denied")
                || low.contains("insufficient permissions")
            {
                self.usb_perm_error = true;
            }
        }

        if let Some(code) = done {
            let finished = std::mem::replace(&mut self.pending_op, PendingOp::None);
            match finished {
                PendingOp::Connect => {
                    self.connected = code == 0;
                    if code == 0 {
                        append_bounded(&mut self.log, "[STM] Target probe succeeded.\n", MAX_LOG_BYTES);
                    }
                }
                PendingOp::ReadDump(dump_path) => {
                    if code == 0 {
                        match fs::read(&dump_path) {
                            Ok(bytes) => {
                                let len = bytes.len();
                                self.memory_bytes = bytes;
                                append_bounded(
                                    &mut self.log,
                                    &format!("[STM] Loaded {len} bytes from target into Hex viewer.\n"),
                                    MAX_LOG_BYTES,
                                );
                            }
                            Err(e) => append_bounded(
                                &mut self.log,
                                &format!("[ERR] Read completed but failed to open dump: {e}\n"),
                                MAX_LOG_BYTES,
                            ),
                        }
                    }
                }
                PendingOp::Flash | PendingOp::Erase | PendingOp::Verify => {
                    self.progress = if code == 0 { 1.0 } else { 0.0 };
                }
                PendingOp::InstallTools => {
                    self.tools = detect_stm_tooling();
                    append_bounded(
                        &mut self.log,
                        &format!(
                            "[STM] Tool scan updated — st-flash: {}, stm32flash: {}, dfu-util: {}\n",
                            self.tools.st_flash.is_some(),
                            self.tools.stm32flash.is_some(),
                            self.tools.dfu_util.is_some()
                        ),
                        MAX_LOG_BYTES,
                    );
                }
                PendingOp::FixPermissions => {
                    if code == 0 {
                        self.usb_perm_error = false;
                    }
                }
                PendingOp::None | PendingOp::OptionBytes => {}
            }
        }

        let tool_ready = self.active_tool_ready();
        let show_banner = !tool_ready || self.tools.cube_cli.is_none() || self.usb_perm_error;
        let mut banner_action = StmBannerAction::None;

        egui::TopBottomPanel::top("stm_top")
            .frame(
                egui::Frame::none()
                    .fill(theme::BG_CARD)
                    .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                    .inner_margin(egui::Margin::symmetric(12.0, 7.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    if ui.button("← Hub").clicked() {
                        go_hub = true;
                    }
                    
                    ui.label(
                        egui::RichText::new("ARES · STM32CubeProgrammer")
                            .color(theme::STM_BLUE)
                            .strong()
                            .size(15.0),
                    );
                    if ui.selectable_label(self.pinout.visible, "🔌 Pinout").clicked() {
    self.pinout.visible = !self.pinout.visible;
}
                    ui.separator();
                    let (col, lbl) = if self.connected {
                        (theme::GREEN_OK, "Target Connected")
                    } else if self.cmd.is_running() && self.pending_op == PendingOp::Connect {
                        (theme::AMBER_WARN, "Probing...")
                    } else {
                        (theme::TEXT_MUTED, "Not Connected")
                    };
                    theme::status_dot(ui, col, lbl);

                    ui.separator();
                    let mode_lbl = if self.effective_use_cube() {
                        "Backend: CubeCLI"
                    } else {
                        "Backend: Open-Source"
                    };
                    ui.label(egui::RichText::new(mode_lbl).small().color(theme::CYAN));

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            egui::RichText::new(format!("User: {}", self.user))
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                    });
                });
            });

        if show_banner {
            egui::TopBottomPanel::top("stm_setup_banner")
                .frame(
                    egui::Frame::none()
                        .fill(egui::Color32::from_rgb(18, 25, 36))
                        .stroke(egui::Stroke::new(1.0_f32, theme::BORDER))
                        .inner_margin(egui::Margin::symmetric(12.0, 6.0)),
                )
                .show(ctx, |ui| {
                    if self.tools.cube_cli.is_none() {
                        ui.horizontal(|ui| {
                            let msg = if tool_ready {
                                "Using open-source STM32 tools (STM32_Programmer_CLI not found; optional for Option Bytes/.elf)."
                            } else {
                                "No STM32 flasher ready for this interface. Install open-source tools (no login) or point to STM32_Programmer_CLI."
                            };
                            ui.label(
                                egui::RichText::new(msg)
                                    .color(if tool_ready {
                                        theme::TEXT_MUTED
                                    } else {
                                        theme::AMBER_WARN
                                    })
                                    .small(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("ST Download Page").clicked() {
                                        banner_action = StmBannerAction::OpenStDownload;
                                    }
                                    if ui
                                        .add_enabled(
                                            !self.cmd.is_running(),
                                            egui::Button::new("Install Open-Source Tools").small(),
                                        )
                                        .clicked()
                                    {
                                        banner_action = StmBannerAction::InstallOpenSource;
                                    }
                                },
                            );
                        });
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new("STM32_Programmer_CLI path:")
                                    .small()
                                    .color(theme::TEXT_MUTED),
                            );
                            ui.add(
                                egui::TextEdit::singleline(&mut self.custom_cli_input)
                                    .hint_text("/usr/local/STMicroelectronics/.../STM32_Programmer_CLI")
                                    .desired_width(300.0),
                            );
                            if ui.small_button("Use Path").clicked() {
                                banner_action = StmBannerAction::SaveCustomCli;
                            }
                            if ui.small_button("Re-scan").clicked() {
                                banner_action = StmBannerAction::Rescan;
                            }
                        });
                    }

                    if self.usb_perm_error {
                        ui.horizontal(|ui| {
                            ui.label(
                                egui::RichText::new(
                                    "Linux blocked access to ST-LINK / USB / serial port.",
                                )
                                .color(theme::AMBER_WARN)
                                .small(),
                            );
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Dismiss").clicked() {
                                        banner_action = StmBannerAction::DismissUsb;
                                    }
                                    if ui.small_button("Fix ST-LINK / USB Permissions").clicked() {
                                        banner_action = StmBannerAction::FixUsb;
                                    }
                                },
                            );
                        });
                    }
                });
        }

        match banner_action {
            StmBannerAction::None => {}
            StmBannerAction::InstallOpenSource => self.install_open_source_tools(ctx),
            StmBannerAction::OpenStDownload => {
                let _ = Command::new("xdg-open")
                    .arg("https://www.st.com/en/development-tools/stm32cubeprog.html")
                    .spawn();
                append_bounded(
                    &mut self.log,
                    "[INFO] Opened STM32CubeProgrammer download page (requires free myST account).\n",
                    MAX_LOG_BYTES,
                );
            }
            StmBannerAction::SaveCustomCli => {
                let p = PathBuf::from(self.custom_cli_input.trim());
                if is_executable(&p) {
                    let _ = fs::create_dir_all(app_data_dir());
                    let _ = fs::write(saved_cli_path_file(), p.display().to_string());
                    self.tools = detect_stm_tooling();
                    append_bounded(
                        &mut self.log,
                        &format!("[STM] Using STM32_Programmer_CLI at {}\n", p.display()),
                        MAX_LOG_BYTES,
                    );
                } else {
                    append_bounded(
                        &mut self.log,
                        &format!("[ERR] '{}' is not an executable file.\n", p.display()),
                        MAX_LOG_BYTES,
                    );
                }
            }
            StmBannerAction::Rescan => {
                self.tools = detect_stm_tooling();
                append_bounded(
                    &mut self.log,
                    &format!(
                        "[STM] Scan — CubeCLI: {}, st-flash: {}, stm32flash: {}, dfu-util: {}\n",
                        self.tools.cube_cli.is_some(),
                        self.tools.st_flash.is_some(),
                        self.tools.stm32flash.is_some(),
                        self.tools.dfu_util.is_some()
                    ),
                    MAX_LOG_BYTES,
                );
            }
            StmBannerAction::FixUsb => self.fix_usb_permissions(ctx),
            StmBannerAction::DismissUsb => self.usb_perm_error = false,
        }

        egui::SidePanel::right("stm_conn")
            .default_width(255.0)
            .show(ctx, |ui| {
                ui.strong("Target Connection");
                ui.separator();

                ui.horizontal(|ui| {
                    ui.label("Backend:");
                    egui::ComboBox::from_id_salt("stm_backend_pref")
                        .selected_text(self.backend_pref.label())
                        .width(145.0)
                        .show_ui(ui, |ui| {
                            for b in [
                                BackendPref::Auto,
                                BackendPref::CubeCli,
                                BackendPref::OpenSource,
                            ] {
                                ui.selectable_value(&mut self.backend_pref, b, b.label());
                            }
                        });
                });
                ui.add_space(4.0);

                egui::ComboBox::from_id_salt("stm_iface")
                    .selected_text(self.interface.label())
                    .width(ui.available_width() - 8.0)
                    .show_ui(ui, |ui| {
                        for it in [
                            Interface::Swd,
                            Interface::Jtag,
                            Interface::Uart,
                            Interface::Dfu,
                        ] {
                            ui.selectable_value(&mut self.interface, it, it.label());
                        }
                    });
                ui.add_space(6.0);

                match self.interface {
                    Interface::Swd | Interface::Jtag => {
                        ui.horizontal(|ui| {
                            ui.label("Freq (kHz):");
                            egui::ComboBox::from_id_salt("stm_freq")
                                .selected_text(self.swd_freq_khz.to_string())
                                .show_ui(ui, |ui| {
                                    for &f in &[4000, 1800, 950, 480, 125] {
                                        ui.selectable_value(&mut self.swd_freq_khz, f, f.to_string());
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Mode:");
                            egui::ComboBox::from_id_salt("stm_mode")
                                .selected_text(&self.conn_mode)
                                .show_ui(ui, |ui| {
                                    for m in ["Normal", "HOTPLUG", "UR"] {
                                        ui.selectable_value(&mut self.conn_mode, m.to_string(), m);
                                    }
                                });
                        });
                        ui.horizontal(|ui| {
                            ui.label("Reset:");
                            egui::ComboBox::from_id_salt("stm_rst")
                                .selected_text(&self.reset_mode)
                                .show_ui(ui, |ui| {
                                    for r in ["SWrst", "HWrst", "Crst"] {
                                        ui.selectable_value(&mut self.reset_mode, r.to_string(), r);
                                    }
                                });
                        });
                    }
                    Interface::Uart => {
                        ui.horizontal(|ui| {
                            egui::ComboBox::from_id_salt("stm_uart")
                                .selected_text(&self.selected_uart)
                                .width(150.0)
                                .show_ui(ui, |ui| {
                                    for p in &self.serial_ports {
                                        ui.selectable_value(&mut self.selected_uart, p.clone(), p);
                                    }
                                });
                            if ui.small_button("⟳").clicked() {
                                let (list, _) = list_serial_ports();
                                self.serial_ports = list;
                                self.selected_uart = self
                                    .serial_ports
                                    .first()
                                    .cloned()
                                    .unwrap_or_else(|| String::from(NO_PORTS));
                            }
                        });
                        ui.horizontal(|ui| {
                            ui.label("Baud:");
                            egui::ComboBox::from_id_salt("stm_baud")
                                .selected_text(self.uart_baud.to_string())
                                .show_ui(ui, |ui| {
                                    for &b in &[57600, 115200, 230400, 460800] {
                                        ui.selectable_value(&mut self.uart_baud, b, b.to_string());
                                    }
                                });
                        });
                    }
                    Interface::Dfu => {
                        ui.label(
                            egui::RichText::new("Uses USB DFU bootloader (USB1 / dfu-util).")
                                .small()
                                .color(theme::TEXT_MUTED),
                        );
                    }
                }

                ui.add_space(10.0);
                let busy = self.cmd.is_running();
                ui.add_enabled_ui(!busy, |ui| {
                    if ui
                        .vertical_centered_justified(|ui| {
                            theme::accent_button(
                                ui,
                                if self.connected {
                                    "Disconnect"
                                } else {
                                    "Connect / Probe"
                                },
                                if self.connected {
                                    theme::AMBER_WARN
                                } else {
                                    theme::GREEN_OK
                                },
                            )
                        })
                        .inner
                        .clicked()
                    {
                        if self.connected {
                            self.connected = false;
                            append_bounded(&mut self.log, "[STM] Disconnected.\n", MAX_LOG_BYTES);
                        } else {
                            self.trigger_connect(ctx);
                        }
                    }
                });

                ui.add_space(12.0);
                ui.separator();
                ui.strong("Detected Tools");
                ui.add_space(4.0);
                egui::Grid::new("stm_tools_grid")
                    .num_columns(2)
                    .spacing([8.0, 3.0])
                    .show(ui, |ui| {
                        for (name, ok) in [
                            ("CubeCLI", self.tools.cube_cli.is_some()),
                            ("st-flash", self.tools.st_flash.is_some()),
                            ("st-info", self.tools.st_info.is_some()),
                            ("stm32flash", self.tools.stm32flash.is_some()),
                            ("dfu-util", self.tools.dfu_util.is_some()),
                        ] {
                            ui.label(egui::RichText::new(name).small().color(theme::TEXT_MUTED));
                            theme::status_dot(
                                ui,
                                if ok { theme::GREEN_OK } else { theme::RED_ERR },
                                if ok { "OK" } else { "Missing" },
                            );
                            ui.end_row();
                        }
                    });
            });

        egui::SidePanel::left("stm_rail")
            .default_width(180.0)
            .show(ctx, |ui| {
                ui.strong("PROGRAMMER");
                ui.separator();
                for (sec, label) in [
                    (CubeSection::MemoryView, "▦  Memory & File Edit"),
                    (CubeSection::ErasingProgramming, "↓  Erasing & Program"),
                    (CubeSection::OptionBytes, "⚙  Option Bytes"),
                    (CubeSection::Security, "🔒  OB & Write Protect"),
                ] {
                    if ui.selectable_label(self.section == sec, label).clicked() {
                        self.section = sec;
                    }
                    ui.add_space(4.0);
                }
            });

        egui::TopBottomPanel::bottom("stm_log")
            .resizable(true)
            .default_height(180.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.strong("Log");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.small_button("Clear").clicked() {
                            self.log.clear();
                        }
                    });
                });
                ui.separator();
                egui::ScrollArea::vertical()
                    .id_salt("stm_log_scroll")
                    .stick_to_bottom(true)
                    .show(ui, |ui| {
                        ui.add(
                            egui::TextEdit::multiline(&mut self.log)
                                .font(egui::TextStyle::Monospace)
                                .desired_width(f32::INFINITY)
                                .interactive(false),
                        );
                    });
            });
if self.pinout.visible {
    egui::SidePanel::right("stm_pinout_panel")
        .default_width(250.0)
        .show(ctx, |ui| {
            self.pinout.show(ui, ctx, BoardKind::Stm32BluePill, None);
        });
}
        egui::CentralPanel::default().show(ctx, |ui| match self.section {
            CubeSection::MemoryView => {
                ui.horizontal(|ui| {
                    ui.label("Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.start_addr_str).desired_width(100.0));
                    ui.label("Size:");
                    ui.add(egui::TextEdit::singleline(&mut self.read_size_str).desired_width(70.0));
                    ui.add_enabled_ui(!self.cmd.is_running(), |ui| {
                        if theme::accent_button(ui, "Read Target", theme::STM_BLUE).clicked() {
                            self.trigger_read(ctx);
                        }
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Open .bin:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.fw_file_path)
                            .hint_text("/path/to/firmware.bin")
                            .desired_width(300.0),
                    );
                    if ui.button("Load File").clicked() {
                        self.load_bin_file();
                    }
                });
                ui.separator();

                let base = Self::parse_hex_u32(&self.start_addr_str, 0x0800_0000);
                egui::ScrollArea::vertical()
                    .id_salt("stm_hex_scroll")
                    .show(ui, |ui| {
                        ui.monospace(
                            egui::RichText::new(
                                "ADDRESS    00 01 02 03 04 05 06 07  08 09 0A 0B 0C 0D 0E 0F  ASCII",
                            )
                            .color(theme::STM_BLUE),
                        );
                        ui.separator();
                        let max_bytes = self.memory_bytes.len().min(4096);
                        for (row_idx, chunk) in self.memory_bytes[..max_bytes].chunks(16).enumerate()
                        {
                            let addr = base.wrapping_add((row_idx * 16) as u32);
                            let mut hex = String::with_capacity(49);
                            let mut ascii = String::with_capacity(16);
                            for i in 0..16 {
                                if i == 8 {
                                    hex.push(' ');
                                }
                                if let Some(&b) = chunk.get(i) {
                                    hex.push_str(&format!("{b:02X} "));
                                    let ch = if (0x20..=0x7E).contains(&b) {
                                        b as char
                                    } else {
                                        '.'
                                    };
                                    ascii.push(ch);
                                } else {
                                    hex.push_str("   ");
                                    ascii.push(' ');
                                }
                            }
                            ui.monospace(format!("0x{addr:08X} {hex} {ascii}"));
                        }
                        if self.memory_bytes.len() > max_bytes {
                            ui.label(
                                egui::RichText::new(format!(
                                    "... showing first {max_bytes} of {} bytes",
                                    self.memory_bytes.len()
                                ))
                                .color(theme::TEXT_MUTED)
                                .small(),
                            );
                        }
                    });
            }
            CubeSection::ErasingProgramming => {
                ui.heading("Erasing & Programming");
                ui.separator();
                ui.horizontal(|ui| {
                    ui.label("File path:");
                    ui.add(
                        egui::TextEdit::singleline(&mut self.fw_file_path)
                            .hint_text("/path/to/firmware.bin (.hex / .elf)")
                            .desired_width(360.0),
                    );
                });
                ui.horizontal(|ui| {
                    ui.label("Start Address:");
                    ui.add(egui::TextEdit::singleline(&mut self.start_addr_str).desired_width(120.0));
                });
                ui.add_space(8.0);
                ui.checkbox(&mut self.verify_after, "Verify programming");
                ui.checkbox(&mut self.run_after, "Run after programming");
                ui.checkbox(&mut self.skip_erase, "Skip flash erase (CubeCLI)");
                ui.checkbox(&mut self.full_erase_first, "Full chip erase before programming");

                ui.add_space(14.0);
                ui.add_enabled_ui(!self.cmd.is_running(), |ui| {
                    ui.horizontal(|ui| {
                        if theme::accent_button(ui, "Start Programming", theme::STM_BLUE).clicked() {
                            self.trigger_flash(ctx);
                        }
                        if ui.button("Full Chip Erase").clicked() {
                            self.trigger_erase(ctx);
                        }
                        if ui.button("Verify Only").clicked() {
                            if self.effective_use_cube() {
                                if let Some(bin) = self.cube_bin() {
                                    if self.fw_file_path.trim().is_empty() {
                                        append_bounded(
                                            &mut self.log,
                                            "[ERR] Provide a firmware path first.\n",
                                            MAX_LOG_BYTES,
                                        );
                                    } else {
                                        let cli = format!(
                                            "{bin} -c {} -v {}",
                                            self.conn_args(),
                                            shell_quote(self.fw_file_path.trim())
                                        );
                                        self.pending_op = PendingOp::Verify;
                                        self.cmd.run_shell(cli, None, ctx, &mut self.log);
                                    }
                                }
                            } else {
                                append_bounded(
                                    &mut self.log,
                                    "[INFO] Open-source flashers verify during write (use STM32_Programmer_CLI for standalone verify).\n",
                                    MAX_LOG_BYTES,
                                );
                            }
                        }
                    });
                });

                ui.add_space(14.0);
                let pct = if self.cmd.is_running() {
                    0.55
                } else {
                    self.progress
                };
                ui.add(egui::ProgressBar::new(pct).text(if self.cmd.is_running() {
                    "Working..."
                } else if self.progress >= 1.0 {
                    "Complete"
                } else {
                    "Idle"
                }));
            }
            CubeSection::OptionBytes => {
                ui.heading("Option Bytes");
                ui.separator();
                if !self.effective_use_cube() {
                    ui.label(
                        egui::RichText::new(
                            "Option Bytes require STM32_Programmer_CLI (not available in st-flash/stm32flash).",
                        )
                        .color(theme::AMBER_WARN)
                        .small(),
                    );
                    ui.add_space(6.0);
                }
                egui::Grid::new("stm_ob_grid")
                    .num_columns(2)
                    .spacing([18.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("Read Out Protection (RDP)");
                        egui::ComboBox::from_id_salt("stm_rdp")
                            .selected_text(&self.rdp_level)
                            .show_ui(ui, |ui| {
                                ui.selectable_value(
                                    &mut self.rdp_level,
                                    String::from("AA (Level 0 - Unlocked)"),
                                    "AA (Level 0 - Unlocked)",
                                );
                                ui.selectable_value(
                                    &mut self.rdp_level,
                                    String::from("BB (Level 1 - Protected)"),
                                    "BB (Level 1 - Protected)",
                                );
                            });
                        ui.end_row();

                        ui.label("BOR Level");
                        egui::ComboBox::from_id_salt("stm_bor")
                            .selected_text(&self.bor_level)
                            .show_ui(ui, |ui| {
                                for lvl in ["0", "1", "2", "3", "4"] {
                                    ui.selectable_value(&mut self.bor_level, lvl.to_string(), lvl);
                                }
                            });
                        ui.end_row();

                        ui.label("WDG_SW (Software Watchdog)");
                        ui.checkbox(&mut self.wdg_sw, "Enabled");
                        ui.end_row();
                        ui.label("nRST_STOP");
                        ui.checkbox(&mut self.nrst_stop, "No reset in Stop");
                        ui.end_row();
                        ui.label("nRST_STDBY");
                        ui.checkbox(&mut self.nrst_stdby, "No reset in Standby");
                        ui.end_row();
                        ui.label("nBOOT1");
                        ui.checkbox(&mut self.nboot1, "High");
                        ui.end_row();
                    });

                ui.add_space(10.0);
                ui.label(
                    egui::RichText::new("RDP Level 2 (permanent lock) is intentionally excluded to prevent bricking dev boards.")
                        .color(theme::AMBER_WARN)
                        .small(),
                );
                ui.add_space(8.0);
                ui.add_enabled_ui(!self.cmd.is_running() && self.tools.cube_cli.is_some(), |ui| {
                    if theme::accent_button(ui, "Apply Option Bytes", theme::STM_BLUE).clicked() {
                        if let Some(bin) = self.cube_bin() {
                            let rdp = if self.rdp_level.starts_with("BB") {
                                "0xBB"
                            } else {
                                "0xAA"
                            };
                            let cli = format!(
                                "{bin} -c {} -ob RDP={rdp} BOR_LEV={} WDG_SW={}",
                                self.conn_args(),
                                self.bor_level,
                                if self.wdg_sw { 1 } else { 0 }
                            );
                            self.pending_op = PendingOp::OptionBytes;
                            self.cmd.run_shell(cli, None, ctx, &mut self.log);
                        }
                    }
                });
            }
            CubeSection::Security => {
                ui.heading("Write Protection (WRP Sectors)");
                ui.separator();
                ui.horizontal_wrapped(|ui| {
                    for i in 0..8 {
                        ui.checkbox(&mut self.wrp_sectors[i], format!("Sector {i}"));
                    }
                });
                ui.add_space(8.0);
                ui.label(
                    egui::RichText::new(
                        "Exact write-protection flag names vary by STM32 family (e.g., WRP/nWRP). Click Read Option Bytes first, then enter family-specific -ob flags below:",
                    )
                    .small()
                    .color(theme::TEXT_MUTED),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.ob_extra_args)
                        .hint_text("e.g. WRP1A_STRT=0x0 WRP1A_END=0x3")
                        .desired_width(360.0),
                );
                ui.add_space(12.0);
                ui.add_enabled_ui(!self.cmd.is_running() && self.tools.cube_cli.is_some(), |ui| {
                    ui.horizontal(|ui| {
                        if ui.button("Read Option Bytes").clicked() {
                            if let Some(bin) = self.cube_bin() {
                                let cli = format!("{bin} -c {} -ob displ", self.conn_args());
                                self.pending_op = PendingOp::OptionBytes;
                                self.cmd.run_shell(cli, None, ctx, &mut self.log);
                            }
                        }
                        if theme::accent_button(ui, "Apply Custom -ob Flags", theme::STM_BLUE)
                            .clicked()
                            && !self.ob_extra_args.trim().is_empty()
                        {
                            if let Some(bin) = self.cube_bin() {
                                let cli = format!(
                                    "{bin} -c {} -ob {}",
                                    self.conn_args(),
                                    self.ob_extra_args.trim()
                                );
                                self.pending_op = PendingOp::OptionBytes;
                                self.cmd.run_shell(cli, None, ctx, &mut self.log);
                            }
                        }
                    });
                });
            }
        });

        go_hub
    }
}