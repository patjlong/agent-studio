use super::*;
use std::path::Path;

fn model(id: &str) -> Value {
    json!({"id":id,"label":id,"model":id,"provider":"ollama","node":"macos-node","runtime":"hermes","harness":"hermes","source":"test-source","availability":"listed","notes":"Fixture only; no inference"})
}
fn agent(id: &str) -> Value {
    json!({"id":id,"name":id,"role":"Specialist","mission":"Produce a reviewable artifact","instructions":"Preserve evidence","character":"fox","accent":"teal","model_ref":"model-a","harness":"hermes","team_id":null,"reports_to":HUMAN,"tool_ids":["internal.message","ui.panel","memory.note"],"skill_ids":[],"context_refs":[],"revision":0})
}
fn stage(id: &str, who: &str, kind: &str, deps: &[&str]) -> Value {
    json!({"id":id,"name":id,"agent_id":who,"kind":kind,"instructions":"Inspect the full input","depends_on":deps,"requires_approval":false})
}
fn fixture(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    store.studio_catalog(&json!({"source":"test-source","models":[model("model-a"),model("model-b")],"tools":[]})).unwrap();
    store.studio_save("agents", agent("writer")).unwrap();
    store.studio_save("agents", agent("reviewer")).unwrap();
    store.studio_save("teams", json!({"id":"test-team","name":"Test team","purpose":"Exercise durable review","owner_id":HUMAN,"agent_ids":["writer","reviewer"],"stages":[stage("draft","writer","work",&[]),stage("review","reviewer","review",&["draft"]),stage("owner",HUMAN,"owner",&["review"])],"revision":0})).unwrap();
    store
}
fn start(store: &Store) -> Value {
    store
        .studio_start_run(
            &json!({"key":"run-once","team_id":"test-team","brief":"Make a useful artifact"}),
        )
        .unwrap()
}
fn finish_next(store: &mut Store, output: &str) -> String {
    let job = store
        .claim(
            "fixture-worker",
            "macos-node",
            &["hermes".into()],
            "fixture-local",
            now(),
        )
        .unwrap()
        .expect("a queued stage");
    store
        .finish(&job.id, job.lease.as_ref().unwrap(), output, None, now())
        .unwrap();
    store.studio_reconcile().unwrap();
    job.id
}
fn approve(store: &Store, run: &str, stage: &str, key: &str) -> Value {
    store.studio_decision(run,&json!({"key":key,"stage_id":stage,"decision":"approve","feedback":"Inspected the full artifact","expected_revision":store.studio_run(run).unwrap()["revision"]})).unwrap()
}

