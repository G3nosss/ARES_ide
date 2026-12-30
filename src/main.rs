mod bootstrap;
mod backend;
mod screens;
mod theme;
mod workspaces;
mod athena;
mod profile;
mod pinout;
mod scope;

use backend::{spawn_workspace_window, WorkspaceKind};
use eframe::egui;
use screens::hub::{HubAction, HubScreen};
use screens::login::LoginScreen;
use workspaces::arduino::ArduinoWorkspace;
use workspaces::esp_idf::EspIdfWorkspace;
use workspaces::stm_cube::StmCubeWorkspace;

fn parse_args() -> (Option<WorkspaceKind>, String) {
    let mut args = std::env::args().skip(1);
    let mut workspace = None;
    let mut user = String::from("ar3s");

    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--workspace" => {
                if let Some(val) = args.next() {
                    workspace = WorkspaceKind::from_arg(&val);
                }
            }
            "--user" => {
                if let Some(val) = args.next() {
                    if !val.trim().is_empty() {
                        user = val;
                    }
                }
            }
            _ => {}
        }
    }
    (workspace, user)
}

fn main() -> eframe::Result {
    let (start_ws, user) = parse_args();
    let (title, size) = match start_ws {
        Some(kind) => (kind.title(), [1280.0, 760.0]),
        None => ("ARES IDE", [1120.0, 700.0]),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(size)
            .with_min_inner_size([920.0, 580.0])
            .with_title(title),
        ..Default::default()
    };

    eframe::run_native(
        title,
        options,
      Box::new(move |cc| {
    egui_extras::install_image_loaders(&cc.egui_ctx);
    Ok(Box::new(AresApp::new(cc, start_ws, user)))
}),
    )
}

enum AppScreen {
    Login(LoginScreen),
    Hub(HubScreen),
    Arduino(ArduinoWorkspace),
    Esp(EspIdfWorkspace),
    Stm(StmCubeWorkspace),
}

struct AresApp {
    username: String,
    screen: AppScreen,
}

impl AresApp {
    fn new(cc: &eframe::CreationContext<'_>, start_ws: Option<WorkspaceKind>, user: String) -> Self {
        theme::apply_base_theme(&cc.egui_ctx);
        let screen = match start_ws {
            Some(WorkspaceKind::Arduino) => AppScreen::Arduino(ArduinoWorkspace::new(&user)),
            Some(WorkspaceKind::Esp) => AppScreen::Esp(EspIdfWorkspace::new(&user)),
            Some(WorkspaceKind::Stm) => AppScreen::Stm(StmCubeWorkspace::new(&user)),
            None => AppScreen::Login(LoginScreen::new()),
        };
        Self {
            username: user,
            screen,
        }
    }

    fn switch_to_workspace(&mut self, ctx: &egui::Context, kind: WorkspaceKind) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(kind.title().to_string()));
        self.screen = match kind {
            WorkspaceKind::Arduino => AppScreen::Arduino(ArduinoWorkspace::new(&self.username)),
            WorkspaceKind::Esp => AppScreen::Esp(EspIdfWorkspace::new(&self.username)),
            WorkspaceKind::Stm => AppScreen::Stm(StmCubeWorkspace::new(&self.username)),
        };
    }

    fn switch_to_hub(&mut self, ctx: &egui::Context) {
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(String::from("ARES IDE — Hub")));
        self.screen = AppScreen::Hub(HubScreen::new());
    }
}

impl eframe::App for AresApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut go_hub = false;
        let mut sign_out = false;
        let mut authed_user: Option<String> = None;
        let mut hub_action: Option<HubAction> = None;

        match &mut self.screen {
            AppScreen::Login(login) => {
                authed_user = login.show(ctx);
            }
            AppScreen::Hub(hub) => {
                hub_action = hub.show(ctx, &self.username);
            }
            AppScreen::Arduino(ws) => {
                go_hub = ws.show(ctx);
            }
            AppScreen::Esp(ws) => {
                go_hub = ws.show(ctx);
            }
            AppScreen::Stm(ws) => {
                go_hub = ws.show(ctx);
            }
        }

        if let Some(u) = authed_user {
            self.username = u;
            self.switch_to_hub(ctx);
        }

        if let Some(action) = hub_action {
            match action {
                HubAction::SignOut => sign_out = true,
                HubAction::Launch(kind, new_window) => {
                    if new_window {
                        if let Err(e) = spawn_workspace_window(kind, &self.username) {
                            if let AppScreen::Hub(hub) = &mut self.screen {
                                hub.status_msg = Some(format!("{e} — opening in this window."));
                            }
                            self.switch_to_workspace(ctx, kind);
                        } else if let AppScreen::Hub(hub) = &mut self.screen {
                            hub.status_msg = Some(format!("Launched {} in a new window.", kind.title()));
                        }
                    } else {
                        self.switch_to_workspace(ctx, kind);
                    }
                }
            }
        }

        if go_hub {
            self.switch_to_hub(ctx);
        }
        if sign_out {
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(String::from("ARES IDE")));
            self.screen = AppScreen::Login(LoginScreen::new());
        }
    }
}
