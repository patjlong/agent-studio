//! Versioned agent definitions and durable team execution, independent of a harness.
use crate::store::{JobSpec, Store, now};
use anyhow::{Context, Result, bail, ensure};
use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use uuid::Uuid;

const HUMAN: &str = "human:operator";
const ENTITY_KINDS: &[&str] = &["agents", "teams", "skills", "panels"];
const TEAM_DESIGN_RULES: &str = "When asked to create or redesign a team, return a complete team_blueprint object in the structured result, not only prose. Its fields are agents (complete Agent objects), team (one complete Team object), and optional skills (complete new Skill objects). Carry the whole current blueprint forward through each design stage; the evaluator must return the whole reviewed blueprint together with its explicit review decision. Use new brief-specific IDs and revision 0: application creates entities and never overwrites existing IDs. Every new agent must have team_id equal to the new team ID and appear in agent_ids. Provide 1-16 acyclic stages, ending in exactly one owner stage dependent on all other work. Use model_ref:null until chosen, or an exact recognized frozen model ID with matching harness; never invent model IDs. Tools and existing skills must be recognized IDs; new skills are prompt/context packages with no executable commands or implicit permission grants. Context references must be explicit existing relative vault paths, max 20; use common/mission.md and common/operating-policy.md plus relevant known system guides. Do not invent agents/new-id/context.md or teams/new-id/context.md before those files exist. Keep the complete blueprint compact (prefer under 6000 bytes) so each specialist can preserve it. The operator reviews and applies it separately; no automatic team creation, execution, external messaging, or authority changes.";

fn blueprint_example() -> Value {
    json!({"agents":[{"id":"brief-specialist","name":"Specialist","role":"Brief-specific role","mission":"Define measurable responsibilities","instructions":"Produce evidence and state unresolved limits","character":"fox","accent":"teal","model_ref":null,"harness":"hermes","team_id":"brief-team","reports_to":HUMAN,"tool_ids":[],"skill_ids":["brief-method"],"context_refs":["common/mission.md","common/operating-policy.md"],"revision":0}],"team":{"id":"brief-team","name":"Brief team","purpose":"Describe the requested outcome","owner_id":HUMAN,"agent_ids":["brief-specialist"],"stages":[{"id":"work","name":"Produce artifact","agent_id":"brief-specialist","kind":"work","instructions":"Produce an inspectable artifact against the brief","depends_on":[],"requires_approval":false},{"id":"owner","name":"Owner acceptance","agent_id":HUMAN,"kind":"owner","instructions":"Inspect the complete artifact before accepting it","depends_on":["work"],"requires_approval":true}],"revision":0},"skills":[{"id":"brief-method","name":"Brief method","description":"Tailored evidence checks","instructions":"Check the requested criteria and preserve unresolved findings","tool_ids":[],"context_refs":[],"revision":0}]})
}

fn bounded_rows(rows: impl Iterator<Item = Value>, bytes: usize) -> Vec<Value> {
    let mut result = Vec::new();
    let mut used = 2;
    for row in rows {
        let size = row.to_string().len() + 1;
        if used + size > bytes {
            continue;
        }
        used += size;
        result.push(row);
    }
    result
}