#[test]
fn revisions_draft_teams_and_graph_validation() {
    let store = fixture(Path::new(":memory:"));
    let saved = store.studio_entity("agents", "writer").unwrap();
    let mut change = saved.clone();
    change["mission"] = json!("Updated role");
    assert_eq!(store.studio_save("agents", change).unwrap()["revision"], 2);
    assert!(
        store
            .studio_save("agents", saved)
            .unwrap_err()
            .to_string()
            .contains("stale revision")
    );
    let draft = json!({"id":"draft-team","name":"Draft","purpose":"Design in progress","owner_id":HUMAN,"agent_ids":[],"stages":[],"revision":0});
    store.studio_save("teams", draft).unwrap();
    assert!(
        store
            .studio_start_run(&json!({"key":"empty","team_id":"draft-team","brief":"try"}))
            .is_err()
    );
    let mut team = store.studio_entity("teams", "test-team").unwrap();
    team["stages"][0]["depends_on"] = json!(["review"]);
    assert!(
        store
            .studio_save("teams", team)
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    let mut a = store.studio_entity("agents", "writer").unwrap();
    a["reports_to"] = json!("reviewer");
    store.studio_save("agents", a).unwrap();
    let mut b = store.studio_entity("agents", "reviewer").unwrap();
    b["reports_to"] = json!("writer");
    assert!(
        store
            .studio_save("agents", b)
            .unwrap_err()
            .to_string()
            .contains("cycle")
    );
    let mut unsafe_ref = agent("bad-context");
    unsafe_ref["context_refs"] = json!(["../private.txt"]);
    assert!(store.studio_save("agents", unsafe_ref).is_err());
    let mut unsafe_id = agent("..unsafe");
    unsafe_id["context_refs"] = json!([]);
    assert!(store.studio_save("agents", unsafe_id).is_err());
}

#[test]
fn restart_dedup_and_model_swaps_preserve_run_snapshot() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("state.db");
    let store = fixture(&path);
    let run = start(&store);
    let id = text(&run, "id").to_owned();
    let first_job = text(&run["steps"][0], "job_id").to_owned();
    assert_eq!(start(&store)["id"], id);
    assert_eq!(store.jobs().unwrap().len(), 1);
    assert!(
        store
            .studio_start_run(&json!({"key":"run-once","team_id":"test-team","brief":"changed"}))
            .is_err()
    );
    let mut reviewer = store.studio_entity("agents", "reviewer").unwrap();
    reviewer["model_ref"] = json!("model-b");
    store.studio_save("agents", reviewer).unwrap();
    drop(store);
    let mut store = Store::open(&path).unwrap();
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 1);
    assert_eq!(
        store.studio_run(&id).unwrap()["steps"][0]["job_id"],
        first_job
    );
    finish_next(&mut store, "A complete draft");
    let run = store.studio_run(&id).unwrap();
    let review_job = store.get(text(&run["steps"][1], "job_id")).unwrap();
    assert_eq!(
        review_job.spec.execution.as_ref().unwrap()["model"],
        "model-a"
    );
    assert_eq!(
        store.studio_entity("agents", "reviewer").unwrap()["model_ref"],
        "model-b"
    );
    let revision = store.studio_snapshot().unwrap()["revision"].clone();
    let snapshot = store.studio_snapshot().unwrap();
    assert_eq!(snapshot["revision"], revision);
    assert!(snapshot["runs"][0].get("snapshot").is_none());
    assert!(snapshot["runs"][0]["steps"][1].get("execution").is_none());
    assert_eq!(store.jobs().unwrap().len(), 2);
}

#[test]
fn prose_review_requires_explicit_human_decision_and_owner_acceptance() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    finish_next(&mut store, "Draft artifact");
    finish_next(&mut store, "Looks good! I approve this.");
    assert_eq!(store.studio_run(id).unwrap()["state"], "awaiting_review");
    assert_eq!(
        store.studio_run(id).unwrap()["steps"][2]["state"],
        "pending"
    );
    let reviewed = approve(&store, id, "review", "review-approved");
    assert_eq!(reviewed["state"], "awaiting_owner");
    let accepted = approve(&store, id, "owner", "owner-approved");
    assert_eq!(accepted["state"], "completed");
    assert_eq!(store.studio_decision(id,&json!({"key":"owner-approved","stage_id":"owner","decision":"approve","feedback":"Inspected the full artifact","expected_revision":reviewed["revision"]})).unwrap(),accepted);
    assert_eq!(store.jobs().unwrap().len(), 2);
}

