use crate::{
    app::{EntityKind, StudioApp, Tab},
    characters, data, theme,
};
use eframe::egui::{self, Align, Layout, RichText};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

fn pick(
    ui: &mut egui::Ui,
    id: &str,
    selected: &mut String,
    entries: Vec<(String, String)>,
    empty: Option<&str>,
) {
    let title = entries
        .iter()
        .find(|(k, _)| k == selected)
        .map(|(_, v)| v.clone())
        .unwrap_or_else(|| empty.unwrap_or("Choose…").into());
    egui::ComboBox::from_id_salt(id)
        .selected_text(title)
        .width(260.0)
        .show_ui(ui, |ui| {
            if let Some(label) = empty {
                ui.selectable_value(selected, String::new(), label);
            }
            for (k, v) in entries {
                ui.selectable_value(selected, k, v);
            }
        });
}
fn items(snapshot: &Value, key: &str) -> Vec<(String, String)> {
    data::list(snapshot, key)
        .iter()
        .map(|v| (data::text(v, "id").into(), data::text(v, "name").into()))
        .collect()
}
fn status_color(state: &str) -> egui::Color32 {
    match state {
        "completed" | "accepted" | "approved" | "delivered" | "ready" => theme::SAGE,
        "failed" | "blocked" | "needs_review" | "unavailable" => theme::ERROR,
        "running" | "queued" | "listed" => theme::SKY,
        _ => theme::GOLD,
    }
}
fn output_text(value: &Value) -> String {
    if let Some(s) = value.as_str() {
        return s.into();
    }
    if value.is_null() {
        return String::new();
    }
    serde_json::to_string_pretty(value).unwrap_or_default()
}
fn run_brief(ui: &mut egui::Ui, run: &Value) {
    let brief = data::text(run, "brief");
    let compact = brief.split_whitespace().collect::<Vec<_>>().join(" ");
    let shortened = compact.chars().count() > 500;
    let preview = if shortened {
        format!("{}…", compact.chars().take(500).collect::<String>())
    } else {
        compact
    };
    theme::muted(
        ui,
        if shortened {
            "Brief excerpt · first 500 characters"
        } else {
            "Brief preview"
        },
    );
    ui.add(egui::Label::new(preview).wrap().selectable(true));
    egui::CollapsingHeader::new("Full brief / handoff context")
        .id_salt(("full-brief", data::text(run, "id")))
        .show(ui, |ui| {
            egui::ScrollArea::vertical()
                .id_salt(("brief-context", data::text(run, "id")))
                .max_height(240.0)
                .show(ui, |ui| {
                    ui.add(egui::Label::new(brief).wrap().selectable(true));
                });
        });
}
fn render_data(ui: &mut egui::Ui, value: &Value, depth: usize) {
    if depth > 5 {
        theme::muted(ui, "Nested content exceeds the display depth.");
        return;
    }
    match value {
        Value::String(text) => {
            ui.add(egui::Label::new(text).wrap().selectable(true));
        }
        Value::Array(rows) => {
            for (index, row) in rows.iter().take(100).enumerate() {
                ui.push_id(index, |ui| {
                    if let Some(s) = row.as_str() {
                        ui.label(format!("• {s}"));
                    } else {
                        render_data(ui, row, depth + 1);
                        ui.separator();
                    }
                });
            }
        }
        Value::Object(fields) => {
            for (key, value) in fields.iter().take(40) {
                ui.label(RichText::new(key.replace('_', " ")).color(theme::SAGE));
                render_data(ui, value, depth + 1);
            }
        }
        other => {
            ui.label(other.to_string());
        }
    }
}

