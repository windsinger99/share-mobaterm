use crate::model::*;
use crate::ssh::{self, ConnHandles, SftpCmd, SftpEntry, UiEvent};
use crate::terminal::{show_terminal, EventProxy, Palette, Terminal};
use alacritty_terminal::event::Event as TermEvent;
use egui::{Color32, RichText};
use std::collections::BTreeMap;
use std::sync::Arc;
use tokio::sync::oneshot;

#[derive(PartialEq, Clone, Copy)]
enum SidebarTab {
    Sessions,
    Tools,
    Macros,
}

#[derive(PartialEq, Clone, Copy)]
enum TabStatus {
    Connecting,
    Connected,
    Closed,
}

struct Tab {
    id: String,
    config: SessionConfig,
    password: String,
    passphrase: String,
    title: String,
    status: TabStatus,
    status_msg: String,
    terminal: Terminal,
    term_events: std::sync::mpsc::Receiver<TermEvent>,
    events: crossbeam_channel::Receiver<UiEvent>,
    handles: Option<ConnHandles>,
    sftp_path: String,
    sftp_path_input: String,
    sftp_entries: Vec<SftpEntry>,
    sftp_selected: Option<String>,
    sftp_status: String,
}

enum Prompt {
    HostKey {
        tab_id: String,
        fingerprint: String,
        changed: bool,
        responder: oneshot::Sender<bool>,
    },
    Auth {
        name: String,
        instructions: String,
        fields: Vec<(String, bool, String)>,
        responder: oneshot::Sender<Vec<String>>,
    },
}

struct Editor {
    config: SessionConfig,
    password: String,
    passphrase: String,
    is_new: bool,
}

enum SftpDialog {
    Mkdir(String),
    Rename(String, String),
    Delete(String, bool),
}

pub struct App {
    store: Store,
    runtime: Arc<tokio::runtime::Runtime>,
    tabs: Vec<Tab>,
    active: Option<usize>,
    sidebar_tab: SidebarTab,
    quick_connect: String,
    session_search: String,
    editor: Option<Editor>,
    settings_open: bool,
    prompt: Option<Prompt>,
    sftp_dialog: Option<SftpDialog>,
    status: String,
    tool_host: String,
    tool_port: String,
    tool_output: String,
    tool_rx: Option<crossbeam_channel::Receiver<String>>,
    macro_name: String,
    macro_cmd: String,
    key_output: String,
    pending_autoconnect: Option<String>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        setup_fonts(&cc.egui_ctx);
        setup_style(&cc.egui_ctx);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .expect("tokio runtime");
        Self {
            store: Store::load(),
            runtime: Arc::new(runtime),
            tabs: Vec::new(),
            active: None,
            sidebar_tab: SidebarTab::Sessions,
            quick_connect: String::new(),
            session_search: String::new(),
            editor: None,
            settings_open: false,
            prompt: None,
            sftp_dialog: None,
            status: "준비됨".into(),
            tool_host: String::new(),
            tool_port: "22".into(),
            tool_output: String::new(),
            tool_rx: None,
            macro_name: String::new(),
            macro_cmd: String::new(),
            key_output: String::new(),
            pending_autoconnect: std::env::args()
                .skip_while(|a| a != "--connect")
                .nth(1),
        }
    }

    fn connect(&mut self, ctx: &egui::Context, config: SessionConfig, password: String, passphrase: String) {
        // 최근 세션 기록
        self.store.recent.retain(|id| id != &config.id);
        self.store.recent.insert(0, config.id.clone());
        self.store.recent.truncate(10);
        self.store.save();

        let (term_tx, term_rx) = std::sync::mpsc::channel();
        let terminal = Terminal::new(
            100,
            30,
            self.store.settings.scrollback,
            EventProxy { tx: term_tx },
        );
        let (event_tx, event_rx) = crossbeam_channel::unbounded();
        let handles = ssh::spawn_connection(
            &self.runtime,
            ssh::ConnectParams {
                config: config.clone(),
                password: password.clone(),
                passphrase: passphrase.clone(),
                known_hosts: self.store.known_hosts.clone(),
                cols: 100,
                rows: 30,
            },
            event_tx,
            ctx.clone(),
        );
        let title = config.display_name().to_string();
        self.tabs.push(Tab {
            id: uuid::Uuid::new_v4().to_string(),
            config,
            password,
            passphrase,
            title,
            status: TabStatus::Connecting,
            status_msg: "연결 중…".into(),
            terminal,
            term_events: term_rx,
            events: event_rx,
            handles: Some(handles),
            sftp_path: String::new(),
            sftp_path_input: String::new(),
            sftp_entries: Vec::new(),
            sftp_selected: None,
            sftp_status: String::new(),
        });
        self.active = Some(self.tabs.len() - 1);
    }

    fn connect_saved(&mut self, ctx: &egui::Context, session_id: &str) {
        if let Some(config) = self.store.sessions.iter().find(|s| s.id == session_id).cloned() {
            let password = if config.save_password {
                secret_get(&config.id, "password").unwrap_or_default()
            } else {
                String::new()
            };
            let passphrase = if config.save_password {
                secret_get(&config.id, "passphrase").unwrap_or_default()
            } else {
                String::new()
            };
            self.connect(ctx, config, password, passphrase);
        }
    }

    fn poll_events(&mut self, ctx: &egui::Context) {
        for tab in &mut self.tabs {
            while let Ok(event) = tab.events.try_recv() {
                match event {
                    UiEvent::Log(msg) => {
                        tab.terminal
                            .feed(format!("\x1b[90m{msg}\x1b[0m\r\n").as_bytes());
                    }
                    UiEvent::Connected => {
                        tab.status = TabStatus::Connected;
                        tab.status_msg = format!("{}@{} 연결됨", tab.config.username, tab.config.host);
                    }
                    UiEvent::Data(bytes) => {
                        tab.terminal.feed(&bytes);
                    }
                    UiEvent::Closed(msg) => {
                        tab.status = TabStatus::Closed;
                        tab.status_msg = msg;
                    }
                    UiEvent::Error(msg) => {
                        tab.status = TabStatus::Closed;
                        tab.status_msg = msg.clone();
                        tab.terminal
                            .feed(format!("\r\n\x1b[31m{msg}\x1b[0m\r\n").as_bytes());
                    }
                    UiEvent::HostKeyPrompt {
                        fingerprint,
                        changed,
                        responder,
                    } => {
                        self.prompt = Some(Prompt::HostKey {
                            tab_id: tab.id.clone(),
                            fingerprint,
                            changed,
                            responder,
                        });
                    }
                    UiEvent::AuthPrompt {
                        name,
                        instructions,
                        prompts,
                        responder,
                    } => {
                        self.prompt = Some(Prompt::Auth {
                            name,
                            instructions,
                            fields: prompts.into_iter().map(|(p, e)| (p, e, String::new())).collect(),
                            responder,
                        });
                    }
                    UiEvent::SftpList { path, entries } => {
                        tab.sftp_path = path.clone();
                        tab.sftp_path_input = path;
                        tab.sftp_entries = entries;
                        tab.sftp_selected = None;
                        tab.sftp_status = String::new();
                    }
                    UiEvent::SftpDone(msg) => {
                        tab.sftp_status = msg;
                        if let Some(h) = &tab.handles {
                            let _ = h.sftp.send(SftpCmd::List(tab.sftp_path.clone()));
                        }
                    }
                    UiEvent::SftpError(msg) => {
                        tab.sftp_status = msg;
                    }
                }
            }
            while let Ok(event) = tab.term_events.try_recv() {
                match event {
                    TermEvent::PtyWrite(text) => {
                        if let Some(h) = &tab.handles {
                            let _ = h.input.send(text.into_bytes());
                        }
                    }
                    TermEvent::ClipboardStore(_, text) => {
                        ctx.copy_text(text);
                    }
                    TermEvent::Title(title) => {
                        if !title.is_empty() {
                            tab.title = title;
                        }
                    }
                    _ => {}
                }
            }
        }
        if let Some(rx) = &self.tool_rx {
            if let Ok(msg) = rx.try_recv() {
                self.tool_output = msg;
                self.tool_rx = None;
            }
        }
    }

    fn close_tab(&mut self, index: usize) {
        if index < self.tabs.len() {
            let tab = self.tabs.remove(index);
            if let Some(h) = &tab.handles {
                let _ = h.disconnect.send(());
            }
            self.active = if self.tabs.is_empty() {
                None
            } else {
                Some(index.min(self.tabs.len() - 1))
            };
        }
    }
}