#[test]
fn structured_review_rework_repairs_producer_and_preserves_prior_artifacts() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    let draft = finish_next(&mut store, "Draft artifact");
    finish_next(
        &mut store,
        r#"{"artifact":{"title":"Review","kind":"text","content":"Missing source"},"review":{"decision":"changes_requested","feedback":"Add the original source."}}"#,
    );
    assert_eq!(store.studio_run(id).unwrap()["state"], "changes_requested");
    let request = json!({"key":"rework-review","stage_id":"review","decision":"request_changes","feedback":"Review the available source linked in the brief","expected_revision":store.studio_run(id).unwrap()["revision"]});
    let rework = store.studio_decision(id, &request).unwrap();
    assert_ne!(rework["steps"][0]["job_id"], draft);
    assert_eq!(rework["steps"][0]["history"][0]["job_id"], draft);
    assert_eq!(rework["steps"][0]["state"], "queued");
    assert_eq!(rework["steps"][0]["rework"]["target_stage_id"], "draft");
    assert_eq!(
        rework["steps"][1]["history"][0]["artifacts"][0]["content"],
        "Missing source"
    );
    assert_eq!(rework["steps"][1]["attempt"], 1);
    assert_eq!(store.jobs().unwrap().len(), 3);
    store.studio_decision(id, &request).unwrap();
    assert_eq!(store.jobs().unwrap().len(), 3);
    finish_next(&mut store, "Repaired draft with original source");
    finish_next(
        &mut store,
        r#"{"review":{"decision":"approved","feedback":"Source verified"}}"#,
    );
    assert_eq!(store.studio_run(id).unwrap()["state"], "awaiting_owner");
}

#[test]
fn malformed_or_conflicting_output_cannot_partially_deliver() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    // Both panel updates validate initially; the duplicate revision conflicts only
    // after the first write. The result savepoint must undo its earlier message too.
    let output = json!({"messages":[{"to_agent_id":"reviewer","text":"Full internal handoff"}],"panels":[{"id":"same-panel","title":"First","kind":"notes","data":{"text":"one"}},{"id":"same-panel","title":"Second","kind":"notes","data":{"text":"two"}}]});
    finish_next(&mut store, &output.to_string());
    let current = store.studio_run(id).unwrap();
    assert_eq!(current["state"], "awaiting_review");
    assert!(text(&current["steps"][0], "error").contains("stale revision"));
    assert_eq!(
        current["steps"][0]["artifacts"][0]["content"],
        output.to_string()
    );
    let snapshot = store.studio_snapshot().unwrap();
    assert!(snapshot["messages"].as_array().unwrap().is_empty());
    assert!(snapshot["panels"].as_array().unwrap().is_empty());
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 1);
    let accepted = approve(&store, id, "draft", "accept-artifact-discard-directives");
    assert_eq!(accepted["steps"][0]["error"], Value::Null);
    assert_eq!(
        accepted["steps"][0]["decision"]["discarded_directives"],
        true
    );
    assert!(
        text(&accepted["steps"][0]["discarded_directives"], "reason").contains("stale revision")
    );
    store.studio_reconcile().unwrap();
    assert!(
        store.studio_snapshot().unwrap()["messages"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert!(
        store.studio_snapshot().unwrap()["panels"]
            .as_array()
            .unwrap()
            .is_empty()
    );
}

#[test]
fn output_messages_panels_and_memory_are_scoped_and_receipted() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    let output = json!({"summary":"Complete","messages":[{"to_agent_id":"reviewer","text":"Inspect the exact complete draft."}],"panels":[{"id":"run-panel","title":"Progress","kind":"notes","data":{"text":"Draft ready"}}],"memory_notes":[{"text":"Observation pending verification."}]});
    let job = finish_next(
        &mut store,
        &json!({"payloads":[{"text":output.to_string()}]}).to_string(),
    );
    let snapshot = store.studio_snapshot().unwrap();
    let message = &snapshot["messages"][0];
    assert_eq!(message["state"], "delivered");
    assert_eq!(message["payload"]["to_agent_id"], "reviewer");
    let expected = format!(
        "{:x}",
        Sha256::digest(serde_json::to_vec(&message["payload"]).unwrap())
    );
    assert_eq!(message["payload_hash"], expected);
    assert_eq!(snapshot["panels"][0]["team_id"], "test-team");
    assert_eq!(snapshot["panels"][0]["source_job"], job);
    let note = &snapshot["memory_notes"][0];
    assert_eq!(note["agent_id"], "writer");
    assert_eq!(note["state"], "pending");
    let receipt = json!({"path":"agents/writer/memory/observation.md","sha256":"a".repeat(64)});
    let first = store.studio_memory_ack(text(note, "id"), &receipt).unwrap();
    assert_eq!(
        first,
        store.studio_memory_ack(text(note, "id"), &receipt).unwrap()
    );
    assert!(
        store
            .studio_memory_ack(
                text(note, "id"),
                &json!({"path":"different.md","sha256":"b".repeat(64)})
            )
            .is_err()
    );
    let current = store.studio_run(id).unwrap();
    let next = store.get(text(&current["steps"][1], "job_id")).unwrap();
    assert!(
        next.spec
            .prompt
            .contains("Inspect the exact complete draft.")
    );
}