impl StudioApp {
    pub fn teams(&mut self, ui: &mut egui::Ui) {
        self.page_heading(
            ui,
            "Teams that move work forward.",
            "Connect specialists, define the handoffs, and choose who accepts the result.",
        );
        let teams = data::list(&self.snapshot, "teams");
        if self.selected_team.is_empty()
            && let Some(first) = teams.first()
        {
            self.selected_team = data::text(first, "id").into();
        }
        ui.horizontal_wrapped(|ui|{
            pick(ui,"team-selection",&mut self.selected_team,items(&self.snapshot,"teams"),None);
            if ui.add_enabled(self.can_write(),egui::Button::new("+ Create team")).clicked(){self.open_editor(EntityKind::Team,data::new_team());}
            if ui.button("Ask Agent Resources to design a team").clicked(){self.selected_team="core-resources".into();if self.run_brief.trim().is_empty(){self.run_brief="Design a specialized team for: \n\nDefine each role, its boundaries, tools, skills, context and handoffs. Identify any unavailable capability. Produce a reviewable team blueprint and acceptance criteria.".into();}}
        });
        ui.add_space(18.0);
        let Some(team) = data::find(&self.snapshot, "teams", &self.selected_team) else {
            theme::muted(ui, "Create a team or connect to load the shared templates.");
            return;
        };
        egui::ScrollArea::vertical().id_salt("teams-scroll").show(ui,|ui|{
            theme::frame().show(ui,|ui|{
                ui.horizontal(|ui|{ui.vertical(|ui|{ui.heading(data::text(&team,"name"));theme::muted(ui,data::text(&team,"purpose"));});ui.with_layout(Layout::right_to_left(Align::Center),|ui|{if ui.button("Edit team & workflow").clicked(){self.open_editor(EntityKind::Team,team.clone());}});});
                ui.add_space(12.0);theme::badge(ui,&format!("Final owner: {}",data::name(&self.snapshot,"agents",data::text(&team,"owner_id"))),theme::GOLD);
                ui.horizontal_wrapped(|ui|{
                    for id in data::strings(&team,"agent_ids"){if let Some(agent)=data::find(&self.snapshot,"agents",&id){ui.vertical(|ui|{
                        characters::avatar(ui,54.0,data::text(&agent,"character"),data::text(&agent,"accent"));
                        if ui.small_button(data::text(&agent,"name")).clicked(){self.open_editor(EntityKind::Agent,agent.clone());}
                    });}}
                });
            });ui.add_space(18.0);
            ui.heading("The handoff path");theme::muted(ui,"Arrows represent dependencies. The owner accepts the deliverable after the working stages.");
            let stages=data::list(&team,"stages");
            if stages.is_empty(){theme::muted(ui,"This team is a draft. Add members and stages before running it.");}
            for(index,stage)in stages.iter().enumerate(){
                ui.horizontal(|ui|{
                    ui.label(RichText::new(format!("{:02}",index+1)).size(24.0).color(theme::SAGE));
                    theme::frame().show(ui,|ui|{ui.set_min_width(ui.available_width().min(620.0));
                        ui.horizontal(|ui|{ui.label(RichText::new(data::text(stage,"name")).size(18.0).strong());theme::badge(ui,data::text(stage,"kind"),theme::SKY);});
                        ui.label(data::name(&self.snapshot,"agents",data::text(stage,"agent_id")));
                        let predecessors=data::strings(stage,"depends_on").iter().map(|id|stages.iter().find(|s|data::text(s,"id")==id).map(|s|data::text(s,"name")).unwrap_or(id)).map(str::to_owned).collect::<Vec<_>>();
                        theme::muted(ui,if predecessors.is_empty(){"Starts from the brief".into()}else{format!("Receives work from: {}",predecessors.join(" + "))});
                        if stage["requires_approval"]==true{theme::badge(ui,"Owner review required",theme::GOLD);}
                    });
                });
            }
            ui.add_space(18.0);theme::frame().show(ui,|ui|{
                ui.heading("Give this team a brief");theme::muted(ui,"The run snapshots every role and model. Later profile edits apply to future runs.");
                ui.add(egui::TextEdit::multiline(&mut self.run_brief).desired_rows(5).desired_width(f32::INFINITY).hint_text("What should this team deliver? Include the audience, source material and what a good result must satisfy."));
                if ui.add_enabled(self.can_write()&&!self.run_brief.trim().is_empty()&&!stages.is_empty(),egui::Button::new("Start team run")).clicked(){self.post("run","/api/studio/runs".into(),json!({"key":uuid::Uuid::new_v4().to_string(),"team_id":self.selected_team,"brief":self.run_brief}));}
            });
        });
    }
    pub fn work(&mut self, ui: &mut egui::Ui) {
        self.page_heading(
            ui,
            "Work with a visible trail.",
            "Inspect what happened, review the result, and pass it to the next team.",
        );
        let runs = data::list(&self.snapshot, "runs");
        if self.selected_run.is_empty()
            && let Some(first) = runs.first()
        {
            self.selected_run = data::text(first, "id").into();
        }
        let previous_run = self.selected_run.clone();
        ui.horizontal_wrapped(|ui| {
            pick(
                ui,
                "run-selection",
                &mut self.selected_run,
                runs.iter()
                    .map(|r| {
                        (
                            data::text(r, "id").into(),
                            format!(
                                "{} · {}",
                                data::name(&self.snapshot, "teams", data::text(r, "team_id")),
                                data::text(r, "state")
                            ),
                        )
                    })
                    .collect(),
                Some("Choose a run"),
            );
            if ui.button("Start from a team").clicked() {
                self.tab = Tab::Teams;
            }
        });
        ui.add_space(18.0);
        if previous_run != self.selected_run {
            self.cancel_confirm = false;
            self.run_detail = None;
            self.decision_stage.clear();
            self.decision_feedback.clear();
            self.request_run();
        }
        if self.run_detail.is_none() {
            self.request_run();
        }
        let detail = self
            .run_detail
            .clone()
            .filter(|r| data::text(r, "id") == self.selected_run);
        let full_detail = detail.is_some() || self.options.fixture.is_some();
        let Some(run) = detail.or_else(|| {
            runs.into_iter()
                .find(|r| data::text(r, "id") == self.selected_run)
        }) else {
            theme::frame().show(ui,|ui|{ui.heading("No team runs yet");theme::muted(ui,"Choose a team, give it a clear brief, and follow each stage here. Queued work is never presented as a finished deliverable.");});
            return;
        };
        egui::ScrollArea::vertical().id_salt("work-scroll").show(ui,|ui|{
            if !full_detail{theme::badge(ui,"Summary only · loading complete outputs",theme::GOLD);}
            theme::frame().show(ui,|ui|{ui.horizontal(|ui|{ui.heading(data::name(&self.snapshot,"teams",data::text(&run,"team_id")));theme::badge(ui,data::text(&run,"state"),status_color(data::text(&run,"state")));});run_brief(ui,&run);theme::muted(ui,format!("Run {} · revision {}",data::text(&run,"id"),run["revision"]));if !data::text(&run,"error").is_empty(){ui.add(egui::Label::new(RichText::new(data::text(&run,"error")).color(theme::ERROR)).wrap().selectable(true));}});
            ui.add_space(14.0);let steps=data::list(&run,"steps");
            for step in &steps{let stage=step.get("stage").unwrap_or(step);let state=data::text(step,"state");
                theme::frame().show(ui,|ui|{
                    ui.horizontal(|ui|{ui.label(RichText::new(data::text(stage,"name")).size(18.0).strong());theme::badge(ui,state,status_color(state));});
                    theme::muted(ui,data::name(&self.snapshot,"agents",data::text(stage,"agent_id")));
                    if !data::text(step,"error").is_empty(){ui.colored_label(theme::ERROR,data::text(step,"error"));}
                    let output=output_text(&step["output"]);if !output.is_empty(){egui::CollapsingHeader::new("Result & evidence").id_salt(data::text(stage,"id")).default_open(state.contains("review")||state.contains("owner")).show(ui,|ui|{ui.add(egui::Label::new(output).wrap().selectable(true));for artifact in data::list(step,"artifacts"){ui.separator();render_data(ui,&artifact,0);}});}
                    if !data::text(step,"job_id").is_empty(){ui.monospace(format!("Job {} · attempt {}",data::text(step,"job_id"),step["attempt"]));}
                });ui.add_space(8.0);
            }
            ui.add_space(8.0);theme::frame().show(ui,|ui|{
                ui.heading("Owner decision");theme::muted(ui,"Acceptance is an explicit decision. Request changes with concrete feedback; unrelated completed stages are not blindly rerun.");
                let candidates:Vec<_>=steps.iter().filter(|s|{matches!(data::text(s,"state"),"completed"|"awaiting_review"|"awaiting_owner"|"changes_requested"|"failed"|"cancelled"|"needs_review"|"blocked")}).map(|s|{let stage=s.get("stage").unwrap_or(s);(data::text(stage,"id").to_owned(),data::text(stage,"name").to_owned())}).collect();
                if !candidates.iter().any(|(id,_)|id==&self.decision_stage){self.decision_stage=steps.iter().find(|s|matches!(data::text(s,"state"),"awaiting_owner"|"awaiting_review"|"changes_requested")).map(|s|data::text(s.get("stage").unwrap_or(s),"id").to_owned()).or_else(||candidates.first().map(|(id,_)|id.clone())).unwrap_or_default();}
                pick(ui,"decision-stage",&mut self.decision_stage,candidates,None);
                ui.add(egui::TextEdit::multiline(&mut self.decision_feedback).desired_rows(3).desired_width(f32::INFINITY).hint_text("Feedback, acceptance evidence, or changes needed…"));
                ui.checkbox(&mut self.cancel_confirm,"Confirm cancellation if I choose Cancel run below");
                ui.horizontal(|ui|{
                    for(decision,label)in[("approve","Accept stage"),("request_changes","Request changes"),("cancel","Cancel run")]{
                        let selected=steps.iter().find(|s|data::text(s.get("stage").unwrap_or(s),"id")==self.decision_stage);
                        let eligible=match decision{"approve"=>selected.is_some_and(|s|matches!(data::text(s,"state"),"awaiting_review"|"awaiting_owner"|"changes_requested")),"request_changes"=>!self.decision_stage.is_empty()&&!self.decision_feedback.trim().is_empty(),_=>self.cancel_confirm};
                        let allowed=self.can_write()&&full_detail&&eligible&&data::text(&run,"state")!="cancelled";
                        if ui.add_enabled(allowed,egui::Button::new(label)).clicked(){self.post("decision",format!("/api/studio/runs/{}/decision",self.selected_run),json!({"key":uuid::Uuid::new_v4().to_string(),"expected_revision":run["revision"],"stage_id":self.decision_stage,"decision":decision,"feedback":self.decision_feedback}));}
                    }
                });
            });ui.add_space(16.0);
            theme::frame().show(ui,|ui|{
                ui.heading("Hand off to another team");theme::muted(ui,"The receiving team gets this run's output, your brief and a traceable link to the source.");
                pick(ui,"handoff-team",&mut self.handoff_team,items(&self.snapshot,"teams").into_iter().filter(|(id,_)|id!=data::text(&run,"team_id")).collect(),Some("Choose receiving team"));
                ui.add(egui::TextEdit::multiline(&mut self.handoff_brief).desired_rows(3).desired_width(f32::INFINITY).hint_text("What should the receiving team do with this work?"));
                if ui.add_enabled(self.can_write()&&!self.handoff_team.is_empty()&&!self.handoff_brief.trim().is_empty(),egui::Button::new("Create linked handoff")).clicked(){self.post("handoff",format!("/api/studio/runs/{}/handoff",self.selected_run),json!({"key":uuid::Uuid::new_v4().to_string(),"target_team_id":self.handoff_team,"brief":self.handoff_brief}));}
            });
            self.blueprints(ui);
        });
    }
    fn blueprints(&mut self, ui: &mut egui::Ui) {
        for proposal in data::list(&self.snapshot, "proposals") {
            if data::text(&proposal, "run_id") != self.selected_run {
                continue;
            }
            ui.add_space(16.0);
            theme::frame().show(ui,|ui|{
                ui.heading("Team blueprint");theme::badge(ui,data::text(&proposal,"state"),theme::GOLD);
                let body=&proposal["body"];let serialized=serde_json::to_string_pretty(body).unwrap_or_default();
                let digest=format!("{:x}",Sha256::digest(serialized.as_bytes()));let id=data::text(&proposal,"id").to_owned();
                theme::muted(ui,"Review the full definition below. Applying creates new draft roles and a team; choose compatible models before running them.");
                ui.add(egui::Label::new(&serialized).wrap().selectable(true));
                let valid=body["agents"].is_array()&&body["team"].is_object()&&data::text(&proposal,"state")!="applied";
                let mut reviewed=self.reviewed_blueprint.as_ref()==Some(&(id.clone(),digest.clone()));
                if ui.checkbox(&mut reviewed,"I reviewed this complete blueprint").changed(){self.reviewed_blueprint=reviewed.then_some((id.clone(),digest));}
                if ui.add_enabled(valid&&reviewed&&self.can_write(),egui::Button::new("Apply reviewed blueprint")).clicked(){self.post("blueprint",format!("/api/studio/proposals/{id}/apply"),json!({"key":uuid::Uuid::new_v4().to_string()}));}
                if !valid&&data::text(&proposal,"state")!="applied"{theme::muted(ui,"This artifact is not a structured, applicable team blueprint.");}
            });
        }
    }
    pub fn messages(&mut self, ui: &mut egui::Ui) {
        self.page_heading(
            ui,
            "Conversations with receipts.",
            "Internal agent messages preserve the exact recipient, full text and delivery record.",
        );
        egui::ScrollArea::vertical().id_salt("messages-scroll").show(ui,|ui|{
            theme::frame().show(ui,|ui|{
                ui.heading("Compose an internal message");
                if self.verified_message.is_none(){
                    ui.horizontal_wrapped(|ui|{ui.vertical(|ui|{ui.label("From");pick(ui,"from-agent",&mut self.message_from,items(&self.snapshot,"agents"),Some("Select sender"));});ui.vertical(|ui|{ui.label("To");pick(ui,"to-agent",&mut self.message_to,items(&self.snapshot,"agents"),Some("Select recipient"));});});
                    ui.label("Related run · optional");pick(ui,"message-run",&mut self.message_run,data::list(&self.snapshot,"runs").iter().map(|r|(data::text(r,"id").into(),format!("{} · {}",data::name(&self.snapshot,"teams",data::text(r,"team_id")),data::text(r,"id")))).collect(),Some("No related run"));
                    ui.add(egui::TextEdit::multiline(&mut self.message_text).desired_rows(6).desired_width(f32::INFINITY).hint_text("The complete message…"));
                    if ui.add_enabled(self.options.fixture.is_none(),egui::Button::new("Review exact message")).clicked(){match self.stage_message(){Ok(message)=>{self.verified_message=Some(message);self.message_attempted=false;},Err(error)=>self.inform(error,true)}}
                }else if let Some(staged)=self.verified_message.clone(){
                    let payload:Value=serde_json::from_str(&staged.bytes).unwrap_or(Value::Null);
                    ui.label(RichText::new("Readback before sending").color(theme::GOLD).strong());
                    ui.label(format!("From: {}",data::name(&self.snapshot,"agents",data::text(&payload,"from_agent_id"))));ui.monospace(data::text(&payload,"from_agent_id"));
                    ui.label(format!("To: {}",data::name(&self.snapshot,"agents",data::text(&payload,"to_agent_id"))));ui.monospace(data::text(&payload,"to_agent_id"));
                    if !data::text(&payload,"run_id").is_empty(){ui.label(format!("Run: {}",data::text(&payload,"run_id")));}
                    ui.separator();ui.add(egui::Label::new(data::text(&payload,"text")).wrap().selectable(true));ui.separator();
                    ui.collapsing("Immutable payload verification",|ui|{ui.monospace(&staged.sha256);ui.add(egui::Label::new(&staged.bytes).wrap().selectable(true));});
                    ui.horizontal(|ui|{
                        let unresolved=self.failed_request.as_ref().is_some_and(|r|r.bytes==staged.bytes);
                        if ui.add_enabled(self.can_write()&&!self.message_attempted&&!unresolved,egui::Button::new("Send verified message")).clicked(){
                            match staged.verify(&self.snapshot){Ok(())=>{self.message_attempted=true;self.post_bytes("message","/api/studio/messages".into(),staged.bytes.clone());},Err(error)=>self.inform(error,true)}
                        }
                        if ui.add_enabled(self.pending.is_none(),egui::Button::new(if self.message_attempted{"Return to retained draft"}else{"Edit draft"})).clicked(){self.verified_message=None;self.message_attempted=false;}
                    });
                    if self.failed_request.as_ref().is_some_and(|r|r.bytes==staged.bytes){theme::muted(ui,"This same payload has an uncertain prior outcome. Use Review retained request above for an explicit identical-key retry after inspecting shared receipts.");}
                    if self.message_attempted{theme::muted(ui,"This payload has been submitted once. Inspect its matching receipt; the app will not send it again automatically.");}
                }
            });ui.add_space(22.0);ui.heading("Message history");
            let messages=data::list(&self.snapshot,"messages");if messages.is_empty(){theme::muted(ui,"No internal messages yet.");}
            for message in messages.iter().rev().take(100){theme::frame().show(ui,|ui|{
                let payload=message.get("payload").unwrap_or(message);
                ui.label(RichText::new(format!("{}  →  {}",data::name(&self.snapshot,"agents",data::text(payload,"from_agent_id")),data::name(&self.snapshot,"agents",data::text(payload,"to_agent_id")))).strong());
                theme::badge(ui,data::text(message,"state"),status_color(data::text(message,"state")));ui.add(egui::Label::new(data::text(payload,"text")).wrap().selectable(true));
                ui.collapsing("Receipt",|ui|{for key in ["id","payload_hash","created"]{if !data::text(message,key).is_empty(){ui.monospace(format!("{key}: {}",data::text(message,key)));}}ui.add(egui::Label::new(serde_json::to_string_pretty(payload).unwrap_or_default()).wrap().selectable(true));});
            });ui.add_space(8.0);}
        });
    }
    pub fn resources(&mut self, ui: &mut egui::Ui) {
        self.page_heading(
            ui,
            "The resources behind your crew.",
            "Models are interchangeable routes. Skills and context belong to the agent.",
        );
        ui.horizontal(|ui| {
            for (index, title) in ["Models", "Tools", "Skills", "Agent Commons"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.resource_tab, index, *title);
            }
        });
        ui.add_space(18.0);
        egui::ScrollArea::vertical().id_salt("resource-scroll").show(ui,|ui|{match self.resource_tab{
            0=>{theme::muted(ui,"This is the recognized route catalog, not a promise that every model has passed a task test. Availability is shown per route.");
                let models=data::list(&self.snapshot,"models");if models.is_empty(){theme::muted(ui,"Waiting for the devices to publish their recognized models.");}
                for model in models{theme::frame().show(ui,|ui|{ui.horizontal(|ui|{ui.label(RichText::new(data::text(&model,"label")).size(18.0).strong());theme::badge(ui,data::text(&model,"availability"),status_color(data::text(&model,"availability")));});ui.label(format!("{} · {} · {}",data::text(&model,"harness"),data::text(&model,"node"),data::text(&model,"provider")));ui.monospace(data::text(&model,"model"));theme::muted(ui,data::text(&model,"notes"));});ui.add_space(8.0);}
            },
            1=>{theme::muted(ui,"An agent can require a tool before it is connected. Work that needs an unavailable capability remains explicitly blocked.");
                for tool in data::list(&self.snapshot,"tools"){theme::frame().show(ui,|ui|{ui.horizontal(|ui|{ui.heading(data::text(&tool,"name"));let available=tool["available"]==true;theme::badge(ui,if available{"Configured"}else{"Needs connection"},if available{theme::SAGE}else{theme::GOLD});});ui.label(data::text(&tool,"description"));theme::muted(ui,data::text(&tool,"reason"));});ui.add_space(8.0);}
            },
            2=>{if ui.add_enabled(self.can_write(),egui::Button::new("+ Create a reusable skill")).clicked(){self.open_editor(EntityKind::Skill,data::new_skill());}ui.add_space(12.0);
                for skill in data::list(&self.snapshot,"skills"){theme::frame().show(ui,|ui|{ui.horizontal(|ui|{ui.heading(data::text(&skill,"name"));if ui.button("Edit skill").clicked(){self.open_editor(EntityKind::Skill,skill.clone());}});ui.label(data::text(&skill,"description"));theme::muted(ui,format!("Revision {} · {} explicit context references",skill["revision"],data::list(&skill,"context_refs").len()));});ui.add_space(8.0);}
            },
            _=>{
                theme::frame().show(ui,|ui|{ui.heading("Agent Commons");ui.label("The shared operational knowledge vault for this crew and its harnesses.");theme::muted(ui,"Common context, role-specific memories, team knowledge, skills, source maps, hardware guidance and safe improvement procedures live here. Each agent loads only its explicit context references.");
                    if let Some(vault)=self.snapshot.get("vault").or_else(||self.snapshot.get("vault_status")){render_data(ui,vault,0);}else{theme::muted(ui,"Vault synchronization is managed outside the desktop. Runtime files and credentials are not part of vault Git.");}
                });ui.add_space(16.0);
                for agent in data::list(&self.snapshot,"agents"){let refs=data::strings(&agent,"context_refs");if refs.is_empty(){continue;}ui.collapsing(format!("{} · context pack",data::text(&agent,"name")),|ui|{for reference in refs{ui.monospace(reference);}if ui.button("Edit this context pack").clicked(){self.open_editor(EntityKind::Agent,agent.clone());}});}
            }
        }});
    }
    pub fn workspace(&mut self, ui: &mut egui::Ui) {
        self.page_heading(ui,"A workspace that grows with the work.","Agents can add validated notes, checklists and evidence panels without replacing the app.");
        ui.horizontal_wrapped(|ui|{
            pick(ui,"workspace-team",&mut self.selected_team,items(&self.snapshot,"teams"),Some("All teams"));
            if ui.add_enabled(self.can_write(),egui::Button::new("+ Add workspace panel")).clicked(){self.open_editor(EntityKind::Panel,json!({"id":uuid::Uuid::new_v4().to_string(),"team_id":self.selected_team,"title":"","kind":"notes","data":"","revision":0,"source_job":null}));}
        });
        ui.add_space(18.0);
        let panels: Vec<_> = data::list(&self.snapshot, "panels")
            .into_iter()
            .filter(|p| {
                self.selected_team.is_empty() || data::text(p, "team_id") == self.selected_team
            })
            .collect();
        egui::ScrollArea::vertical().id_salt("live-panels").show(ui,|ui|{
            if panels.is_empty(){theme::frame().show(ui,|ui|{characters::avatar(ui,70.0,"owl","rose");ui.heading("Room for what comes next");theme::muted(ui,"Create a panel or run a team that returns a workspace update. Live data appears here; active editor drafts remain untouched.");});}
            for panel in panels{ui.push_id(data::text(&panel,"id"),|ui|{theme::frame().show(ui,|ui|{
                ui.horizontal(|ui|{ui.heading(data::text(&panel,"title"));theme::badge(ui,data::text(&panel,"kind"),theme::SKY);ui.with_layout(Layout::right_to_left(Align::Center),|ui|{if ui.button("Edit panel").clicked(){self.open_editor(EntityKind::Panel,panel.clone());}});});
                theme::muted(ui,format!("{} · revision {}",data::name(&self.snapshot,"teams",data::text(&panel,"team_id")),panel["revision"]));ui.add_space(12.0);render_data(ui,&panel["data"],0);
                if !data::text(&panel,"source_job").is_empty(){ui.separator();ui.monospace(format!("Source job: {}",data::text(&panel,"source_job")));}
            });ui.add_space(16.0);});}
        });
    }
}
