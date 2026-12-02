use super::*;
use std::path::Path;

fn fixture(path: &Path) -> Store {
    let store = Store::open(path).unwrap();
    store.studio_catalog(&json!({"source":"chat-fixture","models":[
        {"id":"chat-model-a","label":"Local fixture","model":"fixture-a","provider":"ollama","node":"macos-node","runtime":"hermes","harness":"hermes","availability":"listed"},
        {"id":"chat-model-b","label":"Other fixture","model":"fixture-b","provider":"ollama","node":"macos-node","runtime":"hermes","harness":"hermes","availability":"listed"},
        {"id":"chat-openclaw","label":"OpenClaw fixture","model":"fixture-claw","provider":"ollama","node":"macos-node","runtime":"openclaw","harness":"openclaw","availability":"listed"}
    ],"tools":[]})).unwrap();
    for (id, name) in [("writer", "Quill"), ("reader", "Iris")] {
        store.studio_save("agents",json!({"id":id,"name":name,"role":"Chat fixture","mission":"Inspect conversation context","instructions":"Preserve evidence","character":"fox","accent":"teal","model_ref":"chat-model-a","harness":"hermes","team_id":null,"reports_to":"human:operator","tool_ids":["hybrid.status","internal.message","ui.panel","memory.note","video.generate"],"skill_ids":["evidence-review"],"context_refs":[],"revision":0})).unwrap();
    }
    store
}

fn request(key: &str, text: &str, agents: &[&str]) -> Value {
    json!({"key":key,"conversation_id":null,"expected_revision":0,"agent_ids":agents,"text":text})
}

fn next_request(chat: &Value, key: &str, text: &str, agents: &[&str]) -> Value {
    json!({"key":key,"conversation_id":chat["id"],"expected_revision":chat["revision"],"agent_ids":agents,"text":text})
}

fn finish_next(store: &mut Store, output: &str, failure: Option<&str>) -> String {
    let job = store
        .claim(
            "chat-fixture",
            "macos-node",
            &["hermes".into(), "openclaw".into()],
            "chat-fixture-local",
            now(),
        )
        .unwrap()
        .unwrap();
    store
        .finish(&job.id, job.lease.as_ref().unwrap(), output, failure, now())
        .unwrap();
    store.studio_reconcile().unwrap();
    job.id
}

#[test]
fn exact_replay_survives_restart_route_changes_and_preserves_historical_identity() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("chat.db");
    let mut store = fixture(&path);
    let message = "  Hi Quill.\nRemember: blue jay 42 🦊.\nKeep the spaces.  ";
    let payload = request("turn:once", message, &["writer", "reader"]);
    let receipt = store.chat_submit(&payload).unwrap();
    let chat_id = string(&receipt, "id").to_owned();
    assert_eq!(receipt["turns"][0]["text"], message);
    assert_eq!(
        receipt["turns"][0]["payload_sha256"],
        sha256(serde_json::to_vec(&payload).unwrap().as_slice())
    );
    assert_eq!(
        receipt["payload_sha256"],
        receipt["turns"][0]["payload_sha256"]
    );
    let jobs = store.jobs().unwrap();
    assert_eq!(jobs.len(), 2);
    assert_eq!(jobs[0].spec.prompt, jobs[1].spec.prompt);
    assert!(jobs[0].spec.prompt.ends_with(message));
    for job in &jobs {
        let execution = job.spec.execution.as_ref().unwrap();
        assert_eq!(execution["mode"], "chat");
        assert_eq!(execution["tools"], json!(["hybrid.status"]));
        assert_eq!(execution["unavailable_tools"].as_array().unwrap().len(), 4);
    }
    let initial_revision = store.studio_snapshot().unwrap()["revision"].clone();
    assert_eq!(store.chat_receipt("turn:once").unwrap().unwrap(), receipt);
    assert_eq!(store.chat_submit(&payload).unwrap(), receipt);
    assert_eq!(
        store.studio_snapshot().unwrap()["revision"],
        initial_revision
    );
    let mut change = store.studio_entity("agents", "writer").unwrap();
    change["model_ref"] = json!("chat-model-b");
    change["name"] = json!("New name");
    store.studio_save("agents", change).unwrap();
    finish_next(&mut store, "I remember blue jay 42.", None);
    finish_next(&mut store, "I also remember.", None);
    let detail = store.chat_detail(&chat_id).unwrap();
    assert_eq!(detail["state"], "idle");
    assert_eq!(detail["turns"][0]["state"], "completed");
    assert_eq!(detail["turns"][0]["replies"][0]["agent_name"], "Quill");
    assert_eq!(detail["turns"][0]["replies"][0]["model"], "fixture-a");
    let followup = next_request(&detail, "follow-up", "What was the code?", &["writer"]);
    let second = store.chat_submit(&followup).unwrap();
    let job = store
        .get(string(&second["turns"][1]["replies"][0], "job_id"))
        .unwrap();
    assert!(job.spec.prompt.contains("blue jay 42"));
    assert!(job.spec.prompt.contains("I also remember."));
    assert_eq!(job.spec.execution.as_ref().unwrap()["model"], "fixture-b");
    assert_eq!(
        job.spec.execution.as_ref().unwrap()["agent_name"],
        "New name"
    );
    assert_eq!(store.chat_submit(&payload).unwrap(), receipt);
    let mut conflicting = payload.clone();
    conflicting["text"] = json!("a changed message");
    assert!(
        store
            .chat_submit(&conflicting)
            .unwrap_err()
            .to_string()
            .contains("different content")
    );
    drop(store);
    let store = Store::open(&path).unwrap();
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 3);
    assert_eq!(store.chat_submit(&payload).unwrap(), receipt);
    assert_eq!(store.chat_receipt("follow-up").unwrap().unwrap(), second);
    assert!(store.chat_receipt("unknown").unwrap().is_none());
}