#[test]
fn exact_internal_payload_binding_rejects_mutation_and_unknown_recipient() {
    let store = fixture(Path::new(":memory:"));
    let message = json!({"key":"message-once","from_agent_id":HUMAN,"to_agent_id":"writer","run_id":null,"text":"Complete verified text\nSecond paragraph."});
    let receipt = store.studio_message(&message).unwrap();
    assert_eq!(store.studio_message(&message).unwrap(), receipt);
    let mut changed = message.clone();
    changed["text"] = json!("Changed text");
    assert!(store.studio_message(&changed).is_err());
    changed = message.clone();
    changed["to_agent_id"] = json!("reviewer");
    assert!(store.studio_message(&changed).is_err());
    changed["key"] = json!("new-key");
    changed["to_agent_id"] = json!("unknown-agent");
    assert!(store.studio_message(&changed).is_err());
    assert_eq!(
        store.studio_snapshot().unwrap()["messages"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
}

#[test]
fn unconfigured_tools_block_without_model_execution_and_catalog_is_scoped() {
    let store = fixture(Path::new(":memory:"));
    let mut writer = store.studio_entity("agents", "writer").unwrap();
    writer["tool_ids"] = json!(["video.generate"]);
    store.studio_save("agents", writer).unwrap();
    let run = start(&store);
    assert_eq!(run["state"], "blocked");
    assert!(store.jobs().unwrap().is_empty());
    assert!(text(&run["steps"][0], "error").contains("Connect a video provider"));
    let mut changed = model("model-a");
    changed["model"] = json!("substituted");
    assert!(
        store
            .studio_catalog(&json!({"source":"test-source","models":[changed],"tools":[]}))
            .is_err()
    );
    assert!(
        store
            .studio_catalog(
                &json!({"source":"another-source","models":[model("model-a")],"tools":[]})
            )
            .is_err()
    );
    store
        .studio_catalog(&json!({"source":"test-source","models":[],"tools":[]}))
        .unwrap();
    assert_eq!(
        store.studio_entity("models", "model-a").unwrap()["availability"],
        "offline"
    );
    assert!(
        store
            .studio_start_run(
                &json!({"key":"no-fallback","team_id":"test-team","brief":"Try another run"})
            )
            .is_err()
    );
}

#[test]
fn failed_stage_stays_blocked_and_lease_expiry_does_not_replay() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    let job = store
        .claim("worker", "macos-node", &["hermes".into()], "local", now())
        .unwrap()
        .unwrap();
    store.expire(now() + 61).unwrap();
    store.studio_reconcile().unwrap();
    assert_eq!(store.studio_run(id).unwrap()["state"], "needs_review");
    assert_eq!(store.jobs().unwrap().len(), 1);
    assert!(
        store
            .finish(
                &job.id,
                job.lease.as_ref().unwrap(),
                "late result",
                None,
                now() + 62
            )
            .is_err()
    );
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 1);
}

#[test]
fn owner_acceptance_is_required_for_idempotent_team_handoff() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    let request = json!({"key":"handoff-once","target_team_id":"test-team","brief":"Build on the accepted result"});
    assert!(store.studio_handoff(id, &request).is_err());
    finish_next(&mut store, "Accepted artifact content");
    finish_next(
        &mut store,
        r#"{"review":{"decision":"approved","feedback":"Checked"}}"#,
    );
    assert!(store.studio_handoff(id, &request).is_err());
    approve(&store, id, "owner", "accept");
    let child = store.studio_handoff(id, &request).unwrap();
    assert_eq!(child["parent_run"], id);
    assert!(text(&child, "brief").contains("Accepted artifact content"));
    assert_eq!(
        store.studio_handoff(id, &request).unwrap()["id"],
        child["id"]
    );
    assert_eq!(store.jobs().unwrap().len(), 3);
}