fn setup_fonts(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "pretendard".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../assets/Pretendard-Regular.otf"))),
    );
    fonts.font_data.insert(
        "pretendard-bold".into(),
        Arc::new(egui::FontData::from_static(include_bytes!("../assets/Pretendard-Bold.otf"))),
    );
    fonts
        .families
        .entry(egui::FontFamily::Proportional)
        .or_default()
        .insert(0, "pretendard".into());
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .push("pretendard".into());
    ctx.set_fonts(fonts);
}

fn setup_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(6.0, 4.0);
    style.spacing.button_padding = egui::vec2(8.0, 4.0);
    ctx.set_style(style);
    ctx.set_visuals(egui::Visuals::light());
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if let Some(target) = self.pending_autoconnect.take() {
            if let Some(session) = self
                .store
                .sessions
                .iter()
                .find(|s| s.id == target || s.display_name() == target)
                .cloned()
            {
                let password = secret_get(&session.id, "password").unwrap_or_default();
                let passphrase = secret_get(&session.id, "passphrase").unwrap_or_default();
                self.connect(ctx, session, password, passphrase);
            }
        }
        self.poll_events(ctx);
        self.menu_bar(ctx);
        self.toolbar(ctx);
        self.status_bar(ctx);
        if self.store.settings.show_sidebar {
            self.sidebar(ctx);
        }
        if self.store.settings.show_sftp && self.active.is_some() {
            self.sftp_panel(ctx);
        }
        self.central(ctx);
        self.editor_window(ctx);
        self.settings_window(ctx);
        self.prompt_window(ctx);
        self.sftp_dialog_window(ctx);
    }
}

