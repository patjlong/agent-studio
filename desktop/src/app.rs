use crate::{
    Options, characters,
    data::{self, VerifiedMessage},
    network::{Command, Event, Network},
    theme,
};
use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Pos2, Rect, RichText, Sense, Stroke, StrokeKind,
    Vec2,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

#[derive(Clone, Copy, PartialEq)]
pub enum Tab {
    Crew,
    Teams,
    Work,
    Messages,
    Resources,
    Workspace,
}
#[derive(Clone, Copy, PartialEq)]
pub enum EntityKind {
    Agent,
    Team,
    Skill,
    Panel,
}
impl EntityKind {
    pub fn route(self) -> &'static str {
        match self {
            Self::Agent => "agents",
            Self::Team => "teams",
            Self::Skill => "skills",
            Self::Panel => "panels",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Agent => "Agent",
            Self::Team => "Team",
            Self::Skill => "Skill",
            Self::Panel => "Workspace panel",
        }
    }
}
pub struct Editor {
    pub kind: EntityKind,
    pub value: Value,
    pub dirty: bool,
    pub buffers: crate::draft::TextBuffers,
}
impl Editor {
    pub fn new(kind: EntityKind, value: Value) -> Self {
        let buffers = crate::draft::TextBuffers::from_value(&value);
        Self {
            kind,
            value,
            dirty: false,
            buffers,
        }
    }
}
#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct RetainedRequest {
    pub operation: String,
    pub path: String,
    pub bytes: String,
}
pub struct StudioApp {
    pub options: Options,
    pub snapshot: Value,
    pub network: Option<Network>,
    pub online: bool,
    pub notice: String,
    pub error: bool,
    pub pending: Option<String>,
    pub tab: Tab,
    pub selected_agent: String,
    pub selected_team: String,
    pub selected_run: String,
    pub run_detail: Option<Value>,
    pub run_requested: String,
    pub run_last_attempt: Option<(String, Instant)>,
    pub search: String,
    pub crew_chart: bool,
    pub editor: Option<Editor>,
    pub resource_tab: usize,
    pub run_brief: String,
    pub decision_feedback: String,
    pub decision_stage: String,
    pub cancel_confirm: bool,
    pub handoff_team: String,
    pub handoff_brief: String,
    pub message_from: String,
    pub message_to: String,
    pub message_run: String,
    pub message_text: String,
    pub verified_message: Option<VerifiedMessage>,
    pub message_attempted: bool,
    pub reviewed_blueprint: Option<(String, String)>,
    pub action_keys: crate::draft::ActionKeys,
    pub last_request: Option<RetainedRequest>,
    pub failed_request: Option<RetainedRequest>,
    pub retry_reviewed: bool,
    pub retry_open: bool,
    started: Instant,
    pub last_snapshot: Option<Instant>,
    screenshot_requested: bool,
    cache_path: PathBuf,
    draft_path: PathBuf,
    action_path: PathBuf,
    pub recovered_draft: Option<Value>,
    allow_close: bool,
    confirm_close: bool,
}
impl StudioApp {
    pub fn new(cc: &eframe::CreationContext<'_>, options: Options) -> Self {
        theme::install(&cc.egui_ctx);
        let config = options.config.clone().unwrap();
        let parent = config.parent().unwrap_or(std::path::Path::new("."));
        let cache_path = parent.join("desktop-cache.json");
        let draft_path = parent.join("desktop-draft.json");
        let action_path = parent.join("desktop-action-keys.json");
        let action_keys = if options.fixture.is_none() {
            std::fs::read(&action_path)
                .ok()
                .and_then(|b| serde_json::from_slice(&b).ok())
                .unwrap_or_default()
        } else {
            crate::draft::ActionKeys::default()
        };
        let fixture = options
            .fixture
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok());
        let cache = std::fs::read(&cache_path)
            .ok()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let snapshot = if options.fixture.is_some() {
            fixture
        } else {
            cache
        }
        .unwrap_or_else(data::empty_snapshot);
        let recovered_draft = options
            .fixture
            .is_none()
            .then(|| std::fs::read(&draft_path).ok())
            .flatten()
            .and_then(|b| serde_json::from_slice(&b).ok());
        let network = options
            .fixture
            .is_none()
            .then(|| Network::start(config, cc.egui_ctx.clone()));
        if let Some(n) = &network {
            let _ = n.tx.send(Command::Refresh);
        }
        let tab = match options.page.as_str() {
            "teams" => Tab::Teams,
            "work" => Tab::Work,
            "messages" => Tab::Messages,
            "resources" => Tab::Resources,
            "workspace" => Tab::Workspace,
            _ => Tab::Crew,
        };
        Self {
            options,
            snapshot,
            network,
            online: false,
            notice: String::new(),
            error: false,
            pending: None,
            tab,
            selected_agent: String::new(),
            selected_team: "core-resources".into(),
            selected_run: String::new(),
            run_detail: None,
            run_requested: String::new(),
            run_last_attempt: None,
            search: String::new(),
            crew_chart: true,
            editor: None,
            resource_tab: 0,
            run_brief: String::new(),
            decision_feedback: String::new(),
            decision_stage: String::new(),
            cancel_confirm: false,
            handoff_team: String::new(),
            handoff_brief: String::new(),
            message_from: String::new(),
            message_to: String::new(),
            message_run: String::new(),
            message_text: String::new(),
            verified_message: None,
            message_attempted: false,
            reviewed_blueprint: None,
            action_keys,
            last_request: None,
            failed_request: None,
            retry_reviewed: false,
            retry_open: false,
            started: Instant::now(),
            last_snapshot: None,
            screenshot_requested: false,
            cache_path,
            draft_path,
            action_path,
            recovered_draft,
            allow_close: false,
            confirm_close: false,
        }
    }
    pub fn fresh(&self) -> bool {
        self.online
            && self
                .last_snapshot
                .is_some_and(|at| at.elapsed() < Duration::from_secs(12))
    }
    pub fn can_write(&self) -> bool {
        self.fresh() && self.pending.is_none() && self.options.fixture.is_none()
    }
    pub fn request_run(&mut self) {
        if self.selected_run.is_empty() || !self.run_requested.is_empty() {
            return;
        }
        if self.run_last_attempt.as_ref().is_some_and(|(id, at)| {
            id == &self.selected_run && at.elapsed() < Duration::from_secs(5)
        }) {
            return;
        }
        if let Some(network) = &self.network
            && network
                .tx
                .send(Command::Run(self.selected_run.clone()))
                .is_ok()
        {
            self.run_requested = self.selected_run.clone();
            self.run_last_attempt = Some((self.selected_run.clone(), Instant::now()));
        }
    }
    pub fn inform(&mut self, text: impl Into<String>, error: bool) {
        self.notice = text.into();
        self.error = error;
    }
    pub fn post(&mut self, operation: &str, path: String, mut body: Value) {
        self.action_keys.bind(&path, &mut body);
        if self.options.fixture.is_none()
            && let Err(error) = std::fs::write(
                &self.action_path,
                serde_json::to_vec(&self.action_keys).unwrap_or_default(),
            )
        {
            self.inform(
                format!("Could not retain the action key locally: {error}. Nothing submitted."),
                true,
            );
            return;
        }
        match serde_json::to_string(&body) {
            Ok(bytes) => self.post_bytes(operation, path, bytes),
            Err(e) => self.inform(e.to_string(), true),
        }
    }
    pub fn stage_message(&mut self) -> Result<VerifiedMessage, String> {
        let message = VerifiedMessage::stage(
            &self.snapshot,
            &self.message_from,
            &self.message_to,
            &self.message_run,
            &self.message_text,
        )?;
        let mut payload: Value = serde_json::from_str(&message.bytes).map_err(|e| e.to_string())?;
        self.action_keys.bind("/api/studio/messages", &mut payload);
        std::fs::write(
            &self.action_path,
            serde_json::to_vec(&self.action_keys).map_err(|e| e.to_string())?,
        )
        .map_err(|e| e.to_string())?;
        VerifiedMessage::from_bytes(
            serde_json::to_string(&payload).map_err(|e| e.to_string())?,
            &self.snapshot,
        )
    }
    fn retained_request_window(&mut self, ctx: &egui::Context) {
        let Some(request) = self.failed_request.clone() else {
            return;
        };
        if !self.retry_open {
            return;
        }
        let mut open = true;
        let mut retry = false;
        egui::Window::new("Inspect the retained request").open(&mut open).default_width(650.0).show(ctx,|ui|{
            theme::muted(ui,"No automatic retry occurred. Refresh shared state and inspect Work or Conversation receipts before deciding whether to retry this identical request.");
            ui.monospace(&request.path);
            egui::ScrollArea::vertical().max_height(280.0).show(ui,|ui|{ui.add(egui::Label::new(&request.bytes).wrap().selectable(true));});
            if ui.button("Refresh shared state").clicked()&&let Some(n)=&self.network{let _=n.tx.send(Command::Refresh);}
            ui.checkbox(&mut self.retry_reviewed,"I inspected shared state and this complete immutable payload");
            if ui.add_enabled(self.can_write()&&self.retry_reviewed,egui::Button::new("Retry identical request and key once")).clicked(){retry=true;}
            theme::muted(ui,"Close this window to keep the retained request and continue inspecting. Editing a message never clears its composed text.");
        });
        self.retry_open = open;
        if retry {
            if request.operation == "message" {
                match VerifiedMessage::from_bytes(request.bytes.clone(), &self.snapshot) {
                    Ok(message) => {
                        self.verified_message = Some(message);
                        self.message_attempted = true;
                    }
                    Err(error) => {
                        self.inform(error, true);
                        return;
                    }
                }
            }
            self.retry_reviewed = false;
            self.retry_open = false;
            self.post_bytes(&request.operation, request.path, request.bytes);
        }
    }
    pub fn post_bytes(&mut self, operation: &str, path: String, bytes: String) {
        if !self.can_write() {
            self.inform(
                "Wait for a live connection and any pending request. Your draft is retained.",
                true,
            );
            return;
        }
        if let Some(network) = &self.network {
            self.last_request = Some(RetainedRequest {
                operation: operation.into(),
                path: path.clone(),
                bytes: bytes.clone(),
            });
            if network
                .tx
                .send(Command::Post {
                    operation: operation.into(),
                    path,
                    bytes,
                })
                .is_ok()
            {
                self.pending = Some(operation.into());
                self.inform("Saving to the shared workspace…", false);
            } else {
                self.inform(
                    "Connection worker stopped. Restart the app; your draft is retained.",
                    true,
                );
            }
        }
    }
    pub fn open_editor(&mut self, kind: EntityKind, value: Value) {
        if self.editor.as_ref().is_some_and(|e| e.dirty) {
            self.inform(
                "Save or close the current draft before opening another editor.",
                true,
            );
            return;
        }
        self.editor = Some(Editor::new(kind, value));
    }
    pub fn preserve_draft(&self) {
        if self.options.fixture.is_some() {
            return;
        }
        if let Some(editor) = &self.editor
            && editor.dirty
        {
            let _ = std::fs::write(
                &self.draft_path,
                serde_json::to_vec_pretty(
                    &json!({"format_version":1,"kind":editor.kind.route(),"value":editor.value,"buffers":editor.buffers}),
                )
                .unwrap_or_default(),
            );
        }
    }
    fn receive(&mut self) {
        let events: Vec<_> = self
            .network
            .as_ref()
            .map(|n| n.rx.try_iter().collect())
            .unwrap_or_default();
        for event in events {
            match event {
                Event::Snapshot(value) => {
                    self.snapshot = value;
                    self.online = true;
                    self.last_snapshot = Some(Instant::now());
                    let _ = std::fs::write(
                        &self.cache_path,
                        serde_json::to_vec(&self.snapshot).unwrap_or_default(),
                    );
                    if self.tab == Tab::Work && !self.selected_run.is_empty() {
                        self.request_run();
                    }
                }
                Event::Run { id, result } => {
                    self.run_requested.clear();
                    match result{Ok(value)=>{if id==self.selected_run{self.run_detail=Some(value);}},Err(error)=>self.inform(format!("Full run detail unavailable: {error}. Summary excerpts remain visible."),true)}
                }
                Event::Failure(message) => {
                    self.online = false;
                    if self.pending.is_none() {
                        self.inform(message, true);
                    }
                }
                Event::Mutation { operation, result } => {
                    self.pending = None;
                    match result {
                        Ok(value) => {
                            let confirmed = operation != "message"
                                || self
                                    .verified_message
                                    .as_ref()
                                    .is_some_and(|m| m.matches_receipt(&value));
                            if confirmed && let Some(request) = self.last_request.take() {
                                self.action_keys.complete(&request.path, &request.bytes);
                            }
                            let _ = std::fs::write(
                                &self.action_path,
                                serde_json::to_vec(&self.action_keys).unwrap_or_default(),
                            );
                            if confirmed {
                                self.failed_request = None;
                            } else {
                                self.failed_request = self.last_request.take();
                                self.retry_open = true;
                            }
                            self.retry_reviewed = false;
                            if operation == "decision" {
                                self.decision_feedback.clear();
                                self.cancel_confirm = false;
                            }
                            if operation.starts_with("save:")
                                && let Some(e) = &mut self.editor
                                && operation == format!("save:{}", e.kind.route())
                            {
                                e.value = value.clone();
                                e.buffers = crate::draft::TextBuffers::from_value(&value);
                                e.dirty = false;
                                let _ = std::fs::remove_file(&self.draft_path);
                                self.recovered_draft = None;
                            }
                            if operation == "run" || operation == "handoff" {
                                self.selected_run = data::text(&value, "id").into();
                                self.run_detail = None;
                                self.decision_stage.clear();
                                self.tab = Tab::Work;
                                self.request_run();
                            }
                            if operation == "blueprint" {
                                self.selected_team = data::text(&value, "team_id").into();
                                self.tab = Tab::Teams;
                            }
                            if operation == "message" {
                                let matches = self
                                    .verified_message
                                    .as_ref()
                                    .is_some_and(|m| m.matches_receipt(&value));
                                if matches {
                                    self.inform(
                                        format!(
                                            "Message receipt matched. State: {}.",
                                            data::text(&value, "state")
                                        ),
                                        false,
                                    );
                                } else {
                                    self.inform("Message submitted. The response did not include a matching full receipt; inspect the conversation before doing anything else.",true);
                                }
                            } else {
                                self.inform(
                                    if operation.starts_with("save:") {
                                        "Saved. The updated definition is now shared."
                                    } else {
                                        "Request recorded. Follow its actual state in Work."
                                    },
                                    false,
                                );
                            }
                            if let Some(n) = &self.network {
                                let _ = n.tx.send(Command::Refresh);
                            }
                        }
                        Err(error) => {
                            self.failed_request = self.last_request.take();
                            self.retry_reviewed = false;
                            self.retry_open = true;
                            self.inform(error, true);
                        }
                    }
                }
            }
        }
    }
    fn header(&mut self, ui: &mut egui::Ui) {
        egui::Panel::top("top")
            .frame(
                egui::Frame::new()
                    .fill(theme::PAPER)
                    .inner_margin(egui::Margin::symmetric(24, 14)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("AGENT STUDIO")
                            .size(14.0)
                            .strong()
                            .color(theme::SAGE),
                    );
                    ui.label(RichText::new("/  your shared workspace").color(theme::MUTED));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        let fixture = self.options.fixture.is_some();
                        let status = if fixture {
                            "UI fixture · actions disabled"
                        } else if self.fresh() {
                            "Connected"
                        } else {
                            "Offline or stale · drafts retained"
                        };
                        theme::badge(
                            ui,
                            status,
                            if self.online {
                                theme::SAGE
                            } else {
                                theme::GOLD
                            },
                        );
                        if ui.small_button("Refresh").clicked()
                            && let Some(n) = &self.network
                        {
                            let _ = n.tx.send(Command::Refresh);
                        }
                    });
                });
            });
        egui::Panel::bottom("footer")
            .frame(
                egui::Frame::new()
                    .fill(theme::INK)
                    .inner_margin(egui::Margin::symmetric(20, 8)),
            )
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        RichText::new("Local first. One crew across your machines.")
                            .size(12.0)
                            .color(theme::MUTED),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!(
                                "v0.2  ·  workspace revision {}",
                                self.snapshot["revision"]
                            ))
                            .size(12.0)
                            .color(theme::MUTED),
                        );
                    });
                });
            });
    }
    fn sidebar(&mut self, ui: &mut egui::Ui) {
        let narrow = ui.available_width() < 1050.0;
        egui::Panel::left("navigation")
            .exact_size(if narrow { 170.0 } else { 200.0 })
            .resizable(false)
            .frame(egui::Frame::new().fill(theme::INK).inner_margin(18))
            .show(ui, |ui| {
                egui::ScrollArea::vertical()
                    .id_salt("navigation-scroll")
                    .show(ui, |ui| {
                        ui.add_space(18.0);
                        characters::avatar(ui, 62.0, "robot", "sage");
                        ui.label(
                            RichText::new("Build your\nworking world.")
                                .size(24.0)
                                .strong(),
                        );
                        ui.add_space(24.0);
                        for (tab, label) in [
                            (Tab::Crew, "Crew & org chart"),
                            (Tab::Teams, "Teams & workflows"),
                            (Tab::Work, "Work & handoffs"),
                            (Tab::Messages, "Conversations"),
                            (Tab::Resources, "Agent resources"),
                            (Tab::Workspace, "Live workspace"),
                        ] {
                            if ui
                                .add_sized(
                                    [ui.available_width(), 40.0],
                                    egui::Button::new(RichText::new(label).color(
                                        if self.tab == tab {
                                            theme::INK
                                        } else {
                                            theme::TEXT
                                        },
                                    ))
                                    .fill(
                                        if self.tab == tab {
                                            theme::SAGE
                                        } else {
                                            Color32::TRANSPARENT
                                        },
                                    ),
                                )
                                .clicked()
                            {
                                self.tab = tab;
                            }
                        }
                        ui.add_space(24.0);
                        ui.separator();
                        ui.add_space(12.0);
                        theme::muted(ui, "CORE TEAM");
                        ui.label(
                            "Agent Resources builds roles, knowledge and better ways to work.",
                        );
                        if ui.button("Open core team").clicked() {
                            self.selected_team = "core-resources".into();
                            self.tab = Tab::Teams;
                        }
                        if self.recovered_draft.is_some()
                            && ui.button("Recover saved draft").clicked()
                            && let Some(saved) = self.recovered_draft.take()
                        {
                            let kind = match data::text(&saved, "kind") {
                                "teams" => EntityKind::Team,
                                "skills" => EntityKind::Skill,
                                "panels" => EntityKind::Panel,
                                _ => EntityKind::Agent,
                            };
                            let mut editor = Editor::new(kind, saved["value"].clone());
                            editor.dirty = true;
                            if let Ok(buffers) = serde_json::from_value(saved["buffers"].clone()) {
                                editor.buffers = buffers;
                            }
                            self.editor = Some(editor);
                        }
                        ui.add_space(24.0);
                        theme::muted(ui, "Human owner: Operator");
                    });
            });
    }
    pub fn page_heading(&self, ui: &mut egui::Ui, title: &str, subtitle: &str) {
        ui.label(RichText::new(title).size(32.0).strong());
        theme::muted(ui, subtitle);
        ui.add_space(18.0);
    }
    fn crew(&mut self, ui: &mut egui::Ui) {
        self.page_heading(
            ui,
            "Your crew, connected.",
            "Give each agent a purpose. Keep their identity when their model changes.",
        );
        ui.horizontal_wrapped(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Find an agent or role…")
                    .desired_width(250.0),
            );
            egui::ComboBox::from_id_salt("crew-team")
                .selected_text(if self.selected_team.is_empty() {
                    "All teams".into()
                } else {
                    data::name(&self.snapshot, "teams", &self.selected_team)
                })
                .show_ui(ui, |ui| {
                    ui.selectable_value(&mut self.selected_team, String::new(), "All teams");
                    for team in data::list(&self.snapshot, "teams") {
                        ui.selectable_value(
                            &mut self.selected_team,
                            data::text(&team, "id").into(),
                            data::text(&team, "name"),
                        );
                    }
                });
            ui.selectable_value(&mut self.crew_chart, true, "Org chart");
            ui.selectable_value(&mut self.crew_chart, false, "Roster");
            if ui
                .add_enabled(self.can_write(), egui::Button::new("+ Create agent"))
                .clicked()
            {
                self.open_editor(EntityKind::Agent, data::new_agent());
            }
        });
        ui.add_space(18.0);
        let query = self.search.to_lowercase();
        let agents: Vec<_> = data::list(&self.snapshot, "agents")
            .into_iter()
            .filter(|a| {
                (self.selected_team.is_empty() || data::text(a, "team_id") == self.selected_team)
                    && format!("{} {}", data::text(a, "name"), data::text(a, "role"))
                        .to_lowercase()
                        .contains(&query)
            })
            .collect();
        if agents.is_empty() {
            theme::frame().show(ui,|ui|{ui.heading("A place for your first agent");theme::muted(ui,"Create a role, choose its context and assign a recognized model. Templates appear when the coordinator is connected.");});
            return;
        }
        if self.crew_chart {
            self.org_chart(ui, &agents);
        } else {
            egui::ScrollArea::vertical()
                .id_salt("crew-roster")
                .show(ui, |ui| {
                    for agent in agents {
                        theme::frame().show(ui, |ui| {
                            ui.horizontal(|ui| {
                                characters::avatar(
                                    ui,
                                    62.0,
                                    data::text(&agent, "character"),
                                    data::text(&agent, "accent"),
                                );
                                ui.vertical(|ui| {
                                    ui.label(
                                        RichText::new(data::text(&agent, "name"))
                                            .size(20.0)
                                            .strong(),
                                    );
                                    theme::muted(ui, data::text(&agent, "role"));
                                    ui.label(data::text(&agent, "mission"));
                                });
                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.button("Edit agent").clicked() {
                                        self.open_editor(EntityKind::Agent, agent.clone());
                                    }
                                });
                            });
                        });
                        ui.add_space(6.0);
                    }
                });
        }
        if !self.selected_agent.is_empty()
            && let Some(a) = data::find(&self.snapshot, "agents", &self.selected_agent)
        {
            ui.add_space(16.0);
            theme::frame().show(ui, |ui| {
                ui.horizontal(|ui| {
                    characters::avatar(
                        ui,
                        50.0,
                        data::text(&a, "character"),
                        data::text(&a, "accent"),
                    );
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(format!(
                                "{} · {}",
                                data::text(&a, "name"),
                                data::text(&a, "role")
                            ))
                            .strong(),
                        );
                        ui.label(data::text(&a, "mission"));
                        theme::muted(
                            ui,
                            format!(
                                "Reports to {}",
                                data::name(&self.snapshot, "agents", data::text(&a, "reports_to"))
                            ),
                        );
                    });
                    if ui.button("Open agent profile").clicked() {
                        self.open_editor(EntityKind::Agent, a.clone());
                    }
                });
            });
        }
    }
    fn org_chart(&mut self, ui: &mut egui::Ui, agents: &[Value]) {
        let (positions, canvas_size) = crate::graph::layout(agents, ui.available_width() - 12.0);
        let width = canvas_size.x;
        egui::ScrollArea::both()
            .id_salt("org-canvas")
            .max_height(
                (ui.available_height()
                    - if self.selected_agent.is_empty() {
                        10.0
                    } else {
                        150.0
                    })
                .max(180.0),
            )
            .show(ui, |ui| {
                let (canvas, response) = ui.allocate_exact_size(canvas_size, Sense::hover());
                let _ = response;
                let painter = ui.painter_at(canvas);
                painter.rect_filled(canvas, 12.0, theme::INK);
                for x in (0..width as usize).step_by(24) {
                    for y in (0..canvas.height() as usize).step_by(24) {
                        painter.circle_filled(
                            canvas.min + Vec2::new(x as f32, y as f32),
                            0.8,
                            theme::LINE.gamma_multiply(0.45),
                        );
                    }
                }
                let owner = Rect::from_center_size(
                    canvas.min + Vec2::new(width / 2.0, 48.0),
                    Vec2::new(176.0, 56.0),
                );
                painter.rect(
                    owner,
                    10.0,
                    theme::SURFACE,
                    Stroke::new(1.0, theme::GOLD),
                    StrokeKind::Inside,
                );
                painter.text(
                    owner.center(),
                    Align2::CENTER_CENTER,
                    "OPERATOR  ·  HUMAN OWNER",
                    FontId::proportional(13.0),
                    theme::GOLD,
                );
                for a in agents {
                    let id = data::text(a, "id");
                    let target = positions[id].translate(canvas.min.to_vec2());
                    let parent = data::text(a, "reports_to");
                    let start = if parent == "human:operator" {
                        owner.center_bottom()
                    } else if let Some(parent) = positions.get(parent) {
                        parent.translate(canvas.min.to_vec2()).center_bottom()
                    } else {
                        continue;
                    };
                    let end = target.center_top();
                    let mid = (start.y + end.y) / 2.0;
                    painter.line_segment(
                        [start, Pos2::new(start.x, mid)],
                        Stroke::new(1.4, theme::LINE),
                    );
                    painter.line_segment(
                        [Pos2::new(start.x, mid), Pos2::new(end.x, mid)],
                        Stroke::new(1.4, theme::LINE),
                    );
                    painter
                        .line_segment([Pos2::new(end.x, mid), end], Stroke::new(1.4, theme::LINE));
                }
                for a in agents {
                    let id = data::text(a, "id");
                    let target = positions[id].translate(canvas.min.to_vec2());
                    let response = ui.interact(target, ui.scope_id().with(id), Sense::click());
                    response.widget_info(|| {
                        egui::WidgetInfo::labeled(
                            egui::Role::Button,
                            true,
                            format!("{}: {}", data::text(a, "name"), data::text(a, "role")),
                        )
                    });
                    let color = theme::accent(data::text(a, "accent"));
                    let selected = self.selected_agent == id;
                    painter.rect(
                        target,
                        12.0,
                        if response.hovered() {
                            theme::RAISED
                        } else {
                            theme::SURFACE
                        },
                        Stroke::new(
                            if selected || response.has_focus() {
                                2.0
                            } else {
                                1.0
                            },
                            if selected || response.has_focus() {
                                color
                            } else {
                                theme::LINE
                            },
                        ),
                        StrokeKind::Inside,
                    );
                    characters::paint(
                        &painter,
                        Rect::from_center_size(
                            target.center_top() + Vec2::new(0.0, 43.0),
                            Vec2::splat(66.0),
                        ),
                        data::text(a, "character"),
                        color,
                    );
                    painter.text(
                        target.center_top() + Vec2::new(0.0, 91.0),
                        Align2::CENTER_CENTER,
                        data::text(a, "name"),
                        FontId::proportional(16.0),
                        theme::TEXT,
                    );
                    let role = data::text(a, "role");
                    let short = if role.chars().count() > 23 {
                        format!("{}…", role.chars().take(22).collect::<String>())
                    } else {
                        role.into()
                    };
                    painter.text(
                        target.center_top() + Vec2::new(0.0, 114.0),
                        Align2::CENTER_CENTER,
                        short,
                        FontId::proportional(12.0),
                        theme::MUTED,
                    );
                    painter.text(
                        target.center_top() + Vec2::new(0.0, 136.0),
                        Align2::CENTER_CENTER,
                        if a["model_ref"].is_null() {
                            "Choose a model"
                        } else {
                            data::text(a, "harness")
                        },
                        FontId::proportional(11.0),
                        color,
                    );
                    if response.clicked() {
                        self.selected_agent = id.into();
                    }
                    if response.double_clicked()
                        || (response.has_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)))
                    {
                        self.open_editor(EntityKind::Agent, a.clone());
                    }
                    response.on_hover_text(format!(
                        "{}\n{}\nDouble-click to edit",
                        data::text(a, "name"),
                        data::text(a, "mission")
                    ));
                }
            });
    }
}
impl eframe::App for StudioApp {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.receive();
        ctx.request_repaint_after(Duration::from_millis(250));
        if ctx.input(|i| i.viewport().close_requested())
            && !self.allow_close
            && self.editor.as_ref().is_some_and(|e| e.dirty)
        {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.confirm_close = true;
            self.preserve_draft();
        }
        if let Some(after) = self.options.exit_after
            && self.started.elapsed().as_secs_f32() > after
        {
            self.allow_close = true;
            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
        }
    }
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        self.header(ui);
        self.sidebar(ui);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::PAPER).inner_margin(24))
            .show(ui, |ui| {
                if !self.notice.is_empty() {
                    egui::Frame::new()
                        .fill(if self.error {
                            theme::INK
                        } else {
                            theme::SURFACE
                        })
                        .inner_margin(12)
                        .corner_radius(8)
                        .show(ui, |ui| {
                            ui.horizontal_wrapped(|ui| {
                                ui.label(RichText::new(&self.notice).color(if self.error {
                                    theme::ERROR
                                } else {
                                    theme::SAGE
                                }));
                                if self.pending.is_some() {
                                    ui.spinner();
                                }
                            });
                        });
                    ui.add_space(14.0);
                }
                if self.failed_request.is_some()
                    && ui
                        .button("Review retained request and uncertain outcome")
                        .clicked()
                {
                    self.retry_open = true;
                }
                match self.tab {
                    Tab::Crew => self.crew(ui),
                    Tab::Teams => self.teams(ui),
                    Tab::Work => self.work(ui),
                    Tab::Messages => self.messages(ui),
                    Tab::Resources => self.resources(ui),
                    Tab::Workspace => self.workspace(ui),
                }
            });
        self.editor_window(ui.ctx());
        self.retained_request_window(ui.ctx());
        if self.confirm_close {
            let ctx = ui.ctx().clone();
            egui::Window::new("Keep your draft?")
                .collapsible(false)
                .resizable(false)
                .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
                .show(&ctx, |ui| {
                    ui.label(
                        "This editor has unsaved changes. A recovery copy is kept on this device.",
                    );
                    ui.horizontal(|ui| {
                        if ui.button("Keep editing").clicked() {
                            self.confirm_close = false;
                        }
                        if ui.button("Close; retain recovery draft").clicked() {
                            self.allow_close = true;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
        }
        if !self.screenshot_requested
            && self.started.elapsed().as_secs_f32() >= self.options.screenshot_after
            && let Some(path) = self.options.screenshot.clone()
        {
            self.screenshot_requested = true;
            ui.ctx().request_screenshot(move |image| {
                let bytes: Vec<u8> = image.pixels.iter().flat_map(|p| p.to_array()).collect();
                let _ = image::save_buffer(
                    path,
                    &bytes,
                    image.size[0] as u32,
                    image.size[1] as u32,
                    image::ColorType::Rgba8,
                );
            });
        }
    }
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.preserve_draft();
    }
}