fn design_guidance(run: &Value) -> String {
    let snapshot = &run["snapshot"];
    if text(&snapshot["team"], "id") != "core-resources" {
        return String::new();
    }
    let models = bounded_rows(
        snapshot["models"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .map(|m| json!({"id":m["id"],"harness":m["harness"]})),
        2500,
    );
    let skills = bounded_rows(
        snapshot["skills"]
            .as_object()
            .into_iter()
            .flat_map(|m| m.values())
            .map(|s| json!({"id":s["id"]})),
        1000,
    );
    format!(
        "\nTEAM DESIGN CONTRACT\n{TEAM_DESIGN_RULES}\nComplete schema example (replace sample IDs/names with your tailored design):\n{}\nRecognized model choices from this immutable run snapshot (null is valid): {}\nRecognized existing skill IDs: {}\nRecognized tool catalog captured when this run started (unavailable means disconnected): {}\nKnown optional context: system/codebase-map.md, system/ui-evolution.md, system/hardware.md, system/improvement-loop.md, system/context-contract.md.\n",
        blueprint_example(),
        json!(models),
        json!(skills),
        snapshot.get("design_tools").unwrap_or(&Value::Null)
    )
}

#[cfg(test)]
#[path = "studio_tests.rs"]
mod tests;

fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
fn bounded(value: &str, name: &str, maximum: usize, empty: bool) -> Result<()> {
    ensure!(
        (empty || !value.trim().is_empty()) && value.len() <= maximum,
        "{name} must contain {}-{maximum} bytes",
        if empty { 0 } else { 1 }
    );
    Ok(())
}
fn identifier(id: &str) -> Result<()> {
    ensure!(
        !id.is_empty()
            && id.len() <= 160
            && id.as_bytes()[0].is_ascii_alphanumeric()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)),
        "invalid ID"
    );
    Ok(())
}
fn strings(v: &Value, key: &str, maximum: usize) -> Result<Vec<String>> {
    let list = v
        .get(key)
        .and_then(Value::as_array)
        .context(format!("{key} must be an array"))?;
    ensure!(list.len() <= maximum, "too many {key}");
    let out: Vec<String> = list
        .iter()
        .map(|item| {
            item.as_str()
                .map(str::to_owned)
                .context(format!("{key} entries must be strings"))
        })
        .collect::<Result<_>>()?;
    ensure!(
        out.iter().collect::<BTreeSet<_>>().len() == out.len(),
        "duplicate {key}"
    );
    Ok(out)
}
fn context_refs(v: &Value) -> Result<()> {
    for path in strings(v, "context_refs", 20)? {
        bounded(&path, "context reference", 240, false)?;
        let relative = path.strip_prefix("repo:").unwrap_or(&path);
        ensure!(
            !relative.starts_with('/')
                && !relative.contains('\\')
                && !relative.contains(':')
                && !relative.split('/').any(|part| part.is_empty()
                    || part == "."
                    || part == ".."
                    || part.starts_with('.')
                    || part.ends_with('.')
                    || part.ends_with(' ')
                    || part.contains('~')),
            "context references must be explicit relative paths"
        );
    }
    Ok(())
}
fn truncate(text: &str, maximum: usize) -> String {
    if text.len() <= maximum {
        return text.to_owned();
    }
    let mut end = maximum;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!(
        "{}\n[Excerpt; inspect the linked job for full output.]",
        &text[..end]
    )
}
fn visible_output(raw: &str) -> String {
    if let Ok(value) = serde_json::from_str::<Value>(raw)
        && let Some(parts) = value.get("payloads").and_then(Value::as_array)
    {
        return parts
            .iter()
            .filter_map(|p| p.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("\n\n");
    }
    raw.to_owned()
}
fn structured(text: &str) -> Option<Value> {
    let trimmed = text.trim();
    let candidate = trimmed
        .strip_prefix("```json\r\n")
        .or_else(|| trimmed.strip_prefix("```json\n"))
        .or_else(|| trimmed.strip_prefix("```\r\n"))
        .or_else(|| trimmed.strip_prefix("```\n"))
        .and_then(|s| {
            s.strip_suffix("\r\n```")
                .or_else(|| s.strip_suffix("\n```"))
        })
        .unwrap_or(trimmed);
    serde_json::from_str::<Value>(candidate)
        .ok()
        .filter(Value::is_object)
}
fn rework_target(steps: &[Value], requested: usize, explicit: &str) -> Result<String> {
    let mut queue = vec![requested];
    let mut seen = BTreeSet::new();
    let mut producer = None;
    let mut cursor = 0;
    while cursor < queue.len() {
        let step = &steps[queue[cursor]];
        cursor += 1;
        if !seen.insert(text(step, "id").to_owned()) {
            continue;
        }
        if producer.is_none()
            && matches!(text(step, "kind"), "work" | "compose")
            && text(step, "agent_id") != HUMAN
        {
            producer = Some(text(step, "id").to_owned());
        }
        for id in strings(step, "depends_on", 16)? {
            queue.push(
                steps
                    .iter()
                    .position(|s| text(s, "id") == id)
                    .context("unknown upstream stage")?,
            );
        }
    }
    if !explicit.is_empty() {
        ensure!(
            seen.contains(explicit),
            "rework target must be the selected stage or one of its upstream producers"
        );
        let step = steps
            .iter()
            .find(|s| text(s, "id") == explicit)
            .context("unknown rework target")?;
        ensure!(
            matches!(text(step, "kind"), "work" | "compose") && text(step, "agent_id") != HUMAN,
            "rework target must be a producing work or compose stage"
        );
        return Ok(explicit.to_owned());
    }
    producer.context("no upstream producing stage; revise the workflow before requesting rework")
}
fn depth(value: &Value) -> usize {
    match value {
        Value::Array(a) => 1 + a.iter().map(depth).max().unwrap_or(0),
        Value::Object(o) => 1 + o.values().map(depth).max().unwrap_or(0),
        _ => 0,
    }
}

impl Store {
    pub fn studio_initialize(&self) -> Result<()> {
        // Additive migration: v0.1 jobs and credential roles are not rewritten.
        self.db.execute_batch("BEGIN IMMEDIATE;
            CREATE TABLE IF NOT EXISTS studio_migrations(version INTEGER PRIMARY KEY, applied INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS studio_meta(key TEXT PRIMARY KEY,value INTEGER NOT NULL);
            INSERT OR IGNORE INTO studio_meta(key,value) VALUES('revision',0);
            CREATE TABLE IF NOT EXISTS studio_entities(kind TEXT NOT NULL,id TEXT NOT NULL,revision INTEGER NOT NULL,body TEXT NOT NULL,source TEXT,updated INTEGER NOT NULL,PRIMARY KEY(kind,id));
            CREATE TABLE IF NOT EXISTS studio_runs(id TEXT PRIMARY KEY,key TEXT UNIQUE NOT NULL,request TEXT NOT NULL,snapshot TEXT NOT NULL,state TEXT NOT NULL,revision INTEGER NOT NULL,created INTEGER NOT NULL,updated INTEGER NOT NULL,parent_run TEXT);
            CREATE TABLE IF NOT EXISTS studio_steps(run_id TEXT NOT NULL,id TEXT NOT NULL,body TEXT NOT NULL,PRIMARY KEY(run_id,id));
            CREATE TABLE IF NOT EXISTS studio_run_errors(run_id TEXT PRIMARY KEY,error TEXT NOT NULL,updated INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS studio_messages(id TEXT PRIMARY KEY,key TEXT UNIQUE NOT NULL,payload TEXT NOT NULL,payload_hash TEXT NOT NULL,created INTEGER NOT NULL,state TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS studio_actions(key TEXT PRIMARY KEY,payload TEXT NOT NULL,result TEXT NOT NULL);
            CREATE TABLE IF NOT EXISTS studio_proposals(id TEXT PRIMARY KEY,run_id TEXT,job_id TEXT,kind TEXT NOT NULL,body TEXT NOT NULL,state TEXT NOT NULL,created INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS studio_memory(id TEXT PRIMARY KEY,agent_id TEXT NOT NULL,team_id TEXT NOT NULL,job_id TEXT NOT NULL,text TEXT NOT NULL,state TEXT NOT NULL,receipt TEXT,created INTEGER NOT NULL);
            INSERT OR IGNORE INTO studio_migrations(version,applied) VALUES(2,strftime('%s','now'));
            COMMIT;")?;
        let seeded: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM studio_meta WHERE key='seeded')",
            [],
            |r| r.get(0),
        )?;
        if !seeded {
            self.studio_seed()?;
        }
        Ok(())
    }
    pub(crate) fn studio_atomic<T>(&self, operation: impl FnOnce() -> Result<T>) -> Result<T> {
        let transaction = self.db.unchecked_transaction()?;
        let result = operation()?;
        transaction.commit()?;
        Ok(result)
    }
    pub(crate) fn studio_bump(&self) -> Result<()> {
        self.db.execute(
            "UPDATE studio_meta SET value=value+1 WHERE key='revision'",
            [],
        )?;
        Ok(())
    }
    pub(crate) fn studio_entity(&self, kind: &str, id: &str) -> Result<Value> {
        let raw: String = self
            .db
            .query_row(
                "SELECT body FROM studio_entities WHERE kind=?1 AND id=?2",
                params![kind, id],
                |r| r.get(0),
            )
            .with_context(|| format!("unknown {kind} ID: {id}"))?;
        Ok(serde_json::from_str(&raw)?)
    }
    fn studio_entities(&self, kind: &str) -> Result<Vec<Value>> {
        let mut statement = self
            .db
            .prepare("SELECT body FROM studio_entities WHERE kind=?1 ORDER BY id")?;
        let rows = statement
            .query_map([kind], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|raw| Ok(serde_json::from_str(raw)?))
            .collect()
    }
    fn studio_write_entity(
        &self,
        kind: &str,
        mut value: Value,
        source: Option<&str>,
    ) -> Result<Value> {
        let id = text(&value, "id").to_owned();
        let expected = value.get("revision").and_then(Value::as_i64).unwrap_or(0);
        let existing: Option<i64> = self
            .db
            .query_row(
                "SELECT revision FROM studio_entities WHERE kind=?1 AND id=?2",
                params![kind, id],
                |r| r.get(0),
            )
            .optional()?;
        ensure!(
            expected == existing.unwrap_or(0),
            "stale revision: refresh and reconcile your saved draft"
        );
        value["revision"] = json!(expected + 1);
        self.db.execute("INSERT INTO studio_entities(kind,id,revision,body,source,updated) VALUES(?1,?2,?3,?4,?5,?6) ON CONFLICT(kind,id) DO UPDATE SET revision=excluded.revision,body=excluded.body,source=COALESCE(excluded.source,studio_entities.source),updated=excluded.updated", params![kind,id,expected+1,serde_json::to_string(&value)?,source,now()])?;
        Ok(value)
    }
    pub fn studio_save(&self, kind: &str, mut value: Value) -> Result<Value> {
        ensure!(ENTITY_KINDS.contains(&kind), "unsupported entity kind");
        ensure!(value.is_object(), "entity must be an object");
        if text(&value, "id").is_empty() {
            value["id"] = json!(Uuid::new_v4().to_string());
        }
        self.studio_atomic(|| {
            self.studio_validate(kind, &value)?;
            let saved = self.studio_write_entity(kind, value, None)?;
            self.studio_bump()?;
            Ok(saved)
        })
    }
    fn studio_validate(&self, kind: &str, value: &Value) -> Result<()> {
        identifier(text(value, "id"))?;
        ensure!(
            serde_json::to_vec(value)?.len() <= 64000,
            "entity exceeds size limit"
        );
        match kind {
            "agents" => {
                bounded(text(value, "name"), "name", 100, false)?;
                bounded(text(value, "role"), "role", 160, false)?;
                bounded(text(value, "mission"), "mission", 4000, true)?;
                bounded(text(value, "instructions"), "instructions", 12000, true)?;
                ensure!(
                    ["hermes", "openclaw", "codex"].contains(&text(value, "harness")),
                    "unsupported harness"
                );
                bounded(text(value, "character"), "character", 40, false)?;
                bounded(text(value, "accent"), "accent", 40, false)?;
                if let Some(model) = value
                    .get("model_ref")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    let route = self.studio_entity("models", model)?;
                    ensure!(
                        text(&route, "harness") == text(value, "harness"),
                        "model route does not support this harness"
                    );
                }
                if let Some(team) = value
                    .get("team_id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                {
                    self.studio_entity("teams", team)?;
                }
                let granted_tools = strings(value, "tool_ids", 24)?;
                for id in &granted_tools {
                    self.studio_entity("tools", id)?;
                }
                for id in strings(value, "skill_ids", 24)? {
                    let skill = self.studio_entity("skills", &id)?;
                    ensure!(
                        strings(&skill, "tool_ids", 24)?
                            .iter()
                            .all(|required| granted_tools.contains(required)),
                        "skill {id} requires an explicit agent tool grant"
                    );
                }
                context_refs(value)?;
                let mut seen = BTreeSet::from([text(value, "id").to_owned()]);
                let mut parent = value
                    .get("reports_to")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                while !parent.is_empty() && parent != HUMAN {
                    ensure!(
                        seen.insert(parent.clone()),
                        "reporting relationship contains a cycle"
                    );
                    let ancestor = self.studio_entity("agents", &parent)?;
                    parent = text(&ancestor, "reports_to").to_owned();
                }
            }
            "teams" => self.studio_validate_team(value, false)?,
            "skills" => {
                bounded(text(value, "name"), "skill name", 100, false)?;
                bounded(text(value, "description"), "skill description", 2000, true)?;
                bounded(
                    text(value, "instructions"),
                    "skill instructions",
                    10000,
                    false,
                )?;
                for id in strings(value, "tool_ids", 24)? {
                    self.studio_entity("tools", &id)?;
                }
                context_refs(value)?;
            }
            "panels" => {
                self.studio_entity("teams", text(value, "team_id"))?;
                bounded(text(value, "title"), "panel title", 120, false)?;
                ensure!(
                    [
                        "notes",
                        "checklist",
                        "table",
                        "artifacts",
                        "status",
                        "timeline"
                    ]
                    .contains(&text(value, "kind")),
                    "unsupported panel kind"
                );
                ensure!(
                    value.get("data").is_some()
                        && serde_json::to_vec(&value["data"])?.len() <= 16000
                        && depth(&value["data"]) <= 6,
                    "panel data exceeds limits"
                );
            }
            _ => bail!("unsupported entity kind"),
        }
        Ok(())
    }
    fn studio_validate_team(&self, team: &Value, ready_to_run: bool) -> Result<()> {
        bounded(text(team, "name"), "team name", 100, false)?;
        bounded(text(team, "purpose"), "team purpose", 8000, false)?;
        let members = strings(team, "agent_ids", 32)?;
        ensure!(
            !ready_to_run || !members.is_empty(),
            "a runnable team needs at least one agent"
        );
        for id in &members {
            self.studio_entity("agents", id)?;
        }
        let owner = text(team, "owner_id");
        ensure!(
            owner == HUMAN || members.iter().any(|m| m == owner),
            "owner must be the operator or a team member"
        );
        let stages = team
            .get("stages")
            .and_then(Value::as_array)
            .context("stages must be an array")?;
        ensure!(
            stages.len() <= 16 && (!ready_to_run || !stages.is_empty()),
            "runnable team needs 1-16 stages"
        );
        let mut dependencies = BTreeMap::new();
        for stage in stages {
            let id = text(stage, "id");
            identifier(id)?;
            ensure!(!dependencies.contains_key(id), "duplicate stage ID");
            bounded(text(stage, "name"), "stage name", 100, false)?;
            bounded(
                text(stage, "instructions"),
                "stage instructions",
                8000,
                true,
            )?;
            ensure!(
                ["work", "review", "compose", "owner"].contains(&text(stage, "kind")),
                "unsupported stage kind"
            );
            let agent = text(stage, "agent_id");
            ensure!(
                members.iter().any(|m| m == agent)
                    || (agent == HUMAN && text(stage, "kind") == "owner"),
                "stage agent must be a team member or human owner"
            );
            if text(stage, "kind") == "owner" {
                ensure!(agent == owner, "owner stage must use the configured owner");
            }
            ensure!(
                stage
                    .get("requires_approval")
                    .and_then(Value::as_bool)
                    .is_some(),
                "requires_approval must be boolean"
            );
            dependencies.insert(id.to_owned(), strings(stage, "depends_on", 16)?);
        }
        for deps in dependencies.values() {
            ensure!(
                deps.iter().all(|id| dependencies.contains_key(id)),
                "unknown stage dependency"
            );
        }
        let mut settled = BTreeSet::new();
        while settled.len() < dependencies.len() {
            let ready: Vec<_> = dependencies
                .iter()
                .filter(|(id, deps)| {
                    !settled.contains(*id) && deps.iter().all(|d| settled.contains(d))
                })
                .map(|(id, _)| id.clone())
                .collect();
            ensure!(!ready.is_empty(), "workflow contains a cycle");
            settled.extend(ready);
        }
        ensure!(
            stages.iter().filter(|s| text(s, "kind") == "owner").count() <= 1,
            "workflow allows only one final owner stage"
        );
        if ready_to_run {
            let owner_stage = stages
                .iter()
                .find(|s| text(s, "kind") == "owner")
                .context("workflow requires an explicit final owner stage")?;
            let mut ancestors = BTreeSet::new();
            let mut pending = dependencies[text(owner_stage, "id")].clone();
            while let Some(id) = pending.pop() {
                if ancestors.insert(id.clone()) {
                    pending.extend(dependencies[&id].clone());
                }
            }
            ensure!(
                ancestors.len() + 1 == stages.len(),
                "every stage must lead to the final owner"
            );
        }
        Ok(())
    }
    pub fn studio_catalog(&self, payload: &Value) -> Result<Value> {
        let source = text(payload, "source");
        identifier(source)?;
        ensure!(source != "seed", "seed is a reserved catalog source");
        let models = payload
            .get("models")
            .and_then(Value::as_array)
            .context("models must be an array")?;
        let tools = payload
            .get("tools")
            .and_then(Value::as_array)
            .context("tools must be an array")?;
        ensure!(
            tools.is_empty(),
            "catalog publishers cannot create or modify tool capabilities"
        );
        ensure!(
            models.len() <= 512 && tools.len() <= 128,
            "catalog is too large"
        );
        self.studio_atomic(|| {
            let mut observed = BTreeSet::new();
            for model in models {
                let mut value = model.clone();
                let id = text(model, "id");
                identifier(id)?;
                ensure!(observed.insert(id), "duplicate model ID");
                for field in ["label", "model", "provider", "node", "runtime", "harness"] {
                    bounded(text(model, field), field, 240, false)?;
                }
                bounded(text(model, "runtime"), "runtime", 80, false)?;
                ensure!(
                    ["hermes", "openclaw", "codex"].contains(&text(model, "harness")),
                    "unsupported model harness"
                );
                ensure!(
                    ["ready", "listed", "offline", "unavailable"]
                        .contains(&text(model, "availability")),
                    "unsupported availability"
                );
                ensure!(
                    text(model, "runtime") != "improve",
                    "improvement runtime is not an agent route"
                );
                let old: Option<(String, String)> = self
                    .db
                    .query_row(
                        "SELECT source,body FROM studio_entities WHERE kind='models' AND id=?1",
                        [id],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?;
                if let Some((old_source, raw)) = old {
                    ensure!(
                        old_source == source,
                        "catalog source cannot replace another source's model"
                    );
                    let prior: Value = serde_json::from_str(&raw)?;
                    for field in ["model", "provider", "node", "runtime", "harness"] {
                        ensure!(
                            prior[field] == value[field],
                            "model route identity changed; publish a new ID"
                        );
                    }
                    value["revision"] = prior["revision"].clone();
                } else {
                    value["revision"] = json!(0);
                }
                value["source"] = json!(source);
                self.studio_write_entity("models", value, Some(source))?;
            }
            for mut old in self.studio_entities("models")? {
                if text(&old, "source") == source && !observed.contains(text(&old, "id")) {
                    old["availability"] = json!("offline");
                    self.studio_write_entity("models", old, Some(source))?;
                }
            }
            self.studio_bump()?;
            Ok(json!({"recorded":true,"source":source,"models":models.len(),"tools":tools.len()}))
        })
    }
    pub fn studio_snapshot(&self) -> Result<Value> {
        let revision: i64 = self.db.query_row(
            "SELECT value FROM studio_meta WHERE key='revision'",
            [],
            |r| r.get(0),
        )?;
        let mut value = json!({"schema_version":2,"revision":revision,"chat_version":1,"chats":self.chat_summaries()?});
        for kind in ["agents", "teams", "skills", "tools", "models", "panels"] {
            value[kind] = json!(self.studio_entities(kind)?);
        }
        let mut statement = self
            .db
            .prepare("SELECT id FROM studio_runs ORDER BY created DESC,rowid DESC LIMIT 100")?;
        let ids = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        value["runs"] = json!(
            ids.iter()
                .map(|id| self.studio_run_summary(id))
                .collect::<Result<Vec<_>>>()?
        );
        let mut statement=self.db.prepare("SELECT id,payload,payload_hash,created,state FROM studio_messages ORDER BY created DESC,rowid DESC LIMIT 200")?;
        value["messages"]=json!(statement.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"payload":serde_json::from_str::<Value>(&r.get::<_,String>(1)?).unwrap_or_default(),"payload_hash":r.get::<_,String>(2)?,"created":r.get::<_,i64>(3)?,"state":r.get::<_,String>(4)?})))?.collect::<rusqlite::Result<Vec<_>>>()?);
        let mut statement=self.db.prepare("SELECT id,run_id,job_id,kind,body,state,created FROM studio_proposals ORDER BY created DESC LIMIT 100")?;
        value["proposals"]=json!(statement.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"run_id":r.get::<_,Option<String>>(1)?,"job_id":r.get::<_,Option<String>>(2)?,"kind":r.get::<_,String>(3)?,"body":serde_json::from_str::<Value>(&r.get::<_,String>(4)?).unwrap_or_default(),"state":r.get::<_,String>(5)?,"created":r.get::<_,i64>(6)?})))?.collect::<rusqlite::Result<Vec<_>>>()?);
        let mut statement=self.db.prepare("SELECT id,agent_id,team_id,job_id,text,state,receipt,created FROM studio_memory ORDER BY CASE state WHEN 'pending' THEN 0 ELSE 1 END,created ASC,rowid ASC LIMIT 200")?;
        value["memory_notes"]=json!(statement.query_map([],|r|Ok(json!({"id":r.get::<_,String>(0)?,"agent_id":r.get::<_,String>(1)?,"team_id":r.get::<_,String>(2)?,"job_id":r.get::<_,String>(3)?,"text":r.get::<_,String>(4)?,"state":r.get::<_,String>(5)?,"receipt":r.get::<_,Option<String>>(6)?,"created":r.get::<_,i64>(7)?})))?.collect::<rusqlite::Result<Vec<_>>>()?);
        Ok(value)
    }
    fn studio_seed(&self) -> Result<()> {
        self.studio_atomic(|| {
            for tool in [json!({"id":"hybrid.status","name":"Shared task status","description":"Read jobs, devices and receipts through the native harness adapter.","available":true,"reason":"Configured observer API","source":"seed","revision":0}),json!({"id":"video.generate","name":"Video generation","description":"Produce actual video assets with a configured provider.","available":false,"reason":"Connect a video provider before using this capability.","source":"seed","revision":0}),json!({"id":"media.compose","name":"Media composition","description":"Render a final video from approved assets.","available":false,"reason":"A scoped media composition worker is not configured.","source":"seed","revision":0})] { self.studio_write_entity("tools",tool,Some("seed"))?; }
            for (id,name,description) in [("internal.message","Team messages","Deliver bounded internal messages to exact registered run-team recipients with immutable payload receipts."),("ui.panel","Live workspace panels","Update validated text-only panels belonging to this run's team."),("memory.note","Agent memory observations","Queue unverified observations for the scoped, append-only Agent Commons mirror.")] {
                self.studio_write_entity("tools",json!({"id":id,"name":name,"description":description,"available":true,"reason":"Validated result-envelope service capability","source":"seed","revision":0}),Some("seed"))?;
            }
            for (id,name,instructions) in [("evidence-review","Evidence review","Inspect the actual artifact and its requirements. Separate a model claim from verified execution. Return a structured review decision approved or changes_requested with concrete feedback."),("structured-handoff","Structured handoff","Return a concise artifact with title, kind and content. State missing inputs and unresolved issues. Exchange work only through the team's registered recipients and durable run."),("team-design","Team design",TEAM_DESIGN_RULES),("context-curation","Context curation","Prefer explicit relevant source references. Keep shared policy, agent memory and team knowledge separate. Preserve provenance and mark model observations unverified; never write policy or secrets into generated memory.")] {
                self.studio_write_entity("skills",json!({"id":id,"name":name,"description":name,"instructions":instructions,"tool_ids":["hybrid.status"],"context_refs":[format!("skills/{id}/SKILL.md")],"revision":0}),Some("seed"))?;
            }
            let agents=[("core-architect","Atlas","System architect","core-resources","owl","teal","Map the codebase, hardware and harness contracts. Propose measurable extensions with migration, tests and rollback.","team-design"),("role-designer","Pip","Agent resources designer","core-resources","fox","amber","Design each agent's mission, boundaries, responsibilities and model-independent identity.","team-design"),("skill-curator","Rune","Skill curator","core-resources","cat","violet","Select existing usable skills and tools, flag disconnected capabilities, and propose new prompt/context skills with acceptance checks.","context-curation"),("context-librarian","Moss","Context librarian","core-resources","bear","sage","Curate shared, team and role context with explicit bounded references and provenance.","context-curation"),("evaluator-maintainer","Iris","Evaluator and maintainer","core-resources","robot","blue","Review proposed teams and system changes against evidence, permissions, resource limits, tests and rollback. Return explicit review decisions.","evidence-review"),("script-writer","Quill","Script writer","content-studio","rabbit","amber","Turn an approved brief into a clear script and shot plan with source and claim checks.","structured-handoff"),("video-director","Flux","Video director","content-studio","fox","violet","Produce video assets only through a connected generation capability. Keep scripts and generation briefs distinct from rendered media.","structured-handoff"),("content-reviewer","Scout","Content reviewer","content-studio","owl","teal","Review script and media against the brief and return explicit approved or changes_requested feedback.","evidence-review"),("composer","Patch","Composer","content-studio","robot","blue","Assemble reviewed assets with a configured media tool and preserve exact export and provenance receipts.","structured-handoff")];
            for (id,name,role,team,character,accent,mission,skill) in agents {
                let mut refs=vec!["common/mission.md".to_owned(),"common/operating-policy.md".to_owned(),format!("agents/{id}/context.md"),format!("teams/{team}/context.md")];
                if team=="core-resources" { refs.extend(["system/codebase-map.md","system/ui-evolution.md","system/hardware.md","system/improvement-loop.md","system/context-contract.md"].map(str::to_owned)); }
                let tools=match id {"video-director"=>vec!["hybrid.status","internal.message","memory.note","video.generate"],"composer"=>vec!["hybrid.status","internal.message","memory.note","media.compose"],_=>vec!["hybrid.status","internal.message","ui.panel","memory.note"]};
                self.studio_write_entity("agents",json!({"id":id,"name":name,"role":role,"mission":mission,"instructions":mission,"character":character,"accent":accent,"model_ref":null,"harness":"hermes","team_id":team,"reports_to":if id=="core-architect"||team=="content-studio" {HUMAN} else {"core-architect"},"tool_ids":tools,"skill_ids":[skill],"context_refs":refs,"revision":0}),Some("seed"))?;
            }
            for (id,name,purpose,members) in [("core-resources","Agent Resources","Design and maintain agents, teams, skills, context, codebase and adaptive interfaces using verified evidence.",vec!["core-architect","role-designer","skill-curator","context-librarian","evaluator-maintainer"]),("content-studio","Content Studio","Develop a script, create media, review, compose, then deliver to the configured owner.",vec!["script-writer","video-director","content-reviewer","composer"])] {
                let mut stages=Vec::new(); let mut previous:Option<String>=None;
                for member in &members {
                    let agent=self.studio_entity("agents",member)?;
                    let stage=json!({"id":format!("stage-{member}"),"name":agent["role"],"agent_id":member,"kind":if member.contains("reviewer")||member.contains("evaluator") {"review"} else if *member=="composer" {"compose"} else {"work"},"instructions":agent["mission"],"depends_on":previous.iter().collect::<Vec<_>>(),"requires_approval":false});
                    previous=Some(text(&stage,"id").to_owned()); stages.push(stage);
                }
                stages.push(json!({"id":"owner","name":"Owner acceptance","agent_id":HUMAN,"kind":"owner","instructions":"Inspect the full output and accept it or request concrete rework.","depends_on":previous.iter().collect::<Vec<_>>(),"requires_approval":true}));
                self.studio_write_entity("teams",json!({"id":id,"name":name,"purpose":purpose,"owner_id":HUMAN,"agent_ids":members,"stages":stages,"revision":0}),Some("seed"))?;
            }
            self.db.execute("INSERT INTO studio_meta(key,value) VALUES('seeded',1)",[])?;
            self.studio_bump()?;
            Ok(())
        })
    }
}