impl App {
    fn menu_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("menu").show(ctx, |ui| {
            egui::menu::bar(ui, |ui| {
                ui.menu_button("터미널", |ui| {
                    if ui.button("새 세션").clicked() {
                        self.open_editor_new();
                        ui.close_menu();
                    }
                    if ui.button("홈").clicked() {
                        self.active = None;
                        ui.close_menu();
                    }
                    ui.separator();
                    if ui.button("종료").clicked() {
                        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                    }
                });
                ui.menu_button("세션", |ui| {
                    if ui.button("세션 추가").clicked() {
                        self.open_editor_new();
                        ui.close_menu();
                    }
                    let sessions: Vec<(String, String)> = self
                        .store
                        .sessions
                        .iter()
                        .map(|s| (s.id.clone(), s.display_name().to_string()))
                        .collect();
                    for (id, name) in sessions {
                        if ui.button(name).clicked() {
                            self.connect_saved(ctx, &id);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("보기", |ui| {
                    let mut changed = false;
                    changed |= ui
                        .checkbox(&mut self.store.settings.show_sidebar, "세션 패널")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.show_sftp, "SFTP 패널")
                        .changed();
                    changed |= ui
                        .checkbox(&mut self.store.settings.dark_terminal, "어두운 터미널")
                        .changed();
                    if changed {
                        self.store.save();
                    }
                });
                ui.menu_button("도구", |ui| {
                    if ui.button("포트 확인 / DNS / 키 생성").clicked() {
                        self.sidebar_tab = SidebarTab::Tools;
                        self.store.settings.show_sidebar = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("설정", |ui| {
                    if ui.button("환경 설정").clicked() {
                        self.settings_open = true;
                        ui.close_menu();
                    }
                });
                ui.menu_button("매크로", |ui| {
                    let macros = self.store.macros.clone();
                    for m in macros {
                        if ui.button(&m.name).clicked() {
                            self.run_macro(&m.command);
                            ui.close_menu();
                        }
                    }
                });
                ui.menu_button("도움말", |ui| {
                    ui.label("MobaTerm 0.2.3 (Rust)");
                    ui.label("MobaXterm 스타일 SSH/SFTP 클라이언트");
                });
            });
        });
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if toolbar_button(ui, "🖥", "세션") {
                    self.open_editor_new();
                }
                if toolbar_button(ui, "☰", "세션 목록") {
                    self.sidebar_tab = SidebarTab::Sessions;
                    self.store.settings.show_sidebar = true;
                }
                if toolbar_button(ui, "⚒", "도구") {
                    self.sidebar_tab = SidebarTab::Tools;
                    self.store.settings.show_sidebar = true;
                }
                if toolbar_button(ui, "▶", "매크로") {
                    self.sidebar_tab = SidebarTab::Macros;
                    self.store.settings.show_sidebar = true;
                }
                if toolbar_button(ui, "⚙", "설정") {
                    self.settings_open = true;
                }
                ui.separator();
                ui.label("빠른 연결:");
                let edit = ui.add(
                    egui::TextEdit::singleline(&mut self.quick_connect)
                        .hint_text("user@host 또는 user@host:port")
                        .desired_width(260.0),
                );
                let go = ui.button("연결").clicked()
                    || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)));
                if go {
                    self.quick_connect_go(ctx);
                }
            });
        });
    }

    fn quick_connect_go(&mut self, ctx: &egui::Context) {
        let text = self.quick_connect.trim().to_string();
        if text.is_empty() {
            return;
        }
        let (user, hostport) = match text.split_once('@') {
            Some((u, h)) => (u.to_string(), h.to_string()),
            None => (
                std::env::var("USERNAME")
                    .or_else(|_| std::env::var("USER"))
                    .unwrap_or_default(),
                text.clone(),
            ),
        };
        let (host, port) = match hostport.rsplit_once(':') {
            Some((h, p)) if p.parse::<u16>().is_ok() => (h.to_string(), p.parse().unwrap()),
            _ => (hostport, 22),
        };
        let mut config = SessionConfig::new();
        config.name = host.clone();
        config.host = host;
        config.port = port;
        config.username = user;
        self.connect(ctx, config, String::new(), String::new());
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let (dot, text) = match self.active.and_then(|i| self.tabs.get(i)) {
                    Some(tab) => {
                        let color = match tab.status {
                            TabStatus::Connected => Color32::from_rgb(0x2e, 0xa0, 0x43),
                            TabStatus::Connecting => Color32::from_rgb(0xd4, 0x8a, 0x00),
                            TabStatus::Closed => Color32::from_rgb(0xc0, 0x39, 0x2b),
                        };
                        (
                            color,
                            format!(
                                "{} · {}x{} · UTF-8",
                                tab.status_msg, tab.terminal.cols, tab.terminal.rows
                            ),
                        )
                    }
                    None => (Color32::GRAY, self.status.clone()),
                };
                ui.colored_label(dot, "●");
                ui.label(text);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label("MobaTerm Rust");
                });
            });
        });
    }

    fn open_editor_new(&mut self) {
        self.editor = Some(Editor {
            config: SessionConfig::new(),
            password: String::new(),
            passphrase: String::new(),
            is_new: true,
        });
    }

    fn run_macro(&mut self, command: &str) {
        if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
            if let Some(h) = &tab.handles {
                let _ = h.input.send(format!("{command}\n").into_bytes());
            }
        } else {
            self.status = "먼저 세션에 연결하세요.".into();
        }
    }
}

fn toolbar_button(ui: &mut egui::Ui, icon: &str, label: &str) -> bool {
    ui.add(egui::Button::new(format!("{icon}\n{label}")).min_size(egui::vec2(56.0, 44.0)))
        .clicked()
}