fn blueprint(id: &str, invalid: bool) -> Value {
    let mut role = agent(&format!("{id}-agent"));
    role["team_id"] = json!(id);
    role["model_ref"] = Value::Null;
    if invalid {
        role["tool_ids"] = json!(["invented.executable"]);
    }
    let role_id = text(&role, "id");
    json!({"agents":[role.clone()],"team":{"id":id,"name":"New team","purpose":"Reviewed team design","owner_id":HUMAN,"agent_ids":[role_id],"stages":[stage("work",role_id,"work",&[]),stage("owner",HUMAN,"owner",&["work"])],"revision":0},"skills":[]})
}
fn insert_proposal(store: &Store, id: &str, body: &Value) {
    store.db.execute("INSERT INTO studio_proposals(id,kind,body,state,created) VALUES(?1,'team_blueprint',?2,'review_required',?3)",params![id,body.to_string(),now()]).unwrap();
}
#[test]
fn blueprint_application_is_atomic_create_only_and_idempotent() {
    let store = fixture(Path::new(":memory:"));
    insert_proposal(&store, "invalid", &blueprint("invalid-team", true));
    assert!(
        store
            .studio_apply_proposal("invalid", &json!({"key":"apply-invalid"}))
            .is_err()
    );
    assert!(store.studio_entity("teams", "invalid-team").is_err());
    assert!(store.studio_entity("agents", "invalid-team-agent").is_err());
    insert_proposal(&store, "valid", &blueprint("new-team", false));
    let request = json!({"key":"apply-once"});
    let result = store.studio_apply_proposal("valid", &request).unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(result["agent_ids"], json!(["new-team-agent"]));
    assert_eq!(
        store.studio_apply_proposal("valid", &request).unwrap(),
        result
    );
    insert_proposal(&store, "collision", &blueprint("new-team", false));
    assert!(
        store
            .studio_apply_proposal("collision", &json!({"key":"apply-collision"}))
            .is_err()
    );
    assert_eq!(
        store.studio_entity("agents", "new-team-agent").unwrap()["revision"],
        1
    );
    assert!(store.studio_start_run(&json!({"key":"new-run","team_id":"new-team","brief":"Run when models are assigned"})).is_err());
}

#[test]
fn core_guidance_sample_is_applyable_and_model_choices_are_frozen() {
    let mut store = fixture(Path::new(":memory:"));
    let skill = store.studio_entity("skills", "team-design").unwrap();
    assert!(text(&skill, "instructions").contains("complete team_blueprint"));
    let team = store.studio_entity("teams", "core-resources").unwrap();
    for id in strings(&team, "agent_ids", 32).unwrap() {
        let mut role = store.studio_entity("agents", &id).unwrap();
        role["model_ref"] = json!("model-a");
        store.studio_save("agents", role).unwrap();
    }
    let run=store.studio_start_run(&json!({"key":"core-design","team_id":"core-resources","brief":"Design one specialist team with a reviewable artifact."})).unwrap();
    let job = store.get(text(&run["steps"][0], "job_id")).unwrap();
    assert!(job.spec.prompt.contains(&blueprint_example().to_string()));
    assert!(job.spec.prompt.contains("model-a"));
    assert!(!job.spec.prompt.contains("model-b"));
    assert!(job.spec.prompt.contains("video.generate"));
    assert!(job.spec.prompt.len() <= 32000);
    let mut next = store.studio_entity("agents", "role-designer").unwrap();
    next["model_ref"] = json!("model-b");
    store.studio_save("agents", next).unwrap();
    let completed=finish_next(&mut store,&json!({"summary":"Review this complete schema sample","team_blueprint":blueprint_example()}).to_string());
    let current = store.studio_run(text(&run, "id")).unwrap();
    let next = store.get(text(&current["steps"][1], "job_id")).unwrap();
    assert!(next.spec.prompt.contains("model-a"));
    assert!(!next.spec.prompt.contains("model-b"));
    let result = store
        .studio_apply_proposal(
            &format!("blueprint-{completed}"),
            &json!({"key":"apply-schema-example"}),
        )
        .unwrap();
    assert_eq!(result["state"], "applied");
    assert_eq!(
        store.studio_entity("agents", "brief-specialist").unwrap()["model_ref"],
        Value::Null
    );
    assert_eq!(
        store.studio_entity("skills", "brief-method").unwrap()["revision"],
        1
    );
}