#[test]
fn submission_is_atomic_stale_safe_and_rejects_ambiguous_recipients() {
    let store = fixture(Path::new(":memory:"));
    for payload in [
        request("empty", "", &["writer"]),
        request("spaces", " \n ", &["writer"]),
        request(
            "many",
            "Hello",
            &["writer", "reader", "a", "b", "c", "d", "e"],
        ),
        request("none", "Hello", &[]),
        request("duplicate", "Hello", &["writer", "writer"]),
        request("unknown", "Hello", &["writer", "missing"]),
        request("too-long", &"é".repeat(4001), &["writer"]),
        json!({"key":"extra","conversation_id":null,"expected_revision":0,"agent_ids":["writer"],"text":"hello","extra":"ignored?"}),
        json!({"key":"missing-field","expected_revision":0,"agent_ids":["writer"],"text":"hello"}),
    ] {
        assert!(store.chat_submit(&payload).is_err(), "{payload}");
        assert!(store.jobs().unwrap().is_empty());
        assert!(store.chat_summaries().unwrap().is_empty());
    }
    store.db.execute_batch("CREATE TEMP TRIGGER chat_fail_second BEFORE INSERT ON jobs WHEN json_extract(NEW.spec,'$.execution.agent_id')='reader' BEGIN SELECT RAISE(ABORT,'fixture second recipient rejected'); END;").unwrap();
    assert!(
        store
            .chat_submit(&request("atomic", "Hello", &["writer", "reader"]))
            .is_err()
    );
    assert!(store.jobs().unwrap().is_empty());
    assert!(store.chat_summaries().unwrap().is_empty());
    assert!(store.chat_receipt("atomic").unwrap().is_none());
    assert_eq!(
        store
            .db
            .query_row("SELECT count(*) FROM events", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        0
    );
    store
        .db
        .execute_batch("DROP TRIGGER chat_fail_second")
        .unwrap();
    let chat = store
        .chat_submit(&request("real", "Hello", &["writer"]))
        .unwrap();
    let active = next_request(&chat, "while-active", "Another", &["reader"]);
    assert!(
        store
            .chat_submit(&active)
            .unwrap_err()
            .to_string()
            .contains("active replies")
    );
    let mut stale = active;
    stale["expected_revision"] = json!(0);
    assert!(
        store
            .chat_submit(&stale)
            .unwrap_err()
            .to_string()
            .contains("stale")
    );
    assert_eq!(store.jobs().unwrap().len(), 1);
}

#[test]
fn cancellation_keeps_completed_replies_and_exact_receipts_without_replay() {
    let mut store = fixture(Path::new(":memory:"));
    let payload = request("two", "Compare approaches", &["writer", "reader"]);
    let submitted = store.chat_submit(&payload).unwrap();
    let id = string(&submitted, "id");
    finish_next(&mut store, "Finished answer", None);
    let detail = store.chat_detail(id).unwrap();
    assert_eq!(detail["state"], "active");
    let cancel = json!({"key":"stop-rest","turn_id":submitted["submitted_turn_id"],"expected_revision":detail["revision"]});
    let stopped = store.chat_cancel(id, &cancel).unwrap();
    assert_eq!(stopped["state"], "idle");
    assert_eq!(stopped["turns"][0]["state"], "partial");
    assert_eq!(stopped["turns"][0]["replies"][0]["text"], "Finished answer");
    assert_eq!(stopped["turns"][0]["replies"][1]["state"], "cancelled");
    assert_eq!(store.chat_cancel(id, &cancel).unwrap(), stopped);
    assert_eq!(store.chat_receipt("stop-rest").unwrap().unwrap(), stopped);
    assert_eq!(store.chat_submit(&payload).unwrap(), submitted);
    let mut no_again = cancel.clone();
    no_again["key"] = json!("different-stop");
    no_again["expected_revision"] = stopped["revision"].clone();
    assert!(
        store
            .chat_cancel(id, &no_again)
            .unwrap_err()
            .to_string()
            .contains("already finished")
    );
    let next = store
        .chat_submit(&next_request(
            &stopped,
            "continue",
            "Continue with Quill",
            &["writer"],
        ))
        .unwrap();
    let job = store
        .get(string(&next["turns"][1]["replies"][0], "job_id"))
        .unwrap();
    assert!(job.spec.prompt.contains("cancelled"));
    assert!(job.spec.prompt.contains("Finished answer"));
    finish_next(&mut store, "Next reply", None);
    assert_eq!(store.chat_cancel(id, &cancel).unwrap(), stopped);
    assert_eq!(store.chat_submit(&payload).unwrap(), submitted);
    assert_eq!(
        store
            .chat_submit(&next_request(
                &stopped,
                "continue",
                "Continue with Quill",
                &["writer"]
            ))
            .unwrap(),
        next
    );
    assert_eq!(store.jobs().unwrap().len(), 3);
}

#[test]
fn failures_and_lease_expiry_do_not_create_workflow_side_effects_or_repeat_jobs() {
    let mut store = fixture(Path::new(":memory:"));
    let before = store.studio_snapshot().unwrap();
    let chat = store
        .chat_submit(&request(
            "outputs",
            "Explain options",
            &["writer", "reader"],
        ))
        .unwrap();
    let directive = r#"{"messages":[{"to_agent_id":"reader","text":"should not deliver"}],"panels":[{"id":"bad"}],"memory_notes":[{"text":"should not store"}],"team_blueprint":{"team":{"id":"new"}}}"#;
    finish_next(&mut store, directive, None);
    finish_next(
        &mut store,
        "Partial answer",
        Some("Fixture transport failed"),
    );
    let detail = store.chat_detail(string(&chat, "id")).unwrap();
    assert_eq!(detail["turns"][0]["state"], "partial");
    assert_eq!(detail["turns"][0]["replies"][0]["text"], directive);
    assert_eq!(detail["turns"][0]["replies"][1]["state"], "failed");
    assert_eq!(detail["turns"][0]["replies"][1]["text"], "Partial answer");
    let after = store.studio_snapshot().unwrap();
    for field in ["messages", "panels", "memory_notes", "proposals", "teams"] {
        assert_eq!(before[field], after[field], "chat must not mutate {field}");
    }
    let new = store
        .chat_submit(&next_request(
            &detail,
            "expire",
            "Try another thought",
            &["writer"],
        ))
        .unwrap();
    let job = store
        .claim(
            "fixture-lease",
            "macos-node",
            &["hermes".into()],
            "fixture-lease-local",
            now(),
        )
        .unwrap()
        .unwrap();
    store.expire(now() + 70).unwrap();
    store.studio_reconcile().unwrap();
    let expired = store.chat_detail(string(&new, "id")).unwrap();
    assert_eq!(expired["state"], "idle");
    assert_eq!(expired["turns"][1]["state"], "failed");
    assert_eq!(expired["turns"][1]["replies"][0]["state"], "expired");
    assert_eq!(store.get(&job.id).unwrap().state, "needs_review");
    store.studio_reconcile().unwrap();
    assert_eq!(store.jobs().unwrap().len(), 3);
    assert_eq!(store.chat_detail(string(&new, "id")).unwrap(), expired);
}

#[test]
fn openclaw_never_displays_private_envelopes_and_long_utf8_replies_are_labelled() {
    let mut store = fixture(Path::new(":memory:"));
    let mut agent = store.studio_entity("agents", "writer").unwrap();
    agent["model_ref"] = json!("chat-openclaw");
    agent["harness"] = json!("openclaw");
    store.studio_save("agents", agent).unwrap();
    let chat = store
        .chat_submit(&request("claw", "Hello", &["writer"]))
        .unwrap();
    finish_next(&mut store,&json!({"payloads":[{"text":"Only this answer"}],"meta":{"systemPrompt":"PRIVATE PROMPT MUST NOT APPEAR"}}).to_string(),None);
    let detail = store.chat_detail(string(&chat, "id")).unwrap();
    assert_eq!(detail["turns"][0]["replies"][0]["text"], "Only this answer");
    assert!(!detail.to_string().contains("PRIVATE PROMPT"));
    let next = store
        .chat_submit(&next_request(&detail, "claw-invalid", "Again", &["writer"]))
        .unwrap();
    finish_next(
        &mut store,
        r#"{"meta":{"systemPrompt":"PRIVATE PROMPT MUST NOT APPEAR"}}"#,
        None,
    );
    let detail = store.chat_detail(string(&next, "id")).unwrap();
    assert_eq!(detail["turns"][1]["replies"][0]["state"], "failed");
    assert_eq!(detail["turns"][1]["replies"][0]["text"], "");
    assert!(!detail.to_string().contains("PRIVATE PROMPT"));
    let next = store
        .chat_submit(&next_request(
            &detail,
            "long-reply",
            "Long reply",
            &["reader"],
        ))
        .unwrap();
    finish_next(&mut store, &"🦊".repeat(10000), None);
    let detail = store.chat_detail(string(&next, "id")).unwrap();
    let reply = &detail["turns"][2]["replies"][0];
    assert!(string(reply, "text").len() <= MAX_REPLY_BYTES);
    assert_eq!(reply["text_is_excerpt"], true);
    assert!(string(reply, "text").ends_with("linked job receipt.]"));
    assert_eq!(
        store
            .get(string(reply, "job_id"))
            .unwrap()
            .output
            .unwrap()
            .len(),
        40000
    );
}

#[test]
fn bounded_history_is_a_recent_whole_turn_suffix_and_current_text_is_exact() {
    let turns: Vec<_> = (0..30).map(|i|json!({"id":format!("turn-{i}"),"text":format!("Question {i}"),"state":"completed","replies":[{"agent_id":"writer","agent_name":"Quill","model":"fixture-a","state":"completed","text":format!("Answer {i}: {}","é".repeat(500)),"error":null,"text_is_excerpt":false}]})).collect();
    let user = format!("\u{0}\u{1}{}", "🦊".repeat(1999));
    let (built, omitted) = bounded_history(&turns, &user, &["writer".into()]).unwrap();
    assert!(omitted > 0 && omitted < turns.len());
    assert!(built.len() <= MAX_PROMPT_BYTES);
    assert!(built.ends_with(&user));
    assert!(built.contains("Question 29"));
    assert!(!built.contains("Question 0\""));
    assert!(!built.contains(&format!("Question {}\"", omitted - 1)));
    assert!(built.contains(&format!("Question {omitted}\"")));
    let too_large = vec![
        json!({"id":"long","text":"old","state":"completed","replies":[{"text":"\u{0}".repeat(4000)}]}),
    ];
    let (built, omitted) = bounded_history(&too_large, "exact now", &["writer".into()]).unwrap();
    assert_eq!(omitted, 1);
    assert!(!built.contains("\"old\""));
    assert!(built.ends_with("exact now"));
}

#[test]
fn malformed_conversation_does_not_starve_other_chats_or_snapshot_reads() {
    let mut store = fixture(Path::new(":memory:"));
    let broken = store
        .chat_submit(&request("broken", "First", &["writer"]))
        .unwrap();
    let healthy = store
        .chat_submit(&request("healthy", "Second", &["reader"]))
        .unwrap();
    store
        .db
        .execute(
            "UPDATE studio_chat_turns SET body='not JSON' WHERE id=?1",
            [string(&broken, "submitted_turn_id")],
        )
        .unwrap();
    finish_next(&mut store, "First completed but corrupt transcript", None);
    finish_next(&mut store, "Healthy completed", None);
    let detail = store.chat_detail(string(&healthy, "id")).unwrap();
    assert_eq!(detail["state"], "idle");
    assert_eq!(
        detail["turns"][0]["replies"][0]["text"],
        "Healthy completed"
    );
    let snapshot = store.studio_snapshot().unwrap();
    let damaged = snapshot["chats"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["id"] == broken["id"])
        .unwrap();
    assert!(string(damaged, "error").contains("needs inspection"));
    let revision = snapshot["revision"].clone();
    store.studio_reconcile().unwrap();
    assert_eq!(store.studio_snapshot().unwrap()["revision"], revision);
    assert!(
        snapshot["chats"]
            .as_array()
            .unwrap()
            .iter()
            .all(|v| v.get("turns").is_none())
    );
    assert_eq!(store.jobs().unwrap().len(), 2);
}

#[test]
fn hundred_turn_limit_and_compact_receipts_preserve_each_prior_terminal_turn() {
    let mut store = fixture(Path::new(":memory:"));
    let first_payload = request("turn-0", "Start", &["writer"]);
    let first = store.chat_submit(&first_payload).unwrap();
    let id = string(&first, "id");
    let answer = "useful reply ".repeat(120);
    for i in 0..MAX_TURNS {
        if i > 0 {
            let detail = store.chat_detail(id).unwrap();
            store
                .chat_submit(&next_request(
                    &detail,
                    &format!("turn-{i}"),
                    "Continue",
                    &["writer"],
                ))
                .unwrap();
        }
        finish_next(&mut store, &answer, None);
    }
    let full = store.chat_detail(id).unwrap();
    assert_eq!(full["turn_count"], MAX_TURNS);
    assert!(
        store
            .chat_submit(&next_request(
                &full,
                "one-too-many",
                "Continue",
                &["writer"]
            ))
            .unwrap_err()
            .to_string()
            .contains("100 turns")
    );
    assert_eq!(store.jobs().unwrap().len(), 100);
    assert_eq!(store.chat_submit(&first_payload).unwrap(), first);
    let receipt_bytes: i64 = store
        .db
        .query_row(
            "SELECT sum(length(receipt)) FROM studio_chat_actions",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        receipt_bytes < 600_000,
        "compact headers and turn references should not duplicate full transcripts: {receipt_bytes}"
    );
}

#[test]
fn model_availability_skill_changes_and_bounded_error_receipts_are_explicit() {
    let mut store = fixture(Path::new(":memory:"));
    let first = store
        .chat_submit(&request("known", "Hello", &["writer"]))
        .unwrap();
    finish_next(&mut store, "Partial reply", Some(&"🦊".repeat(3000)));
    let detail = store.chat_detail(string(&first, "id")).unwrap();
    let reply = &detail["turns"][0]["replies"][0];
    assert!(string(reply, "error").len() <= 2000);
    assert!(string(reply, "error").contains("Error excerpt"));
    assert_eq!(
        store
            .get(string(reply, "job_id"))
            .unwrap()
            .error
            .unwrap()
            .len(),
        12000
    );
    let mut skill = store.studio_entity("skills", "evidence-review").unwrap();
    skill["tool_ids"] = json!(["media.compose"]);
    store.studio_save("skills", skill).unwrap();
    assert!(
        store
            .chat_submit(&next_request(&detail, "skill-change", "Hello", &["writer"]))
            .unwrap_err()
            .to_string()
            .contains("explicit agent tool grant")
    );
    store
        .studio_catalog(&json!({"source":"chat-fixture","models":[],"tools":[]}))
        .unwrap();
    assert!(
        store
            .chat_submit(&next_request(&detail, "offline", "Hello", &["reader"]))
            .unwrap_err()
            .to_string()
            .contains("unavailable")
    );
    assert_eq!(
        store
            .chat_submit(&request("known", "Hello", &["writer"]))
            .unwrap(),
        first
    );
    assert_eq!(store.jobs().unwrap().len(), 1);
}

#[test]
fn chat_accepts_twenty_four_valid_skills_and_rejects_an_oversized_profile_atomically() {
    let store = fixture(Path::new(":memory:"));
    let skills: Vec<_> = (0..25).map(|index| format!("chat-skill-{index}")).collect();
    for id in &skills {
        store.studio_save("skills", json!({"id":id,"name":id,"description":"Bounded fixture package","instructions":"Preserve evidence.","tool_ids":[],"context_refs":[],"revision":0})).unwrap();
    }
    let mut profile = store.studio_entity("agents", "writer").unwrap();
    profile["skill_ids"] = json!(&skills[..24]);
    let saved = store.studio_save("agents", profile).unwrap();
    let chat = store
        .chat_submit(&request(
            "all-valid-skills",
            "Explain the options",
            &["writer"],
        ))
        .unwrap();
    let job = store
        .get(string(&chat["turns"][0]["replies"][0], "job_id"))
        .unwrap();
    let frozen = &job.spec.execution.as_ref().unwrap()["skills"];
    assert_eq!(frozen.as_array().unwrap().len(), 24);
    assert_eq!(frozen[23]["id"], skills[23]);
    let mut oversized = saved.clone();
    oversized["skill_ids"] = json!(skills);
    assert!(
        store
            .studio_save("agents", oversized.clone())
            .unwrap_err()
            .to_string()
            .contains("too many skill_ids")
    );
    assert_eq!(store.studio_entity("agents", "writer").unwrap(), saved);
    // A malformed externally restored row is also rejected at dispatch rather
    // than creating any subset of its jobs or a half-written conversation.
    store
        .db
        .execute(
            "UPDATE studio_entities SET body=?1 WHERE kind='agents' AND id='writer'",
            [oversized.to_string()],
        )
        .unwrap();
    assert!(
        store
            .chat_submit(&request("too-many-skills", "Explain again", &["writer"]))
            .unwrap_err()
            .to_string()
            .contains("too many skill_ids")
    );
    assert_eq!(store.jobs().unwrap().len(), 1);
    assert_eq!(store.chat_summaries().unwrap().len(), 1);
    assert!(store.chat_receipt("too-many-skills").unwrap().is_none());
}

#[test]
fn damaged_recipient_metadata_has_a_read_only_summary_fallback_but_strict_detail_and_mutations() {
    let store = fixture(Path::new(":memory:"));
    let damaged = store
        .chat_submit(&request("damaged-metadata", "First", &["writer"]))
        .unwrap();
    let healthy = store
        .chat_submit(&request("healthy-metadata", "Second", &["reader"]))
        .unwrap();
    let id = string(&damaged, "id");
    for raw in [
        "{",
        "{}",
        "null",
        "\"writer\"",
        "[]",
        "[42]",
        "[\"writer\",\"writer\"]",
    ] {
        store
            .db
            .execute(
                "UPDATE studio_chats SET agent_ids=?2 WHERE id=?1",
                params![id, raw],
            )
            .unwrap();
        let revision = store
            .db
            .query_row("SELECT revision FROM studio_chats WHERE id=?1", [id], |r| {
                r.get::<_, i64>(0)
            })
            .unwrap();
        let snapshot = store.studio_snapshot().unwrap();
        let summaries = snapshot["chats"].as_array().unwrap();
        assert_eq!(summaries.len(), 2);
        let summary = summaries
            .iter()
            .find(|row| row["id"] == damaged["id"])
            .unwrap();
        assert_eq!(summary["agent_ids"], json!([]));
        assert!(string(summary, "error").contains("recipient metadata needs inspection"));
        assert_eq!(summary["title"], damaged["title"]);
        assert_eq!(summary["revision"], revision);
        assert!(store.chat_detail(id).is_err());
        assert!(
            store
                .chat_submit(&next_request(
                    &damaged,
                    "reject-corrupt",
                    "No new work",
                    &["writer"]
                ))
                .is_err()
        );
        assert!(store.chat_cancel(id,&json!({"key":"reject-corrupt-cancel","turn_id":damaged["submitted_turn_id"],"expected_revision":damaged["revision"]})).is_err());
        assert_eq!(
            store.chat_detail(string(&healthy, "id")).unwrap()["turns"],
            healthy["turns"]
        );
        let persisted: (String, i64, Option<String>) = store
            .db
            .query_row(
                "SELECT agent_ids,revision,error FROM studio_chats WHERE id=?1",
                [id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!(persisted, (raw.into(), revision, None));
        assert_eq!(store.jobs().unwrap().len(), 2);
    }
}

#[test]
fn failed_empty_output_keeps_labelled_error_excerpt_and_never_claims_completion() {
    let mut store = fixture(Path::new(":memory:"));
    let long = store
        .chat_submit(&request("empty-long-error", "Hello", &["writer"]))
        .unwrap();
    finish_next(&mut store, "", Some(&"🦊".repeat(3000)));
    let detail = store.chat_detail(string(&long, "id")).unwrap();
    let reply = &detail["turns"][0]["replies"][0];
    assert_eq!(reply["state"], "failed");
    assert_eq!(reply["text"], "");
    assert!(string(reply, "error").len() <= 2000);
    assert!(string(reply, "error").ends_with("[Error excerpt; inspect the linked job receipt.]"));
    assert!(string(reply, "details_url").starts_with("/api/jobs/"));
    assert_eq!(
        store
            .get(string(reply, "job_id"))
            .unwrap()
            .error
            .unwrap()
            .len(),
        12000
    );
    let short = store
        .chat_submit(&request("empty-short-error", "Hello", &["writer"]))
        .unwrap();
    finish_next(&mut store, "", Some("The process failed"));
    let detail = store.chat_detail(string(&short, "id")).unwrap();
    let error = string(&detail["turns"][0]["replies"][0], "error");
    assert!(error.contains("harness returned no visible reply"));
    assert!(!error.contains("completed"));
}

#[test]
fn corrupted_terminal_history_rolls_back_conversation_cancel_and_direct_job_cancel_remains_available()
 {
    let mut store = fixture(Path::new(":memory:"));
    let first = store
        .chat_submit(&request("cancel-corrupt-first", "Hello", &["writer"]))
        .unwrap();
    finish_next(&mut store, "First answer", None);
    let completed = store.chat_detail(string(&first, "id")).unwrap();
    let second = store
        .chat_submit(&next_request(
            &completed,
            "cancel-corrupt-second",
            "Next",
            &["reader"],
        ))
        .unwrap();
    let job_id = string(&second["turns"][1]["replies"][0], "job_id");
    store
        .db
        .execute(
            "UPDATE studio_chat_turns SET body='{' WHERE id=?1",
            [string(&first, "submitted_turn_id")],
        )
        .unwrap();
    let cancel = json!({"key":"cancel-corrupt","turn_id":second["submitted_turn_id"],"expected_revision":second["revision"]});
    assert!(store.chat_cancel(string(&second, "id"), &cancel).is_err());
    assert_eq!(store.get(job_id).unwrap().state, "queued");
    assert!(store.chat_receipt("cancel-corrupt").unwrap().is_none());
    assert_eq!(
        store.chat_header(string(&second, "id")).unwrap()["revision"],
        second["revision"]
    );
    assert_eq!(store.cancel(job_id).unwrap().state, "cancelled");
    store.studio_reconcile().unwrap();
    assert_eq!(store.get(job_id).unwrap().state, "cancelled");
    assert!(
        store.chat_detail(string(&second, "id")).is_err(),
        "job cancellation must not silently repair damaged history"
    );
}