impl App {
    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .resizable(true)
            .default_width(250.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.sidebar_tab, SidebarTab::Sessions, "세션");
                    ui.selectable_value(&mut self.sidebar_tab, SidebarTab::Tools, "도구");
                    ui.selectable_value(&mut self.sidebar_tab, SidebarTab::Macros, "매크로");
                });
                ui.separator();
                match self.sidebar_tab {
                    SidebarTab::Sessions => self.sessions_panel(ui, ctx),
                    SidebarTab::Tools => self.tools_panel(ui),
                    SidebarTab::Macros => self.macros_panel(ui),
                }
            });
    }

    fn sessions_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.session_search)
                    .hint_text("세션 검색")
                    .desired_width(150.0),
            );
            if ui.button("＋ 추가").clicked() {
                self.open_editor_new();
            }
        });
        ui.separator();
        let search = self.session_search.to_lowercase();
        let mut groups: BTreeMap<String, Vec<SessionConfig>> = BTreeMap::new();
        for s in &self.store.sessions {
            if !search.is_empty()
                && !s.display_name().to_lowercase().contains(&search)
                && !s.host.to_lowercase().contains(&search)
            {
                continue;
            }
            let folder = if s.folder.is_empty() {
                "기본".to_string()
            } else {
                s.folder.clone()
            };
            groups.entry(folder).or_default().push(s.clone());
        }
        let mut connect_id: Option<String> = None;
        let mut edit_id: Option<String> = None;
        let mut duplicate_id: Option<String> = None;
        let mut delete_id: Option<String> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            if groups.is_empty() {
                ui.label("저장된 세션이 없습니다.\n＋ 추가로 SSH 세션을 만드세요.");
            }
            for (folder, sessions) in &groups {
                egui::CollapsingHeader::new(format!("▶ {folder}"))
                    .default_open(true)
                    .show(ui, |ui| {
                        for s in sessions {
                            let label = format!("🖥 {}  ({}@{})", s.display_name(), s.username, s.host);
                            let resp = ui.selectable_label(false, label);
                            if resp.double_clicked() {
                                connect_id = Some(s.id.clone());
                            }
                            resp.context_menu(|ui| {
                                if ui.button("연결").clicked() {
                                    connect_id = Some(s.id.clone());
                                    ui.close_menu();
                                }
                                if ui.button("편집").clicked() {
                                    edit_id = Some(s.id.clone());
                                    ui.close_menu();
                                }
                                if ui.button("복제").clicked() {
                                    duplicate_id = Some(s.id.clone());
                                    ui.close_menu();
                                }
                                if ui.button("삭제").clicked() {
                                    delete_id = Some(s.id.clone());
                                    ui.close_menu();
                                }
                            });
                        }
                    });
            }
        });
        if let Some(id) = connect_id {
            self.connect_saved(ctx, &id);
        }
        if let Some(id) = edit_id {
            if let Some(config) = self.store.sessions.iter().find(|s| s.id == id).cloned() {
                self.editor = Some(Editor {
                    password: secret_get(&id, "password").unwrap_or_default(),
                    passphrase: secret_get(&id, "passphrase").unwrap_or_default(),
                    config,
                    is_new: false,
                });
            }
        }
        if let Some(id) = duplicate_id {
            if let Some(mut config) = self.store.sessions.iter().find(|s| s.id == id).cloned() {
                config.id = uuid::Uuid::new_v4().to_string();
                config.name = format!("{} 복사본", config.display_name());
                config.save_password = false;
                self.store.sessions.push(config);
                self.store.save();
            }
        }
        if let Some(id) = delete_id {
            self.store.sessions.retain(|s| s.id != id);
            self.store.recent.retain(|r| r != &id);
            let _ = secret_set(&id, "password", "");
            let _ = secret_set(&id, "passphrase", "");
            self.store.save();
        }
    }

    fn tools_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("네트워크 도구");
        ui.label("호스트");
        ui.text_edit_singleline(&mut self.tool_host);
        ui.label("포트");
        ui.text_edit_singleline(&mut self.tool_port);
        ui.horizontal(|ui| {
            if ui.button("포트 확인").clicked() {
                let host = self.tool_host.clone();
                let port: u16 = self.tool_port.parse().unwrap_or(22);
                let (tx, rx) = crossbeam_channel::bounded(1);
                self.tool_rx = Some(rx);
                self.tool_output = "확인 중…".into();
                self.runtime.spawn(async move {
                    let _ = tx.send(ssh::port_check(host, port).await);
                });
            }
            if ui.button("DNS 조회").clicked() {
                let host = self.tool_host.clone();
                let (tx, rx) = crossbeam_channel::bounded(1);
                self.tool_rx = Some(rx);
                self.tool_output = "조회 중…".into();
                self.runtime.spawn(async move {
                    let _ = tx.send(ssh::dns_lookup(host).await);
                });
            }
        });
        if !self.tool_output.is_empty() {
            ui.separator();
            ui.label(&self.tool_output);
        }
        ui.separator();
        ui.heading("SSH 키 생성");
        ui.horizontal(|ui| {
            if ui.button("Ed25519").clicked() {
                match ssh::generate_ed25519() {
                    Ok((priv_key, pub_key)) => {
                        self.key_output = format!("공개키:\n{pub_key}\n\n개인키:\n{priv_key}");
                    }
                    Err(e) => self.key_output = format!("실패: {e}"),
                }
            }
            if ui.button("RSA 4096").clicked() {
                self.key_output = "생성 중… (수 초 걸릴 수 있습니다)".into();
                match ssh::generate_rsa() {
                    Ok((priv_key, pub_key)) => {
                        self.key_output = format!("공개키:\n{pub_key}\n\n개인키:\n{priv_key}");
                    }
                    Err(e) => self.key_output = format!("실패: {e}"),
                }
            }
        });
        if !self.key_output.is_empty() {
            if ui.button("키 복사").clicked() {
                ui.ctx().copy_text(self.key_output.clone());
            }
            egui::ScrollArea::vertical()
                .max_height(300.0)
                .show(ui, |ui| {
                    ui.add(
                        egui::TextEdit::multiline(&mut self.key_output)
                            .font(egui::TextStyle::Monospace)
                            .desired_width(f32::INFINITY),
                    );
                });
        }
    }

    fn macros_panel(&mut self, ui: &mut egui::Ui) {
        ui.heading("명령 매크로");
        let macros = self.store.macros.clone();
        let mut run: Option<String> = None;
        let mut delete: Option<usize> = None;
        for (i, m) in macros.iter().enumerate() {
            ui.horizontal(|ui| {
                if ui.button(format!("▶ {}", m.name)).clicked() {
                    run = Some(m.command.clone());
                }
                ui.label(RichText::new(&m.command).monospace().small());
                if ui.small_button("✕").clicked() {
                    delete = Some(i);
                }
            });
        }
        if let Some(cmd) = run {
            self.run_macro(&cmd);
        }
        if let Some(i) = delete {
            self.store.macros.remove(i);
            self.store.save();
        }
        ui.separator();
        ui.label("이름");
        ui.text_edit_singleline(&mut self.macro_name);
        ui.label("명령");
        ui.text_edit_singleline(&mut self.macro_cmd);
        if ui.button("매크로 추가").clicked()
            && !self.macro_name.trim().is_empty()
            && !self.macro_cmd.trim().is_empty()
        {
            self.store.macros.push(Macro {
                name: self.macro_name.trim().into(),
                command: self.macro_cmd.trim().into(),
            });
            self.macro_name.clear();
            self.macro_cmd.clear();
            self.store.save();
        }
    }

    fn central(&mut self, ctx: &egui::Context) {
        egui::CentralPanel::default().show(ctx, |ui| {
            // 탭 바
            ui.horizontal(|ui| {
                if ui.selectable_label(self.active.is_none(), "🏠 홈").clicked() {
                    self.active = None;
                }
                let mut close: Option<usize> = None;
                let mut select: Option<usize> = None;
                for (i, tab) in self.tabs.iter().enumerate() {
                    let dot = match tab.status {
                        TabStatus::Connected => "●",
                        TabStatus::Connecting => "◐",
                        TabStatus::Closed => "○",
                    };
                    let resp = ui.selectable_label(
                        self.active == Some(i),
                        format!("{dot} {}", tab.title),
                    );
                    if resp.clicked() {
                        select = Some(i);
                    }
                    if ui.small_button("✕").clicked() {
                        close = Some(i);
                    }
                }
                if let Some(i) = select {
                    self.active = Some(i);
                }
                if let Some(i) = close {
                    self.close_tab(i);
                }
                if ui.button("＋").clicked() {
                    self.open_editor_new();
                }
            });
            ui.separator();

            match self.active {
                None => self.home(ui, ctx),
                Some(index) => {
                    if index >= self.tabs.len() {
                        self.active = None;
                        return;
                    }
                    let palette = if self.store.settings.dark_terminal {
                        Palette::dark()
                    } else {
                        Palette::light()
                    };
                    let font_size = self.store.settings.font_size;
                    let tab = &mut self.tabs[index];
                    let result = show_terminal(ui, &mut tab.terminal, &palette, font_size, true);
                    if tab.terminal.resize(result.cols, result.rows) {
                        if let Some(h) = &tab.handles {
                            let _ = h.resize.send((result.cols as u32, result.rows as u32));
                        }
                    }
                    if !result.input.is_empty() {
                        tab.terminal.scroll_to_bottom();
                        if let Some(h) = &tab.handles {
                            let _ = h.input.send(result.input);
                        }
                    }
                    if let Some(text) = result.copy_text {
                        ctx.copy_text(text);
                    }
                    // 우클릭 메뉴
                    let tab = &mut self.tabs[index];
                    ui.ctx().input(|i| {
                        if i.pointer.secondary_clicked() {
                            // 선택 텍스트 복사
                        }
                    });
                    let _ = tab;
                }
            }
        });
    }

    fn home(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical_centered(|ui| {
            ui.add_space(30.0);
            ui.heading(RichText::new("MobaTerm").size(36.0).strong());
            ui.label("MobaXterm 스타일 SSH/SFTP 터미널 · Rust 네이티브");
            ui.add_space(20.0);
            ui.horizontal(|ui| {
                ui.add_space((ui.available_width() - 360.0).max(0.0) / 2.0);
                if ui
                    .add(egui::Button::new("🖥\nSSH 세션 만들기").min_size(egui::vec2(160.0, 80.0)))
                    .clicked()
                {
                    self.open_editor_new();
                }
                if ui
                    .add(egui::Button::new("⚒\n도구 열기").min_size(egui::vec2(160.0, 80.0)))
                    .clicked()
                {
                    self.sidebar_tab = SidebarTab::Tools;
                    self.store.settings.show_sidebar = true;
                }
            });
        });
        ui.add_space(30.0);
        if !self.store.recent.is_empty() {
            ui.heading("최근 세션");
            let recent: Vec<SessionConfig> = self
                .store
                .recent
                .iter()
                .filter_map(|id| self.store.sessions.iter().find(|s| &s.id == id).cloned())
                .collect();
            let mut connect_id = None;
            ui.horizontal_wrapped(|ui| {
                for s in &recent {
                    if ui
                        .add(
                            egui::Button::new(format!(
                                "🖥 {}\n{}@{}",
                                s.display_name(),
                                s.username,
                                s.host
                            ))
                            .min_size(egui::vec2(180.0, 56.0)),
                        )
                        .clicked()
                    {
                        connect_id = Some(s.id.clone());
                    }
                }
            });
            if let Some(id) = connect_id {
                self.connect_saved(ctx, &id);
            }
        }
        if !self.store.sessions.is_empty() {
            ui.add_space(16.0);
            ui.heading("저장된 세션");
            let sessions = self.store.sessions.clone();
            let mut connect_id = None;
            ui.horizontal_wrapped(|ui| {
                for s in &sessions {
                    if ui
                        .add(
                            egui::Button::new(format!(
                                "🖥 {}\n{}@{}:{}",
                                s.display_name(),
                                s.username,
                                s.host,
                                s.port
                            ))
                            .min_size(egui::vec2(180.0, 56.0)),
                        )
                        .clicked()
                    {
                        connect_id = Some(s.id.clone());
                    }
                }
            });
            if let Some(id) = connect_id {
                self.connect_saved(ctx, &id);
            }
        }
    }
}