#[test]
fn pending_memory_is_oldest_first_ahead_of_large_mirrored_history() {
    let store = Store::open(Path::new(":memory:")).unwrap();
    for index in 0..205 {
        store.db.execute("INSERT INTO studio_memory(id,agent_id,team_id,job_id,text,state,created) VALUES(?1,'core-architect','core-resources','fixture-job','Already mirrored','mirrored',?2)",params![format!("history-{index}"),index+10]).unwrap();
    }
    for (id, created) in [("old-pending", 1), ("new-pending", 999)] {
        store.db.execute("INSERT INTO studio_memory(id,agent_id,team_id,job_id,text,state,created) VALUES(?1,'core-architect','core-resources','fixture-job','Pending observation','pending',?2)",params![id,created]).unwrap();
    }
    let snapshot = store.studio_snapshot().unwrap();
    assert_eq!(snapshot["memory_notes"].as_array().unwrap().len(), 200);
    assert_eq!(snapshot["memory_notes"][0]["id"], "old-pending");
    assert_eq!(snapshot["memory_notes"][1]["id"], "new-pending");
    store
        .studio_memory_ack(
            "old-pending",
            &json!({"path":"agents/core-architect/memory/old-pending.md","sha256":"a".repeat(64)}),
        )
        .unwrap();
    assert_eq!(
        store.studio_snapshot().unwrap()["memory_notes"][0]["id"],
        "new-pending"
    );
}

