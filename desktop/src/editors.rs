use crate::{
    app::{EntityKind, StudioApp},
    characters, data, theme,
};
use eframe::egui::{self, RichText};
use serde_json::{Value, json};

fn field(ui: &mut egui::Ui, value: &mut Value, key: &str, label: &str, multiline: usize) -> bool {
    ui.label(RichText::new(label).strong());
    let mut content = data::text(value, key).to_owned();
    let changed = if multiline > 0 {
        ui.add(
            egui::TextEdit::multiline(&mut content)
                .desired_rows(multiline)
                .desired_width(f32::INFINITY),
        )
        .changed()
    } else {
        ui.add(egui::TextEdit::singleline(&mut content).desired_width(f32::INFINITY))
            .changed()
    };
    if changed {
        value[key] = json!(content);
    }
    changed
}
fn options(
    ui: &mut egui::Ui,
    value: &mut Value,
    key: &str,
    label: &str,
    choices: Vec<(String, String)>,
    nullable: bool,
) -> bool {
    ui.label(RichText::new(label).strong());
    let before = value[key].clone();
    let mut selected = data::text(value, key).to_owned();
    let title = choices
        .iter()
        .find(|(id, _)| id == &selected)
        .map(|(_, name)| name.clone())
        .unwrap_or_else(|| {
            if selected.is_empty() {
                "Not assigned".into()
            } else {
                selected.clone()
            }
        });
    egui::ComboBox::from_id_salt(("field", key))
        .selected_text(title)
        .width(ui.available_width().min(500.0))
        .show_ui(ui, |ui| {
            if nullable {
                ui.selectable_value(&mut selected, String::new(), "Not assigned");
            }
            for (id, name) in choices {
                ui.selectable_value(&mut selected, id, name);
            }
        });
    value[key] = if selected.is_empty() && nullable {
        Value::Null
    } else {
        json!(selected)
    };
    value[key] != before
}
fn lines(ui: &mut egui::Ui, content: &mut String, label: &str) -> bool {
    ui.label(RichText::new(label).strong());
    ui.add(
        egui::TextEdit::multiline(content)
            .desired_rows(3)
            .desired_width(f32::INFINITY),
    )
    .changed()
}
fn check_list(
    ui: &mut egui::Ui,
    value: &mut Value,
    key: &str,
    label: &str,
    entries: Vec<Value>,
) -> bool {
    ui.label(RichText::new(label).strong());
    let before = value[key].clone();
    let mut selected = data::strings(value, key);
    if entries.is_empty() {
        theme::muted(ui, "No registered entries yet.");
    }
    for entry in entries {
        let id = data::text(&entry, "id");
        let mut on = selected.iter().any(|x| x == id);
        let mut label = data::text(&entry, "name").to_owned();
        if entry.get("available").is_some_and(|x| x == false) {
            label.push_str(" · not connected");
        }
        if ui
            .checkbox(&mut on, label)
            .on_hover_text(data::text(&entry, "description"))
            .changed()
        {
            if on {
                selected.push(id.into());
            } else {
                selected.retain(|x| x != id);
            }
        }
    }
    value[key] = json!(selected);
    value[key] != before
}
impl StudioApp {
    pub fn editor_window(&mut self, ctx: &egui::Context) {
        let Some(mut editor) = self.editor.take() else {
            return;
        };
        let mut open = true;
        let mut save = false;
        egui::Window::new(format!("{} profile",editor.kind.label())).id(egui::Id::unique("entity-editor")).open(&mut open).default_width(650.0).default_height(720.0).resizable(true).show(ctx,|ui|{
            let id=data::text(&editor.value,"id").to_owned();
            ui.horizontal(|ui|{theme::badge(ui,if editor.value["revision"].as_u64().unwrap_or(0)==0{"New definition"}else{"Versioned definition"},theme::SAGE);theme::muted(ui,format!("Revision {}",editor.value["revision"]));});
            theme::muted(ui,"Changes apply to future work. Active runs keep their original agent and model snapshot.");
            ui.separator();
            if self.error&&!self.notice.is_empty(){ui.colored_label(theme::ERROR,&self.notice);}
            if let Some(current)=data::find(&self.snapshot,editor.kind.route(),&id)
                && current["revision"].as_u64().unwrap_or(0)>editor.value["revision"].as_u64().unwrap_or(0) {
                ui.colored_label(theme::GOLD,"This definition changed on another device. Your edits are retained.");
                egui::CollapsingHeader::new("Review the current shared definition before rebasing").show(ui,|ui|{
                    ui.add(egui::Label::new(serde_json::to_string_pretty(&current).unwrap_or_default()).wrap().selectable(true));
                    theme::muted(ui,"Keeping your draft with the current revision will replace these fields when you save. Check the shared changes first.");
                    if ui.add_enabled(self.pending.is_none(),egui::Button::new("Keep my edits and adopt this revision")).clicked(){editor.value["revision"]=current["revision"].clone();editor.dirty=true;}
                });
            }
            egui::ScrollArea::vertical().id_salt("editor-scroll").max_height((ctx.content_rect().height()-230.0).max(240.0)).show(ui,|ui|{
                ui.add_enabled_ui(self.pending.is_none(),|ui|{
                    editor.dirty|=field(ui,&mut editor.value,if editor.kind==EntityKind::Panel{"title"}else{"name"},"Name",0);
                    match editor.kind{
                        EntityKind::Agent=>{
                            ui.horizontal(|ui|{characters::avatar(ui,78.0,data::text(&editor.value,"character"),data::text(&editor.value,"accent"));ui.vertical(|ui|{
                                editor.dirty|=options(ui,&mut editor.value,"character","Character",characters::CHARACTERS.iter().map(|s|(s.to_string(),s.to_string())).collect(),false);
                                editor.dirty|=options(ui,&mut editor.value,"accent","Accent",theme::ACCENTS.iter().map(|s|(s.to_string(),s.to_string())).collect(),false);
                            });});
                            editor.dirty|=field(ui,&mut editor.value,"role","Specialist role",0);
                            editor.dirty|=field(ui,&mut editor.value,"mission","Mission",2);
                            editor.dirty|=field(ui,&mut editor.value,"instructions","Tailored working instructions",5);
                            editor.dirty|=options(ui,&mut editor.value,"team_id","Home team",data::list(&self.snapshot,"teams").iter().map(|v|(data::text(v,"id").into(),data::text(v,"name").into())).collect(),true);
                            let mut people=vec![("human:operator".into(),"Operator · human owner".into())];people.extend(data::list(&self.snapshot,"agents").iter().filter(|a|data::text(a,"id")!=id).map(|v|(data::text(v,"id").into(),data::text(v,"name").into())));
                            editor.dirty|=options(ui,&mut editor.value,"reports_to","Reports to",people,true);
                            let previous=data::text(&editor.value,"harness").to_owned();
                            editor.dirty|=options(ui,&mut editor.value,"harness","Harness",["hermes","openclaw","codex"].iter().map(|s|(s.to_string(),s.to_string())).collect(),false);
                            if data::text(&editor.value,"harness")!=previous{editor.value["model_ref"]=Value::Null;}
                            let models=data::list(&self.snapshot,"models");
                            let choices=models.iter().filter(|v|data::text(v,"harness")==data::text(&editor.value,"harness")).map(|v|(data::text(v,"id").into(),format!("{} · {} · {}",data::text(v,"label"),data::text(v,"node"),data::text(v,"availability")))).collect();
                            editor.dirty|=options(ui,&mut editor.value,"model_ref","Model & execution route",choices,true);
                            if let Some(m)=models.iter().find(|m|data::text(m,"id")==data::text(&editor.value,"model_ref")){theme::muted(ui,data::text(m,"notes"));ui.monospace(format!("{} / {}",data::text(m,"provider"),data::text(m,"model")));}
                            theme::muted(ui,"Listed means discovered, not benchmarked. An absent device or unavailable model never triggers a silent provider fallback.");
                            ui.separator();editor.dirty|=check_list(ui,&mut editor.value,"tool_ids","Required tools",data::list(&self.snapshot,"tools"));
                            editor.dirty|=check_list(ui,&mut editor.value,"skill_ids","Skill library",data::list(&self.snapshot,"skills"));
                            editor.dirty|=lines(ui,&mut editor.buffers.context,"Agent Commons context paths · one per line");
                        },
                        EntityKind::Team=>{
                            editor.dirty|=field(ui,&mut editor.value,"purpose","Team purpose",3);
                            editor.dirty|=check_list(ui,&mut editor.value,"agent_ids","Team members",data::list(&self.snapshot,"agents"));
                            let members=data::strings(&editor.value,"agent_ids");
                            let mut owners=vec![("human:operator".into(),"Operator · human owner".into())];owners.extend(members.iter().map(|id|(id.clone(),data::name(&self.snapshot,"agents",id))));
                            editor.dirty|=options(ui,&mut editor.value,"owner_id","Final owner",owners.clone(),false);
                            ui.separator();ui.heading("Workflow stages");theme::muted(ui,"Dependencies route each result into the next stage. Review and owner decisions remain visible.");
                            let mut stages=data::list(&editor.value,"stages");let stage_options:Vec<_>=stages.iter().map(|s|(data::text(s,"id").to_owned(),data::text(s,"name").to_owned())).collect();let mut remove=None;
                            for(index,stage)in stages.iter_mut().enumerate(){ui.push_id(index,|ui|{
                                egui::CollapsingHeader::new(format!("{}. {}",index+1,data::text(stage,"name"))).id_salt(data::text(stage,"id").to_owned()).default_open(index==0).show(ui,|ui|{
                                    editor.dirty|=field(ui,stage,"name","Stage name",0);
                                    editor.dirty|=options(ui,stage,"agent_id","Assigned agent",owners.clone(),false);
                                    editor.dirty|=options(ui,stage,"kind","Stage type",["work","review","compose","owner"].iter().map(|s|(s.to_string(),s.to_string())).collect(),false);
                                    editor.dirty|=field(ui,stage,"instructions","Completion criteria",3);
                                    let mut approval=stage["requires_approval"].as_bool().unwrap_or(false);if ui.checkbox(&mut approval,"Require owner review before downstream work").changed(){stage["requires_approval"]=json!(approval);editor.dirty=true;}
                                    let mut dependencies=data::strings(stage,"depends_on");ui.label("Start after:");
                                    for(dep,name)in &stage_options{if dep==data::text(stage,"id"){continue;}let mut selected=dependencies.contains(dep);if ui.checkbox(&mut selected,name).changed(){if selected{dependencies.push(dep.clone());}else{dependencies.retain(|d|d!=dep);}editor.dirty=true;}}
                                    stage["depends_on"]=json!(dependencies);
                                    if ui.small_button("Remove stage from this draft").clicked(){remove=Some(index);}
                                });
                            });}
                            if let Some(index)=remove{let id=data::text(&stages[index],"id").to_owned();stages.remove(index);for stage in &mut stages{stage["depends_on"]=json!(data::strings(stage,"depends_on").into_iter().filter(|x|x!=&id).collect::<Vec<_>>());}editor.dirty=true;}
                            if ui.add_enabled(stages.len()<16,egui::Button::new("+ Add stage")).clicked(){let previous=stages.last().map(|s|data::text(s,"id").to_owned());stages.push(data::new_stage(members.first().map(String::as_str).unwrap_or("human:operator"),previous.as_deref()));editor.dirty=true;}
                            editor.value["stages"]=json!(stages);
                        },
                        EntityKind::Skill=>{
                            editor.dirty|=field(ui,&mut editor.value,"description","What this skill is for",3);
                            editor.dirty|=field(ui,&mut editor.value,"instructions","Reusable instructions",8);
                            editor.dirty|=check_list(ui,&mut editor.value,"tool_ids","Required tools",data::list(&self.snapshot,"tools"));
                            editor.dirty|=lines(ui,&mut editor.buffers.context,"Explicit context paths · one per line");
                            theme::muted(ui,"Skills add instructions and context. They do not grant tool permissions or execute code.");
                        },
                        EntityKind::Panel=>{
                            editor.dirty|=options(ui,&mut editor.value,"team_id","Workspace team",data::list(&self.snapshot,"teams").iter().map(|v|(data::text(v,"id").into(),data::text(v,"name").into())).collect(),false);
                            editor.dirty|=options(ui,&mut editor.value,"kind","Panel type",["notes","checklist","table","artifacts","status","timeline"].iter().map(|s|(s.to_string(),s.to_string())).collect(),false);
                            editor.dirty|=ui.checkbox(&mut editor.buffers.panel_json,"Structured JSON content").changed();
                            ui.label("Panel content");editor.dirty|=ui.add(egui::TextEdit::multiline(&mut editor.buffers.panel).desired_rows(10).desired_width(f32::INFINITY)).changed();
                            theme::muted(ui,"The renderer supports structured data only. HTML, scripts and executable widgets are never evaluated.");
                        }
                    }
                });
            });
            ui.separator();ui.horizontal(|ui|{
                let title=if self.pending.is_some(){"Saving…"}else{"Save definition"};
                let named=if editor.kind==EntityKind::Panel{!data::text(&editor.value,"title").trim().is_empty()}else{!data::text(&editor.value,"name").trim().is_empty()};
                if ui.add_enabled(self.can_write()&&named,egui::Button::new(RichText::new(title).color(theme::INK)).fill(theme::SAGE)).clicked(){save=true;}
                theme::muted(ui,if editor.dirty{"Unsaved draft · polling will not overwrite it"}else{"Current definition"});
            });
        });
        if save {
            let mut value = editor.value.clone();
            match editor
                .buffers
                .apply(&mut value, editor.kind == EntityKind::Panel)
            {
                Ok(()) => self.post(
                    &format!("save:{}", editor.kind.route()),
                    format!("/api/studio/{}", editor.kind.route()),
                    value,
                ),
                Err(error) => self.inform(error, true),
            }
        }
        self.editor = Some(editor);
        if !open {
            self.preserve_draft();
            if let Some(e) = &self.editor
                && e.dirty
            {
                self.recovered_draft = Some(
                    json!({"format_version":1,"kind":e.kind.route(),"value":e.value,"buffers":e.buffers}),
                );
            }
            self.editor = None;
        }
    }
}