impl App {
    fn sftp_panel(&mut self, ctx: &egui::Context) {
        let Some(index) = self.active else { return };
        if index >= self.tabs.len() {
            return;
        }
        egui::SidePanel::right("sftp")
            .resizable(true)
            .default_width(320.0)
            .show(ctx, |ui| {
                ui.heading("SFTP");
                let tab = &mut self.tabs[index];
                ui.horizontal(|ui| {
                    let edit = ui.add(
                        egui::TextEdit::singleline(&mut tab.sftp_path_input)
                            .desired_width(210.0),
                    );
                    if ui.button("이동").clicked()
                        || (edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        if let Some(h) = &tab.handles {
                            let _ = h.sftp.send(SftpCmd::List(tab.sftp_path_input.clone()));
                        }
                    }
                    if ui.button("⬆").on_hover_text("상위 폴더").clicked() {
                        let parent = parent_path(&tab.sftp_path);
                        if let Some(h) = &tab.handles {
                            let _ = h.sftp.send(SftpCmd::List(parent));
                        }
                    }
                    if ui.button("⟳").on_hover_text("새로고침").clicked() {
                        if let Some(h) = &tab.handles {
                            let _ = h.sftp.send(SftpCmd::List(tab.sftp_path.clone()));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    if ui.button("⬆ 업로드").clicked() {
                        if let Some(files) = rfd::FileDialog::new().pick_files() {
                            if let Some(h) = &tab.handles {
                                for file in files {
                                    if let Some(name) = file.file_name().map(|n| n.to_string_lossy().to_string()) {
                                        let remote = join_path(&tab.sftp_path, &name);
                                        let _ = h.sftp.send(SftpCmd::Upload(file, remote));
                                    }
                                }
                            }
                        }
                    }
                    let selected = tab
                        .sftp_entries
                        .iter()
                        .find(|e| Some(&e.name) == tab.sftp_selected.as_ref())
                        .cloned();
                    if ui
                        .add_enabled(selected.as_ref().map(|e| !e.is_dir).unwrap_or(false), egui::Button::new("⬇ 다운로드"))
                        .clicked()
                    {
                        if let Some(entry) = &selected {
                            if let Some(local) = rfd::FileDialog::new()
                                .set_file_name(&entry.name)
                                .save_file()
                            {
                                if let Some(h) = &tab.handles {
                                    let _ = h.sftp.send(SftpCmd::Download(
                                        join_path(&tab.sftp_path, &entry.name),
                                        local,
                                    ));
                                }
                            }
                        }
                    }
                    if ui.button("＋ 새 폴더").clicked() {
                        self.sftp_dialog = Some(SftpDialog::Mkdir(String::new()));
                    }
                });
                if !tab.sftp_status.is_empty() {
                    ui.label(RichText::new(&tab.sftp_status).small());
                }
                ui.separator();

                let entries = tab.sftp_entries.clone();
                let mut navigate: Option<String> = None;
                let mut download: Option<SftpEntry> = None;
                egui::ScrollArea::vertical().show(ui, |ui| {
                    egui::Grid::new("sftp_grid")
                        .num_columns(3)
                        .striped(true)
                        .show(ui, |ui| {
                            ui.strong("이름");
                            ui.strong("크기");
                            ui.strong("수정");
                            ui.end_row();
                            for entry in &entries {
                                let icon = if entry.is_dir { "▶" } else { "·" };
                                let selected = tab.sftp_selected.as_deref() == Some(&entry.name);
                                let resp = ui.selectable_label(
                                    selected,
                                    format!("{icon} {}", entry.name),
                                );
                                if resp.clicked() {
                                    tab.sftp_selected = Some(entry.name.clone());
                                }
                                if resp.double_clicked() {
                                    if entry.is_dir {
                                        navigate = Some(join_path(&tab.sftp_path, &entry.name));
                                    } else {
                                        download = Some(entry.clone());
                                    }
                                }
                                resp.context_menu(|ui| {
                                    if ui.button("이름 변경").clicked() {
                                        self.sftp_dialog = Some(SftpDialog::Rename(
                                            entry.name.clone(),
                                            entry.name.clone(),
                                        ));
                                        ui.close_menu();
                                    }
                                    if ui.button("삭제").clicked() {
                                        self.sftp_dialog = Some(SftpDialog::Delete(
                                            entry.name.clone(),
                                            entry.is_dir,
                                        ));
                                        ui.close_menu();
                                    }
                                });
                                ui.label(if entry.is_dir {
                                    "-".into()
                                } else {
                                    format_size(entry.size)
                                });
                                ui.label(format_mtime(entry.mtime));
                                ui.end_row();
                            }
                        });
                });
                if let Some(path) = navigate {
                    if let Some(h) = &tab.handles {
                        let _ = h.sftp.send(SftpCmd::List(path));
                    }
                }
                if let Some(entry) = download {
                    if let Some(local) = rfd::FileDialog::new().set_file_name(&entry.name).save_file() {
                        if let Some(h) = &tab.handles {
                            let _ = h.sftp.send(SftpCmd::Download(
                                join_path(&tab.sftp_path, &entry.name),
                                local,
                            ));
                        }
                    }
                }
            });
    }

    fn editor_window(&mut self, ctx: &egui::Context) {
        let Some(editor) = &mut self.editor else { return };
        let mut open = true;
        let mut save = false;
        let mut connect = false;
        let mut cancel = false;
        egui::Window::new(if editor.is_new { "새 SSH 세션" } else { "세션 편집" })
            .open(&mut open)
            .resizable(false)
            .default_width(420.0)
            .show(ctx, |ui| {
                egui::Grid::new("editor_grid")
                    .num_columns(2)
                    .spacing([10.0, 8.0])
                    .show(ui, |ui| {
                        ui.label("이름");
                        ui.text_edit_singleline(&mut editor.config.name);
                        ui.end_row();
                        ui.label("폴더");
                        ui.text_edit_singleline(&mut editor.config.folder);
                        ui.end_row();
                        ui.label("호스트 *");
                        ui.text_edit_singleline(&mut editor.config.host);
                        ui.end_row();
                        ui.label("포트");
                        let mut port = editor.config.port.to_string();
                        if ui.text_edit_singleline(&mut port).changed() {
                            editor.config.port = port.parse().unwrap_or(22);
                        }
                        ui.end_row();
                        ui.label("사용자 이름 *");
                        ui.text_edit_singleline(&mut editor.config.username);
                        ui.end_row();
                        ui.label("인증 방식");
                        egui::ComboBox::from_id_salt("auth_method")
                            .selected_text(match editor.config.auth {
                                AuthMethod::Password => "비밀번호",
                                AuthMethod::Key => "개인키",
                                AuthMethod::Agent => "SSH 에이전트",
                                AuthMethod::KeyboardInteractive => "키보드 대화형 (2FA)",
                            })
                            .show_ui(ui, |ui| {
                                ui.selectable_value(&mut editor.config.auth, AuthMethod::Password, "비밀번호");
                                ui.selectable_value(&mut editor.config.auth, AuthMethod::Key, "개인키");
                                ui.selectable_value(&mut editor.config.auth, AuthMethod::Agent, "SSH 에이전트");
                                ui.selectable_value(
                                    &mut editor.config.auth,
                                    AuthMethod::KeyboardInteractive,
                                    "키보드 대화형 (2FA)",
                                );
                            });
                        ui.end_row();
                        if editor.config.auth == AuthMethod::Password
                            || editor.config.auth == AuthMethod::KeyboardInteractive
                        {
                            ui.label("비밀번호");
                            ui.add(egui::TextEdit::singleline(&mut editor.password).password(true));
                            ui.end_row();
                        }
                        if editor.config.auth == AuthMethod::Key {
                            ui.label("개인키 파일");
                            ui.horizontal(|ui| {
                                ui.text_edit_singleline(&mut editor.config.key_path);
                                if ui.button("찾기").clicked() {
                                    if let Some(file) = rfd::FileDialog::new().pick_file() {
                                        editor.config.key_path = file.display().to_string();
                                    }
                                }
                            });
                            ui.end_row();
                            ui.label("키 암호");
                            ui.add(egui::TextEdit::singleline(&mut editor.passphrase).password(true));
                            ui.end_row();
                        }
                        ui.label("시작 명령");
                        ui.text_edit_singleline(&mut editor.config.startup_command);
                        ui.end_row();
                    });
                ui.checkbox(
                    &mut editor.config.save_password,
                    "비밀번호를 OS 보안 저장소에 저장",
                );
                ui.separator();
                ui.horizontal(|ui| {
                    let valid = !editor.config.host.trim().is_empty()
                        && !editor.config.username.trim().is_empty();
                    if ui.add_enabled(valid, egui::Button::new("저장")).clicked() {
                        save = true;
                    }
                    if ui
                        .add_enabled(valid, egui::Button::new("저장 후 연결"))
                        .clicked()
                    {
                        save = true;
                        connect = true;
                    }
                    if ui.button("취소").clicked() {
                        cancel = true;
                    }
                });
            });
        if save {
            if let Some(editor) = self.editor.take() {
                let mut config = editor.config;
                if config.name.trim().is_empty() {
                    config.name = config.host.clone();
                }
                if config.save_password {
                    if let Err(e) = secret_set(&config.id, "password", &editor.password) {
                        self.status = format!("비밀번호 저장 실패: {e}");
                    }
                    let _ = secret_set(&config.id, "passphrase", &editor.passphrase);
                } else {
                    let _ = secret_set(&config.id, "password", "");
                    let _ = secret_set(&config.id, "passphrase", "");
                }
                if let Some(existing) = self.store.sessions.iter_mut().find(|s| s.id == config.id) {
                    *existing = config.clone();
                } else {
                    self.store.sessions.push(config.clone());
                }
                self.store.save();
                if connect {
                    self.connect(ctx, config, editor.password, editor.passphrase);
                }
            }
        } else if !open || cancel {
            self.editor = None;
        }
    }

    fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let mut open = true;
        egui::Window::new("환경 설정")
            .open(&mut open)
            .resizable(false)
            .show(ctx, |ui| {
                let s = &mut self.store.settings;
                ui.horizontal(|ui| {
                    ui.label("글자 크기");
                    ui.add(egui::Slider::new(&mut s.font_size, 10.0..=24.0).step_by(0.5));
                });
                ui.horizontal(|ui| {
                    ui.label("스크롤백 줄 수");
                    let mut sb = s.scrollback as i64;
                    if ui.add(egui::DragValue::new(&mut sb).range(100..=100_000)).changed() {
                        s.scrollback = sb as usize;
                    }
                });
                ui.checkbox(&mut s.dark_terminal, "어두운 터미널 테마");
                ui.checkbox(&mut s.show_sidebar, "세션 패널 표시");
                ui.checkbox(&mut s.show_sftp, "SFTP 패널 표시");
                ui.checkbox(&mut s.cursor_blink, "커서 깜빡임");
                ui.separator();
                if ui.button("저장").clicked() {
                    self.store.save();
                    self.settings_open = false;
                }
            });
        if !open {
            self.settings_open = false;
        }
    }

    fn prompt_window(&mut self, ctx: &egui::Context) {
        let Some(prompt) = &mut self.prompt else { return };
        match prompt {
            Prompt::HostKey {
                tab_id,
                fingerprint,
                changed,
                ..
            } => {
                let tab_id = tab_id.clone();
                let fingerprint = fingerprint.clone();
                let changed = *changed;
                let mut decision: Option<bool> = None;
                egui::Window::new(if changed {
                    "⚠ 호스트 키가 변경되었습니다"
                } else {
                    "호스트 키 확인"
                })
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    if changed {
                        ui.colored_label(
                            Color32::from_rgb(0xc0, 0x39, 0x2b),
                            "이전에 저장된 키와 다릅니다. 중간자 공격일 수 있으니 주의하세요.",
                        );
                    } else {
                        ui.label("이 서버에 처음 연결합니다. 지문이 맞는지 확인하세요.");
                    }
                    ui.separator();
                    ui.label(RichText::new(&fingerprint).monospace());
                    ui.separator();
                    ui.horizontal(|ui| {
                        if ui.button("신뢰하고 연결").clicked() {
                            decision = Some(true);
                        }
                        if ui.button("취소").clicked() {
                            decision = Some(false);
                        }
                    });
                });
                if let Some(accept) = decision {
                    if let Some(Prompt::HostKey { responder, .. }) = self.prompt.take() {
                        if accept {
                            if let Some(tab) = self.tabs.iter().find(|t| t.id == tab_id) {
                                let key = format!("{}:{}", tab.config.host, tab.config.port);
                                self.store.known_hosts.insert(key, fingerprint);
                                self.store.save();
                            }
                        }
                        let _ = responder.send(accept);
                    }
                }
            }
            Prompt::Auth {
                name,
                instructions,
                fields,
                ..
            } => {
                let mut submit = false;
                let mut cancel = false;
                egui::Window::new(if name.is_empty() { "인증" } else { name.as_str() })
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        if !instructions.is_empty() {
                            ui.label(instructions.as_str());
                        }
                        for (label, echo, value) in fields.iter_mut() {
                            ui.label(label.as_str());
                            let edit = egui::TextEdit::singleline(value).password(!*echo);
                            let resp = ui.add(edit);
                            if resp.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                                submit = true;
                            }
                        }
                        ui.horizontal(|ui| {
                            if ui.button("확인").clicked() {
                                submit = true;
                            }
                            if ui.button("취소").clicked() {
                                cancel = true;
                            }
                        });
                    });
                if submit || cancel {
                    if let Some(Prompt::Auth {
                        fields, responder, ..
                    }) = self.prompt.take()
                    {
                        let answers = if cancel {
                            vec![String::new(); fields.len()]
                        } else {
                            fields.into_iter().map(|(_, _, v)| v).collect()
                        };
                        let _ = responder.send(answers);
                    }
                }
            }
        }
    }

    fn sftp_dialog_window(&mut self, ctx: &egui::Context) {
        let Some(dialog) = &mut self.sftp_dialog else { return };
        let mut action: Option<SftpCmd> = None;
        let mut close = false;
        match dialog {
            SftpDialog::Mkdir(name) => {
                egui::Window::new("새 폴더")
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label("폴더 이름");
                        ui.text_edit_singleline(name);
                        ui.horizontal(|ui| {
                            if ui.button("만들기").clicked() && !name.trim().is_empty() {
                                if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
                                    action = Some(SftpCmd::Mkdir(join_path(
                                        &tab.sftp_path,
                                        name.trim(),
                                    )));
                                }
                                close = true;
                            }
                            if ui.button("취소").clicked() {
                                close = true;
                            }
                        });
                    });
            }
            SftpDialog::Rename(old, new) => {
                let old = old.clone();
                egui::Window::new("이름 변경")
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label("새 이름");
                        ui.text_edit_singleline(new);
                        ui.horizontal(|ui| {
                            if ui.button("변경").clicked() && !new.trim().is_empty() {
                                if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
                                    action = Some(SftpCmd::Rename(
                                        join_path(&tab.sftp_path, &old),
                                        join_path(&tab.sftp_path, new.trim()),
                                    ));
                                }
                                close = true;
                            }
                            if ui.button("취소").clicked() {
                                close = true;
                            }
                        });
                    });
            }
            SftpDialog::Delete(name, is_dir) => {
                let name = name.clone();
                let is_dir = *is_dir;
                egui::Window::new("삭제 확인")
                    .collapsible(false)
                    .resizable(false)
                    .show(ctx, |ui| {
                        ui.label(format!(
                            "'{name}'{} 삭제할까요?",
                            if is_dir { " 폴더를" } else { " 파일을" }
                        ));
                        if is_dir {
                            ui.label("비어 있는 폴더만 삭제할 수 있습니다.");
                        }
                        ui.horizontal(|ui| {
                            if ui.button("삭제").clicked() {
                                if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
                                    action = Some(SftpCmd::Delete(
                                        join_path(&tab.sftp_path, &name),
                                        is_dir,
                                    ));
                                }
                                close = true;
                            }
                            if ui.button("취소").clicked() {
                                close = true;
                            }
                        });
                    });
            }
        }
        if let Some(cmd) = action {
            if let Some(tab) = self.active.and_then(|i| self.tabs.get(i)) {
                if let Some(h) = &tab.handles {
                    let _ = h.sftp.send(cmd);
                }
            }
        }
        if close {
            self.sftp_dialog = None;
        }
    }
}

fn join_path(base: &str, name: &str) -> String {
    if base.is_empty() || base == "/" {
        format!("/{name}")
    } else {
        format!("{}/{name}", base.trim_end_matches('/'))
    }
}

fn parent_path(path: &str) -> String {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some(("", _)) => "/".into(),
        Some((parent, _)) => parent.into(),
        None => "/".into(),
    }
}