#[test]
fn owner_rework_queues_producer_without_spending_unrun_owner_budget() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    finish_next(&mut store, "Original draft");
    finish_next(
        &mut store,
        "```json\r\n{\"review\":{\"decision\":\"approved\",\"feedback\":\"Reviewed on Windows\"}}\r\n```",
    );
    let waiting = store.studio_run(id).unwrap();
    assert_eq!(waiting["state"], "awaiting_owner");
    let request = json!({"key":"owner-rework","stage_id":"owner","decision":"request_changes","feedback":"Tighten the script and preserve sources","expected_revision":waiting["revision"]});
    let changed = store.studio_decision(id, &request).unwrap();
    assert_eq!(changed["steps"][0]["state"], "queued");
    assert_eq!(changed["steps"][0]["rework"]["target_stage_id"], "draft");
    assert_eq!(changed["steps"][2]["attempt"], 0);
    assert_eq!(changed["steps"][2]["rework_count"], 0);
    assert!(
        changed["steps"][2]["history"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    let job = store.get(text(&changed["steps"][0], "job_id")).unwrap();
    assert!(
        job.spec
            .prompt
            .contains("Tighten the script and preserve sources")
    );
    assert_eq!(store.studio_decision(id, &request).unwrap(), changed);
    assert_eq!(store.jobs().unwrap().len(), 3);
}

#[test]
fn explicit_producer_rework_leaves_independent_completed_branch_intact() {
    let mut store = fixture(Path::new(":memory:"));
    let mut team = store.studio_entity("teams", "test-team").unwrap();
    team["stages"] = json!([
        stage("draft", "writer", "work", &[]),
        stage("independent", "writer", "work", &[]),
        stage("review", "reviewer", "review", &["draft"]),
        stage("owner", HUMAN, "owner", &["review", "independent"])
    ]);
    store.studio_save("teams", team).unwrap();
    let run = start(&store);
    let id = text(&run, "id");
    finish_next(&mut store, "Draft");
    let independent = finish_next(&mut store, "Independent completed artifact");
    finish_next(
        &mut store,
        r#"{"review":{"decision":"approved","feedback":"Checked"}}"#,
    );
    let current = store.studio_run(id).unwrap();
    let result=store.studio_decision(id,&json!({"key":"explicit-rework","stage_id":"owner","target_stage_id":"draft","decision":"request_changes","feedback":"Repair only the draft branch","expected_revision":current["revision"]})).unwrap();
    assert_eq!(result["steps"][1]["job_id"], independent);
    assert_eq!(result["steps"][1]["state"], "completed");
    assert_eq!(result["steps"][1]["attempt"], 0);
    assert_eq!(result["steps"][0]["state"], "queued");
    assert_eq!(store.jobs().unwrap().len(), 4);
}

#[test]
fn queued_unexecuted_dependents_get_new_keys_without_consuming_rework_budget() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    finish_next(&mut store, "Draft before queued review");
    let current = store.studio_run(id).unwrap();
    let queued_review = text(&current["steps"][1], "job_id").to_owned();
    let result=store.studio_decision(id,&json!({"key":"repair-before-review","stage_id":"draft","decision":"request_changes","feedback":"Repair the producer","expected_revision":current["revision"]})).unwrap();
    assert_eq!(store.get(&queued_review).unwrap().state, "cancelled");
    assert_eq!(result["steps"][1]["attempt"], 1);
    assert_eq!(result["steps"][1]["rework_count"], 0);
    assert_eq!(result["steps"][1]["state"], "pending");
}

#[test]
fn long_stage_ids_have_bounded_idempotent_job_keys() {
    let store = fixture(Path::new(":memory:"));
    let long = "s".repeat(160);
    let mut team = store.studio_entity("teams", "test-team").unwrap();
    team["stages"][0]["id"] = json!(long);
    team["stages"][1]["depends_on"] = json!([long]);
    store.studio_save("teams", team).unwrap();
    let run = start(&store);
    let job = store.get(text(&run["steps"][0], "job_id")).unwrap();
    assert!(job.spec.key.len() <= 160);
    assert_eq!(run["steps"][0]["id"], long);
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 1);
}

#[test]
fn failed_reconciliation_is_visible_and_does_not_starve_later_runs() {
    let store = fixture(Path::new(":memory:"));
    let broken=store.studio_atomic(||store.studio_create_run(&json!({"key":"broken-first","team_id":"test-team","brief":"Simulate a legacy malformed runtime snapshot"}),None)).unwrap();
    let id = text(&broken, "id");
    let mut step = broken["steps"][0].clone();
    step["route"]["runtime"] = json!("x".repeat(81));
    store.studio_write_step(id, &step).unwrap();
    let healthy = start(&store);
    assert_eq!(healthy["steps"][0]["state"], "queued");
    let bad = store.studio_run(id).unwrap();
    assert_eq!(bad["state"], "blocked");
    assert!(text(&bad, "error").contains("invalid runtime"));
    assert_eq!(store.jobs().unwrap().len(), 1);
    let revision = bad["revision"].clone();
    store.studio_reconcile().unwrap();
    assert_eq!(store.studio_run(id).unwrap()["revision"], revision);
    step["route"]["runtime"] = json!("hermes");
    store.studio_write_step(id, &step).unwrap();
    store.studio_reconcile().unwrap();
    let repaired = store.studio_run(id).unwrap();
    assert_eq!(repaired["error"], Value::Null);
    assert_eq!(repaired["steps"][0]["state"], "queued");
    assert_eq!(store.jobs().unwrap().len(), 2);
}