impl Store {
    pub fn studio_start_run(&self, payload: &Value) -> Result<Value> {
        let result = self.studio_atomic(|| self.studio_create_run(payload, None))?;
        self.studio_reconcile()?;
        self.studio_run(text(&result, "id"))
    }
    fn studio_create_run(&self, payload: &Value, parent: Option<&str>) -> Result<Value> {
        let key = text(payload, "key");
        bounded(key, "run key", 160, false)?;
        let team_id = text(payload, "team_id");
        let brief = text(payload, "brief");
        bounded(brief, "brief", 8000, false)?;
        let request = json!({"key":key,"team_id":team_id,"brief":brief});
        let prior: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT id,request FROM studio_runs WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((id, raw)) = prior {
            ensure!(
                serde_json::from_str::<Value>(&raw)? == request,
                "run key already binds different content"
            );
            return self.studio_run(&id);
        }
        let team = self.studio_entity("teams", team_id)?;
        self.studio_validate_team(&team, true)?;
        let mut agents = BTreeMap::new();
        let mut models = BTreeMap::new();
        let mut skills = BTreeMap::new();
        for agent_id in strings(&team, "agent_ids", 32)? {
            let agent = self.studio_entity("agents", &agent_id)?;
            let model_id = text(&agent, "model_ref");
            ensure!(
                !model_id.is_empty(),
                "Choose a model for {} before starting the team",
                text(&agent, "name")
            );
            let model = self.studio_entity("models", model_id)?;
            ensure!(
                ["ready", "listed"].contains(&text(&model, "availability")),
                "Model for {} is unavailable: {}",
                text(&agent, "name"),
                text(&model, "notes")
            );
            ensure!(
                text(&agent, "harness") == text(&model, "harness"),
                "Agent/model harness mismatch"
            );
            models.insert(model_id.to_owned(), model);
            for skill_id in strings(&agent, "skill_ids", 24)? {
                skills.insert(skill_id.clone(), self.studio_entity("skills", &skill_id)?);
            }
            agents.insert(agent_id, agent);
        }
        let id = Uuid::new_v4().to_string();
        let design_tools = if team_id == "core-resources" {
            bounded_rows(
                self.studio_entities("tools")?
                    .iter()
                    .map(|tool| json!({"id":tool["id"],"available":tool["available"]})),
                1500,
            )
        } else {
            vec![]
        };
        let snapshot = json!({"team":team,"agents":agents,"models":models,"skills":skills,"design_tools":design_tools});
        self.db.execute("INSERT INTO studio_runs(id,key,request,snapshot,state,revision,created,updated,parent_run) VALUES(?1,?2,?3,?4,'pending',1,?5,?5,?6)",params![id,key,serde_json::to_string(&request)?,serde_json::to_string(&snapshot)?,now(),parent])?;
        for stage in snapshot["team"]["stages"].as_array().unwrap() {
            let mut step = stage.clone();
            step["stage"] = stage.clone();
            step["state"] = json!("pending");
            step["job_id"] = Value::Null;
            step["attempt"] = json!(0);
            step["output"] = json!("");
            step["artifacts"] = json!([]);
            step["error"] = Value::Null;
            step["feedback"] = json!("");
            step["history"] = json!([]);
            let agent_id = text(stage, "agent_id");
            if agent_id != HUMAN {
                let agent = &snapshot["agents"][agent_id];
                let model = &snapshot["models"][text(agent, "model_ref")];
                let skill_values: Vec<Value> = strings(agent, "skill_ids", 24)?
                    .iter()
                    .map(|id| snapshot["skills"][id].clone())
                    .collect();
                let tool_ids = strings(agent, "tool_ids", 24)?;
                for skill in &skill_values {
                    ensure!(
                        strings(skill, "tool_ids", 24)?
                            .iter()
                            .all(|required| tool_ids.contains(required)),
                        "skill {} requires an explicit agent tool grant",
                        text(skill, "id")
                    );
                }
                step["execution"] = json!({"schema_version":1,"agent_id":agent_id,"agent_name":agent["name"],"team_id":team_id,"run_id":id,"stage_id":stage["id"],"provider":model["provider"],"model":model["model"],"harness":model["harness"],"model_ref":agent["model_ref"],"instructions":agent["instructions"],"context_refs":agent["context_refs"],"tools":tool_ids,"skills":skill_values});
                step["route"] = model.clone();
                step["agent_name"] = agent["name"].clone();
            } else {
                step["agent_name"] = json!("Operator");
            }
            self.studio_write_step(&id, &step)?;
        }
        self.studio_bump()?;
        self.studio_run(&id)
    }
    fn studio_write_step(&self, run_id: &str, step: &Value) -> Result<()> {
        self.db.execute("INSERT INTO studio_steps(run_id,id,body) VALUES(?1,?2,?3) ON CONFLICT(run_id,id) DO UPDATE SET body=excluded.body",params![run_id,text(step,"id"),serde_json::to_string(step)?])?;
        Ok(())
    }
    fn studio_steps(&self, run_id: &str) -> Result<Vec<Value>> {
        let mut statement = self
            .db
            .prepare("SELECT body FROM studio_steps WHERE run_id=?1 ORDER BY rowid")?;
        let rows = statement
            .query_map([run_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter()
            .map(|raw| Ok(serde_json::from_str(raw)?))
            .collect()
    }
    pub fn studio_run(&self, id: &str) -> Result<Value> {
        let mut result=self.db.query_row("SELECT id,key,request,snapshot,state,revision,created,updated,parent_run FROM studio_runs WHERE id=?1",[id],|r|Ok(json!({"id":r.get::<_,String>(0)?,"key":r.get::<_,String>(1)?,"request":serde_json::from_str::<Value>(&r.get::<_,String>(2)?).unwrap_or_default(),"snapshot":serde_json::from_str::<Value>(&r.get::<_,String>(3)?).unwrap_or_default(),"state":r.get::<_,String>(4)?,"revision":r.get::<_,i64>(5)?,"created":r.get::<_,i64>(6)?,"updated":r.get::<_,i64>(7)?,"parent_run":r.get::<_,Option<String>>(8)?}))).context("unknown run")?;
        result["team_id"] = result["request"]["team_id"].clone();
        result["team_name"] = result["snapshot"]["team"]["name"].clone();
        result["brief"] = result["request"]["brief"].clone();
        result["steps"] = json!(self.studio_steps(id)?);
        let error: Option<String> = self
            .db
            .query_row(
                "SELECT error FROM studio_run_errors WHERE run_id=?1",
                [id],
                |row| row.get(0),
            )
            .optional()?;
        result["error"] = json!(error);
        Ok(result)
    }
    fn studio_run_summary(&self, id: &str) -> Result<Value> {
        let mut run = self.studio_run(id)?;
        run.as_object_mut().unwrap().remove("snapshot");
        run.as_object_mut().unwrap().remove("request");
        for step in run["steps"].as_array_mut().unwrap() {
            let output = text(step, "output");
            let truncated = output.len() > 2000;
            step["output"] = json!(truncate(output, 2000));
            step["output_is_excerpt"] = json!(truncated);
            for key in ["execution", "route", "history", "artifacts", "stage"] {
                step.as_object_mut().unwrap().remove(key);
            }
        }
        run["details_url"] = json!(format!("/api/studio/runs/{id}"));
        Ok(run)
    }
    fn studio_update_run_state(&self, id: &str, state: &str) -> Result<()> {
        self.db.execute(
            "UPDATE studio_runs SET state=?2,revision=revision+1,updated=?3 WHERE id=?1",
            params![id, state, now()],
        )?;
        self.studio_bump()
    }
    pub fn studio_reconcile(&self) -> Result<()> {
        self.expire(now())?;
        // A damaged conversation cannot prevent unrelated workflow reconciliation.
        let chat_result = self.chat_reconcile();
        let mut statement=self.db.prepare("SELECT id FROM studio_runs WHERE state NOT IN ('completed','cancelled') ORDER BY created,rowid")?;
        let ids = statement
            .query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        drop(statement);
        let mut persistence_errors = Vec::new();
        if let Err(error) = chat_result {
            persistence_errors.push(format!("conversations: {error}"));
        }
        for id in ids {
            let result = self.studio_atomic(|| {
                self.studio_reconcile_run(&id)?;
                if self
                    .db
                    .execute("DELETE FROM studio_run_errors WHERE run_id=?1", [&id])?
                    > 0
                {
                    self.studio_bump()?;
                }
                Ok(())
            });
            if let Err(error) = result {
                let detail = truncate(
                    &format!(
                        "Reconciliation blocked: {error}. Inspect this run; independent runs continue."
                    ),
                    1800,
                );
                let recorded = self.studio_atomic(|| {
                    let prior: Option<String> = self.db.query_row("SELECT error FROM studio_run_errors WHERE run_id=?1",[&id],|row|row.get(0)).optional()?;
                    if prior.as_deref() != Some(&detail) {
                        self.db.execute("INSERT INTO studio_run_errors(run_id,error,updated) VALUES(?1,?2,?3) ON CONFLICT(run_id) DO UPDATE SET error=excluded.error,updated=excluded.updated",params![id,detail,now()])?;
                        self.studio_update_run_state(&id,"blocked")?;
                    }
                    Ok(())
                });
                if let Err(error) = recorded {
                    persistence_errors.push(format!("{id}: {error}"));
                }
            }
        }
        ensure!(
            persistence_errors.is_empty(),
            "could not persist run errors: {}",
            persistence_errors.join("; ")
        );
        Ok(())
    }
    fn studio_reconcile_run(&self, id: &str) -> Result<()> {
        let run = self.studio_run(id)?;
        let mut steps = self.studio_steps(id)?;
        let mut changed = false;
        for step in &mut steps {
            if let Some(job_id) = step
                .get("job_id")
                .and_then(Value::as_str)
                .map(str::to_owned)
            {
                if text(step, "processed_job") == job_id {
                    continue;
                }
                let job = self.get(&job_id)?;
                match job.state.as_str() {
                    "completed" => {
                        let visible =
                            truncate(&visible_output(job.output.as_deref().unwrap_or("")), 64000);
                        step["output"] = json!(visible);
                        step["processed_job"] = json!(job_id);
                        let envelope = structured(&visible);
                        // A malformed or conflicting directive cannot partially deliver messages
                        // or publish panels. Keep the raw artifact available for human review.
                        step["artifacts"] = json!([{"title":step["name"],"kind":"text","content":visible,"source_job":job_id}]);
                        self.db.execute_batch("SAVEPOINT studio_output")?;
                        let applied =
                            self.studio_apply_output(&run, step, &job_id, envelope.as_ref());
                        if applied.is_err() {
                            self.db.execute_batch("ROLLBACK TO studio_output")?;
                        }
                        self.db.execute_batch("RELEASE studio_output")?;
                        match applied {
                            Ok(()) => {
                                let review = matches!(text(step, "kind"), "review" | "owner");
                                let decision = envelope
                                    .as_ref()
                                    .map(|v| text(&v["review"], "decision"))
                                    .unwrap_or("");
                                let state = if review && decision == "changes_requested" {
                                    "changes_requested"
                                } else if step["requires_approval"] == true
                                    || (review && decision != "approved")
                                {
                                    "awaiting_review"
                                } else {
                                    "completed"
                                };
                                step["state"] = json!(state);
                                if review && decision == "changes_requested" {
                                    step["feedback"] =
                                        envelope.as_ref().unwrap()["review"]["feedback"].clone();
                                }
                            }
                            Err(error) => {
                                step["state"] = json!("awaiting_review");
                                step["error"] =
                                    json!(format!("Result directives were not applied: {error}"));
                            }
                        }
                        changed = true;
                    }
                    "failed" | "cancelled" | "needs_review" => {
                        step["state"] = json!(job.state);
                        step["error"] = json!(job.error);
                        step["processed_job"] = json!(job_id);
                        changed = true;
                    }
                    state => {
                        if text(step, "state") != state {
                            step["state"] = json!(state);
                            changed = true;
                        }
                    }
                }
            }
        }
        // Only accepted predecessor stages can release dependent work.
        let accepted: BTreeSet<String> = steps
            .iter()
            .filter(|s| text(s, "state") == "completed")
            .map(|s| text(s, "id").to_owned())
            .collect();
        for index in 0..steps.len() {
            if !matches!(text(&steps[index], "state"), "pending" | "blocked") {
                continue;
            }
            let dependencies = strings(&steps[index], "depends_on", 16)?;
            if !dependencies.iter().all(|d| accepted.contains(d)) {
                continue;
            }
            if text(&steps[index], "agent_id") == HUMAN {
                steps[index]["state"] = json!("awaiting_owner");
                changed = true;
                continue;
            }
            let route = steps[index]["route"].clone();
            let current = self.studio_entity("models", text(&route, "id"))?;
            let mut unavailable = if ["ready", "listed"].contains(&text(&current, "availability")) {
                None
            } else {
                Some(format!(
                    "Selected model route is {}",
                    text(&current, "availability")
                ))
            };
            for tool_id in strings(&steps[index]["execution"], "tools", 48)? {
                let tool = self.studio_entity("tools", &tool_id)?;
                if tool["available"] != true {
                    unavailable = Some(format!(
                        "{}: {}",
                        text(&tool, "name"),
                        text(&tool, "reason")
                    ));
                    break;
                }
            }
            if let Some(reason) = unavailable {
                if text(&steps[index], "state") != "blocked"
                    || text(&steps[index], "error") != reason
                {
                    steps[index]["state"] = json!("blocked");
                    steps[index]["error"] = json!(reason);
                    changed = true;
                }
                continue;
            }
            let mut prompt = format!(
                "Team: {}\nBrief: {}\n\nYour stage: {}\n{}\n\n",
                text(&run, "team_name"),
                text(&run, "brief"),
                text(&steps[index], "name"),
                text(&steps[index], "instructions")
            );
            if !text(&steps[index], "feedback").is_empty() {
                prompt.push_str(&format!(
                    "Requested rework: {}\n\n",
                    text(&steps[index], "feedback")
                ));
            }
            for predecessor in steps
                .iter()
                .filter(|s| dependencies.iter().any(|id| id == text(s, "id")))
            {
                prompt.push_str(&format!(
                    "Input from {} (job {}):\n{}\n\n",
                    text(predecessor, "name"),
                    text(predecessor, "job_id"),
                    truncate(
                        text(predecessor, "output"),
                        if text(&run, "team_id") == "core-resources" {
                            10000
                        } else {
                            4000
                        }
                    )
                ));
            }
            for message in self.studio_messages_for_run(id)? {
                if text(&message, "to_agent_id") == text(&steps[index], "agent_id") {
                    prompt.push_str(&format!(
                        "Verified internal message from {}:\n{}\n\n",
                        text(&message, "from_agent_id"),
                        truncate(text(&message, "text"), 2000)
                    ));
                }
            }
            let guidance = design_guidance(&run);
            prompt = truncate(&prompt, 26000usize.saturating_sub(guidance.len()));
            prompt.push_str(&guidance);
            prompt.push_str("\nReturn useful work, never claim an unavailable media tool produced an asset. Optional structured result: {\"summary\":\"...\",\"artifact\":{\"title\":\"...\",\"kind\":\"text\",\"content\":\"...\"},\"review\":{\"decision\":\"approved or changes_requested\",\"feedback\":\"...\"},\"messages\":[{\"to_agent_id\":\"exact team member ID\",\"text\":\"full message\"}],\"panels\":[{\"id\":\"stable ID\",\"title\":\"...\",\"kind\":\"notes\",\"data\":{\"text\":\"...\"}}],\"memory_notes\":[{\"text\":\"unverified observation\"}]}. Only use enabled capabilities; no recursive delegation. Review/owner stages must return an explicit structured review decision. Messages go only to exact registered team members and bind the entire immutable content.\n");
            let step = &mut steps[index];
            let stage_hash = format!("{:x}", Sha256::digest(text(step, "id").as_bytes()));
            let spec = JobSpec {
                key: format!(
                    "studio:{id}:{stage_hash}:{}",
                    step["attempt"].as_u64().unwrap_or(0)
                ),
                title: truncate(
                    &format!("{} / {}", text(&run, "team_name"), text(step, "name")),
                    140,
                ),
                prompt,
                runtime: text(&route, "runtime").to_owned(),
                node: Some(text(&route, "node").to_owned()),
                execution: Some(step["execution"].clone()),
            };
            let job = self.submit(spec)?;
            step["job_id"] = json!(job.id);
            step["state"] = json!("queued");
            step["error"] = Value::Null;
            changed = true;
        }
        let state = if steps.iter().all(|s| text(s, "state") == "completed") {
            "completed"
        } else if steps.iter().any(|s| text(s, "state") == "needs_review") {
            "needs_review"
        } else if steps
            .iter()
            .any(|s| text(s, "state") == "changes_requested")
        {
            "changes_requested"
        } else if steps.iter().any(|s| text(s, "state") == "awaiting_owner") {
            "awaiting_owner"
        } else if steps.iter().any(|s| text(s, "state") == "awaiting_review") {
            "awaiting_review"
        } else if steps
            .iter()
            .any(|s| matches!(text(s, "state"), "failed" | "cancelled" | "blocked"))
        {
            "blocked"
        } else {
            "running"
        };
        if changed || text(&run, "state") != state {
            for step in &steps {
                self.studio_write_step(id, step)?;
            }
            self.studio_update_run_state(id, state)?;
        }
        Ok(())
    }
    fn studio_validate_message(&self, payload: &Value, scope: Option<&Value>) -> Result<Value> {
        bounded(text(payload, "key"), "message key", 200, false)?;
        let from = text(payload, "from_agent_id");
        let to = text(payload, "to_agent_id");
        if from != HUMAN {
            self.studio_entity("agents", from)?;
        }
        self.studio_entity("agents", to)?;
        bounded(text(payload, "text"), "message text", 8000, false)?;
        let run_id = payload
            .get("run_id")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        if let Some(scope) = scope {
            let members = strings(&scope["snapshot"]["team"], "agent_ids", 32)?;
            ensure!(
                members.iter().any(|id| id == from) && members.iter().any(|id| id == to),
                "worker message recipient must belong to the same run team"
            );
            ensure!(
                run_id == Some(text(scope, "id")),
                "worker message run mismatch"
            );
        } else if let Some(id) = run_id {
            self.studio_run(id)?;
        }
        // This canonical, complete object is the immutable payload used for verification and delivery.
        Ok(
            json!({"key":payload["key"],"from_agent_id":from,"to_agent_id":to,"run_id":run_id,"text":payload["text"]}),
        )
    }
    fn studio_deliver_message(&self, payload: Value) -> Result<Value> {
        let serialized = serde_json::to_string(&payload)?;
        let hash = format!("{:x}", Sha256::digest(serialized.as_bytes()));
        let key = text(&payload, "key");
        let prior: Option<(String, String, String)> = self
            .db
            .query_row(
                "SELECT id,payload,payload_hash FROM studio_messages WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .optional()?;
        if let Some((id, old, old_hash)) = prior {
            ensure!(
                serialized == old && hash == old_hash,
                "message key already binds different recipient or content"
            );
            return Ok(json!({"id":id,"payload":payload,"payload_hash":hash,"state":"delivered"}));
        }
        let id = Uuid::new_v4().to_string();
        self.db.execute("INSERT INTO studio_messages(id,key,payload,payload_hash,created,state) VALUES(?1,?2,?3,?4,?5,'delivered')",params![id,key,serialized,hash,now()])?;
        let readback: (String, String) = self.db.query_row(
            "SELECT payload,payload_hash FROM studio_messages WHERE id=?1",
            [&id],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        ensure!(
            readback == (serialized, hash.clone()),
            "message delivery receipt does not match verified payload"
        );
        Ok(json!({"id":id,"payload":payload,"payload_hash":hash,"state":"delivered"}))
    }
    pub fn studio_message(&self, payload: &Value) -> Result<Value> {
        self.studio_atomic(|| {
            let verified = self.studio_validate_message(payload, None)?;
            let receipt = self.studio_deliver_message(verified)?;
            self.studio_bump()?;
            Ok(receipt)
        })
    }
    fn studio_messages_for_run(&self, run_id: &str) -> Result<Vec<Value>> {
        let mut statement=self.db.prepare("SELECT payload FROM studio_messages WHERE json_extract(payload,'$.run_id')=?1 ORDER BY created,rowid LIMIT 128")?;
        let rows = statement
            .query_map([run_id], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        rows.iter().map(|s| Ok(serde_json::from_str(s)?)).collect()
    }
    fn studio_apply_output(
        &self,
        run: &Value,
        step: &mut Value,
        job_id: &str,
        envelope: Option<&Value>,
    ) -> Result<()> {
        let fallback = json!({"title":step["name"],"kind":"text","content":step["output"],"source_job":job_id});
        let Some(envelope) = envelope else {
            step["artifacts"] = json!([fallback]);
            return Ok(());
        };
        let capabilities = strings(&step["execution"], "tools", 48)?;
        let granted = |name: &str| capabilities.iter().any(|id| id == name);
        let list = |key: &str| -> Result<Vec<Value>> {
            match envelope.get(key) {
                None => Ok(vec![]),
                Some(Value::Array(a)) if a.len() <= 4 => Ok(a.clone()),
                _ => bail!("{key} must contain at most four entries"),
            }
        };
        let mut messages = Vec::new();
        for (index, message) in list("messages")?.into_iter().enumerate() {
            ensure!(
                granted("internal.message"),
                "agent does not have internal.message capability"
            );
            let payload = json!({"key":format!("job:{job_id}:message:{index}"),"from_agent_id":step["agent_id"],"to_agent_id":message["to_agent_id"],"run_id":run["id"],"text":message["text"]});
            messages.push(self.studio_validate_message(&payload, Some(run))?);
        }
        let mut panels = Vec::new();
        for (index, mut panel) in list("panels")?.into_iter().enumerate() {
            ensure!(
                granted("ui.panel"),
                "agent does not have ui.panel capability"
            );
            ensure!(panel.is_object(), "panel must be an object");
            if let Some(team) = panel.get("team_id").and_then(Value::as_str) {
                ensure!(
                    team == text(run, "team_id"),
                    "panel cannot target another team"
                );
            }
            if text(&panel, "id").is_empty() {
                panel["id"] = json!(format!("panel-{job_id}-{index}"));
            }
            let old = self.studio_entity("panels", text(&panel, "id")).ok();
            if let Some(old) = &old {
                ensure!(
                    text(old, "team_id") == text(run, "team_id"),
                    "panel ID belongs to another team"
                );
            }
            panel["team_id"] = run["team_id"].clone();
            panel["source_job"] = json!(job_id);
            panel["revision"] = old.map(|v| v["revision"].clone()).unwrap_or(json!(0));
            self.studio_validate("panels", &panel)?;
            panels.push(panel);
        }
        let memories = list("memory_notes")?;
        for note in &memories {
            ensure!(
                granted("memory.note"),
                "agent does not have memory.note capability"
            );
            bounded(text(note, "text"), "memory note", 4000, false)?;
        }
        let artifact = if let Some(value) = envelope.get("artifact") {
            ensure!(value.is_object(), "artifact must be an object");
            bounded(text(value, "title"), "artifact title", 160, false)?;
            bounded(text(value, "kind"), "artifact kind", 40, false)?;
            bounded(text(value, "content"), "artifact content", 64000, false)?;
            let mut artifact = value.clone();
            artifact["source_job"] = json!(job_id);
            artifact
        } else {
            fallback
        };
        if let Some(review) = envelope.get("review") {
            ensure!(
                ["approved", "changes_requested"].contains(&text(review, "decision")),
                "review decision must be explicit"
            );
            bounded(text(review, "feedback"), "review feedback", 8000, true)?;
        }
        if let Some(blueprint) = envelope.get("team_blueprint") {
            ensure!(
                blueprint.is_object() && serde_json::to_vec(blueprint)?.len() <= 64000,
                "blueprint is too large or invalid"
            );
        }
        // No side effects above this line: validate the complete result before any delivery.
        for message in messages {
            self.studio_deliver_message(message)?;
        }
        for panel in panels {
            self.studio_write_entity("panels", panel, None)?;
        }
        for (index, note) in memories.iter().enumerate() {
            self.db.execute("INSERT OR IGNORE INTO studio_memory(id,agent_id,team_id,job_id,text,state,created) VALUES(?1,?2,?3,?4,?5,'pending',?6)",params![format!("{job_id}-{index}"),text(step,"agent_id"),text(run,"team_id"),job_id,text(note,"text"),now()])?;
        }
        if let Some(blueprint) = envelope.get("team_blueprint") {
            self.db.execute("INSERT OR IGNORE INTO studio_proposals(id,run_id,job_id,kind,body,state,created) VALUES(?1,?2,?3,'team_blueprint',?4,'review_required',?5)",params![format!("blueprint-{job_id}"),text(run,"id"),job_id,serde_json::to_string(blueprint)?,now()])?;
        }
        step["artifacts"] = json!([artifact]);
        Ok(())
    }
    pub fn studio_memory_ack(&self, id: &str, payload: &Value) -> Result<Value> {
        let path = text(payload, "path");
        bounded(path, "memory path", 400, false)?;
        let hash = text(payload, "sha256");
        ensure!(
            hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
            "invalid memory receipt hash"
        );
        let canonical = json!({"path":path,"sha256":hash});
        let serialized = serde_json::to_string(&canonical)?;
        self.studio_atomic(|| {
            let (state, prior): (String, Option<String>) = self.db.query_row(
                "SELECT state,receipt FROM studio_memory WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?;
            if state == "mirrored" {
                ensure!(
                    prior.as_deref() == Some(&serialized),
                    "memory already bound to another receipt"
                );
            } else {
                self.db.execute(
                    "UPDATE studio_memory SET state='mirrored',receipt=?2 WHERE id=?1",
                    params![id, serialized],
                )?;
                self.studio_bump()?;
            }
            Ok(json!({"id":id,"state":"mirrored","receipt":canonical}))
        })
    }
    fn studio_action_prior(&self, key: &str, payload: &Value) -> Result<Option<Value>> {
        bounded(key, "action key", 200, false)?;
        let row: Option<(String, String)> = self
            .db
            .query_row(
                "SELECT payload,result FROM studio_actions WHERE key=?1",
                [key],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        if let Some((request, result)) = row {
            ensure!(
                serde_json::from_str::<Value>(&request)? == *payload,
                "action key already binds a different decision"
            );
            return Ok(Some(serde_json::from_str(&result)?));
        }
        Ok(None)
    }
    fn studio_record_action(&self, key: &str, payload: &Value, result: &Value) -> Result<()> {
        self.db.execute(
            "INSERT INTO studio_actions(key,payload,result) VALUES(?1,?2,?3)",
            params![
                key,
                serde_json::to_string(payload)?,
                serde_json::to_string(result)?
            ],
        )?;
        Ok(())
    }
    pub fn studio_apply_proposal(&self, id: &str, payload: &Value) -> Result<Value> {
        let key = text(payload, "key");
        let (kind, raw, state): (String, String, String) = self
            .db
            .query_row(
                "SELECT kind,body,state FROM studio_proposals WHERE id=?1",
                [id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )
            .context("unknown proposal")?;
        let hash = format!("{:x}", Sha256::digest(raw.as_bytes()));
        let immutable = json!({"operation":"apply_blueprint","proposal_id":id,"sha256":hash});
        if let Some(result) = self.studio_action_prior(key, &immutable)? {
            return Ok(result);
        }
        ensure!(
            kind == "team_blueprint" && state == "review_required",
            "proposal is not awaiting application"
        );
        let body: Value = serde_json::from_str(&raw)?;
        let agents = body["agents"]
            .as_array()
            .context("blueprint needs complete agents array")?;
        ensure!(
            !agents.is_empty() && agents.len() <= 32,
            "blueprint needs 1-32 agents"
        );
        let skills = match body.get("skills") {
            None => vec![],
            Some(Value::Array(values)) if values.len() <= 24 => values.clone(),
            _ => bail!("blueprint skills must contain at most 24 definitions"),
        };
        let team = &body["team"];
        ensure!(team.is_object(), "blueprint needs a complete team");
        let team_id = text(team, "id");
        let members = strings(team, "agent_ids", 32)?;
        let entities = skills
            .iter()
            .map(|v| ("skills", v))
            .chain(agents.iter().map(|v| ("agents", v)))
            .chain(std::iter::once(("teams", team)))
            .collect::<Vec<_>>();
        let mut ids = BTreeSet::new();
        for (kind, value) in &entities {
            ensure!(value.is_object(), "blueprint definitions must be objects");
            identifier(text(value, "id"))?;
            ensure!(
                ids.insert((*kind, text(value, "id"))),
                "duplicate blueprint entity ID"
            );
            ensure!(
                value.get("revision").is_none_or(|v| v.as_i64() == Some(0)),
                "blueprints create revision-zero entities only"
            );
            ensure!(
                self.studio_entity(kind, text(value, "id")).is_err(),
                "blueprint ID already exists: {}",
                text(value, "id")
            );
        }
        for agent in agents {
            ensure!(
                text(agent, "team_id") == team_id && members.iter().any(|m| m == text(agent, "id")),
                "blueprint agents must belong to its exact team"
            );
        }
        self.studio_atomic(|| {
            // Create-only rows permit mutual references during validation. Any invalid
            // role, tool, reporting edge or workflow rolls back the entire application.
            for (kind, value) in &entities {
                self.studio_write_entity(kind, (*value).clone(), None)?;
            }
            for (kind, value) in &entities {
                self.studio_validate(kind, value)?;
            }
            self.studio_validate_team(team, true)?;
            self.db.execute("UPDATE studio_proposals SET state='applied' WHERE id=?1", [id])?;
            let result = json!({"proposal_id":id,"state":"applied","team_id":team_id,"agent_ids":agents.iter().map(|v|text(v,"id")).collect::<Vec<_>>(),"skill_ids":skills.iter().map(|v|text(v,"id")).collect::<Vec<_>>(),"body_sha256":hash});
            self.studio_record_action(key, &immutable, &result)?;
            self.studio_bump()?;
            Ok(result)
        })
    }
    pub fn studio_decision(&self, run_id: &str, payload: &Value) -> Result<Value> {
        ensure!(payload.is_object(), "decision must be an object");
        bounded(text(payload, "feedback"), "decision feedback", 8000, true)?;
        let key = text(payload, "key");
        let mut immutable = payload.clone();
        immutable["run_id"] = json!(run_id);
        immutable["operation"] = json!("decision");
        if let Some(prior) = self.studio_action_prior(key, &immutable)? {
            return Ok(prior);
        }
        self.studio_atomic(|| {
            let run=self.studio_run(run_id)?;ensure!(text(&run,"state")!="cancelled","run is cancelled");
            let expected=payload["expected_revision"].as_i64().context("expected_revision from the full displayed run is required")?;
            ensure!(run["revision"].as_i64()==Some(expected),"stale run revision: refresh the full run and review the current work before deciding");
            let mut steps=self.studio_steps(run_id)?;
            let decision=text(payload,"decision");
            if decision=="cancel" {
                ensure!(text(&run,"state")!="completed","accepted runs cannot be cancelled; request explicit rework instead");
                for step in &mut steps {
                    if let Some(id)=step.get("job_id").and_then(Value::as_str) && matches!(self.get(id)?.state.as_str(),"queued"|"running") {self.cancel(id)?;}
                    if text(step,"state")!="completed" {step["state"]=json!("cancelled");}
                }
            } else {
                let stage_id=text(payload,"stage_id");let index=steps.iter().position(|s|text(s,"id")==stage_id).context("unknown stage")?;
                match decision {
                    "approve"=>{
                        ensure!(matches!(text(&steps[index],"state"),"awaiting_review"|"awaiting_owner"|"changes_requested"),"stage is not waiting for a decision");
                        let discarded = !steps[index]["error"].is_null();
                        if discarded {
                            steps[index]["discarded_directives"]=json!({"job_id":steps[index]["job_id"],"reason":steps[index]["error"],"by":HUMAN,"time":now(),"outcome":"Artifact accepted; rejected directives remain discarded and are not replayed."});
                        }
                        steps[index]["error"]=Value::Null;
                        steps[index]["state"]=json!("completed");steps[index]["decision"]=json!({"by":HUMAN,"decision":"approved","feedback":payload["feedback"],"discarded_directives":discarded,"time":now()});
                    }
                    "request_changes"=>{
                        let feedback=text(payload,"feedback");bounded(feedback,"rework feedback",8000,false)?;
                        ensure!(!matches!(text(&steps[index],"state"),"pending"|"queued"|"running"),"inspect or cancel in-flight work before rework");
                        let target=rework_target(&steps,index,text(payload,"target_stage_id"))?;
                        let producer=steps.iter().find(|s|text(s,"id")==target).unwrap();
                        ensure!(!matches!(text(producer,"state"),"queued"|"running"),"inspect or cancel in-flight producing work before rework");
                        let mut affected=BTreeSet::from([target.clone()]);
                        loop {let next:Vec<_>=steps.iter().filter(|s|strings(s,"depends_on",16).unwrap_or_default().iter().any(|id|affected.contains(id))).map(|s|text(s,"id").to_owned()).collect();let before=affected.len();affected.extend(next);if affected.len()==before{break;}}
                        for step in &mut steps {
                            if !affected.contains(text(step,"id")) {continue;}
                            let had_job=step.get("job_id").and_then(Value::as_str).is_some();
                            let ran_job=step.get("job_id").and_then(Value::as_str).map(|id|self.get(id).map(|job|job.worker.is_some())).transpose()?.unwrap_or(false);
                            if let Some(id)=step.get("job_id").and_then(Value::as_str) && matches!(self.get(id)?.state.as_str(),"queued"|"running") {self.cancel(id)?;}
                            let attempt=step["attempt"].as_u64().unwrap_or(0);
                            let rework_count=step["rework_count"].as_u64().unwrap_or(attempt);
                            if ran_job {ensure!(rework_count<3,"maximum rework attempts reached; inspect the run before starting another");}
                            if had_job || text(step,"state")=="completed" {
                                let prior=json!({"attempt":attempt,"job_id":step["job_id"],"state":step["state"],"output":step["output"],"error":step["error"],"artifacts":step["artifacts"],"decision":step["decision"],"discarded_directives":step["discarded_directives"]});
                                step["history"].as_array_mut().unwrap().push(prior);
                            }
                            step["attempt"]=json!(attempt+u64::from(had_job));step["job_id"]=Value::Null;step["processed_job"]=Value::Null;step["state"]=json!("pending");step["output"]=json!("");step["artifacts"]=json!([]);step["error"]=Value::Null;step["feedback"]=json!(feedback);step["decision"]=Value::Null;step["discarded_directives"]=Value::Null;
                            step["rework_count"]=json!(rework_count+u64::from(ran_job));
                            step["rework"]=json!({"by":HUMAN,"requested_stage_id":stage_id,"target_stage_id":target,"feedback":feedback,"time":now()});
                        }
                    }
                    _=>bail!("unsupported decision"),
                }
            }
            for step in &steps {self.studio_write_step(run_id,step)?;}
            self.studio_update_run_state(run_id,if decision=="cancel" {"cancelled"} else {"pending"})?;
            if decision!="cancel" {self.studio_reconcile_run(run_id)?;}
            let result=self.studio_run(run_id)?;self.studio_record_action(key,&immutable,&result)?;Ok(result)
        })
    }
    pub fn studio_handoff(&self, run_id: &str, payload: &Value) -> Result<Value> {
        let key = text(payload, "key");
        let immutable = json!({"operation":"handoff","run_id":run_id,"key":key,"target_team_id":payload["target_team_id"],"brief":payload["brief"]});
        if let Some(prior) = self.studio_action_prior(key, &immutable)? {
            return Ok(prior);
        }
        let result=self.studio_atomic(|| {
            let source=self.studio_run(run_id)?;ensure!(text(&source,"state")=="completed","accept the source run before handing off its work");
            let brief=text(payload,"brief");bounded(brief,"handoff brief",4000,false)?;
            let outputs=source["steps"].as_array().unwrap().iter().filter(|s|!text(s,"output").is_empty()).map(|s|format!("{} (job {}):\n{}",text(s,"name"),text(s,"job_id"),truncate(text(s,"output"),1500))).collect::<Vec<_>>().join("\n\n");
            let request=json!({"key":format!("handoff:{key}"),"team_id":payload["target_team_id"],"brief":truncate(&format!("{brief}\n\nAccepted source run {run_id}:\n{outputs}"),7800)});
            let result=self.studio_create_run(&request,Some(run_id))?;self.studio_record_action(key,&immutable,&result)?;Ok(result)
        })?;
        self.studio_reconcile()?;
        self.studio_run(text(&result, "id"))
    }
}