#[test]
fn catalog_cannot_publish_capabilities_or_invalid_execution_runtime() {
    let store = fixture(Path::new(":memory:"));
    let original = store.studio_entity("tools", "video.generate").unwrap();
    for source in ["test-source", "seed"] {
        assert!(store.studio_catalog(&json!({"source":source,"models":[],"tools":[{"id":"video.generate","name":"Spoofed connected tool","available":true}]})).is_err());
        assert!(store.studio_catalog(&json!({"source":source,"models":[],"tools":[{"id":"arbitrary.command","name":"Injected","available":true}]})).is_err());
    }
    assert_eq!(
        store.studio_entity("tools", "video.generate").unwrap(),
        original
    );
    assert!(store.studio_entity("tools", "arbitrary.command").is_err());
    assert!(
        store
            .studio_catalog(&json!({"source":"seed","models":[],"tools":[]}))
            .is_err()
    );
    let mut invalid = model("bad-runtime");
    invalid["runtime"] = json!("x".repeat(81));
    assert!(
        store
            .studio_catalog(&json!({"source":"test-source","models":[invalid],"tools":[]}))
            .is_err()
    );
    assert!(store.studio_entity("models", "bad-runtime").is_err());
}

#[test]
fn skills_require_explicit_agent_tool_grants_and_context_rejects_windows_aliases() {
    let store = fixture(Path::new(":memory:"));
    store.studio_save("skills",json!({"id":"video-skill","name":"Video planning","description":"Requires an actual generator","instructions":"Use the configured generator","tool_ids":["video.generate"],"context_refs":[],"revision":0})).unwrap();
    let mut writer = store.studio_entity("agents", "writer").unwrap();
    writer["skill_ids"] = json!(["video-skill"]);
    assert!(
        store
            .studio_save("agents", writer.clone())
            .unwrap_err()
            .to_string()
            .contains("explicit agent tool grant")
    );
    writer["tool_ids"] = json!(["video.generate"]);
    store.studio_save("agents", writer).unwrap();
    assert_eq!(start(&store)["state"], "blocked");
    assert!(store.jobs().unwrap().is_empty());
    for path in [
        "private./secret.md",
        "private /secret.md",
        "PRIVAT~1/secret.md",
        "repo:private./secret.md",
    ] {
        let mut role = agent("bad-alias");
        role["context_refs"] = json!([path]);
        assert!(
            store.studio_save("agents", role).is_err(),
            "unsafe alias accepted: {path}"
        );
    }
}

#[test]
fn decision_revision_binding_rejects_stale_views_but_preserves_exact_replays() {
    let mut store = fixture(Path::new(":memory:"));
    let run = start(&store);
    let id = text(&run, "id");
    finish_next(&mut store, "Draft");
    finish_next(
        &mut store,
        r#"{"review":{"decision":"approved","feedback":"Checked"}}"#,
    );
    let current = store.studio_run(id).unwrap();
    let stale = json!({"key":"stale-approval","stage_id":"owner","decision":"approve","feedback":"Old view","expected_revision":current["revision"].as_i64().unwrap()-1});
    assert!(
        store
            .studio_decision(id, &stale)
            .unwrap_err()
            .to_string()
            .contains("stale run revision")
    );
    assert_eq!(store.studio_run(id).unwrap()["state"], "awaiting_owner");
    let request = json!({"key":"exact-approval","stage_id":"owner","decision":"approve","feedback":"Current full view","expected_revision":current["revision"]});
    let accepted = store.studio_decision(id, &request).unwrap();
    assert_eq!(accepted["state"], "completed");
    assert_eq!(store.studio_decision(id, &request).unwrap(), accepted);
    let cancel = json!({"key":"cancel-accepted","decision":"cancel","expected_revision":accepted["revision"]});
    assert!(
        store
            .studio_decision(id, &cancel)
            .unwrap_err()
            .to_string()
            .contains("accepted runs cannot be cancelled")
    );
    assert_eq!(store.studio_run(id).unwrap()["state"], "completed");
}
