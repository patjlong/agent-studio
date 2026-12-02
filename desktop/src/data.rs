use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub fn text<'a>(v: &'a Value, key: &str) -> &'a str {
    v.get(key).and_then(Value::as_str).unwrap_or("")
}
pub fn list(v: &Value, key: &str) -> Vec<Value> {
    v.get(key)
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default()
}
pub fn strings(v: &Value, key: &str) -> Vec<String> {
    list(v, key)
        .iter()
        .filter_map(|v| v.as_str().map(str::to_owned))
        .collect()
}
pub fn find(v: &Value, key: &str, id: &str) -> Option<Value> {
    list(v, key).into_iter().find(|v| text(v, "id") == id)
}
pub fn name(v: &Value, key: &str, id: &str) -> String {
    if id == "human:operator" {
        return "Operator · human owner".into();
    }
    find(v, key, id)
        .map(|v| text(&v, "name").to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| id.to_owned())
}
pub fn empty_snapshot() -> Value {
    json!({"schema_version":2,"revision":0,"agents":[],"teams":[],"skills":[],"tools":[],"models":[],"runs":[],"messages":[],"panels":[],"proposals":[]})
}
pub fn new_agent() -> Value {
    json!({"id":uuid::Uuid::new_v4().to_string(),"name":"","role":"","mission":"","instructions":"",
        "character":"fox","accent":"sage","model_ref":null,"harness":"hermes","team_id":null,
        "reports_to":"human:operator","tool_ids":[],"skill_ids":[],"context_refs":[],"revision":0})
}
pub fn new_team() -> Value {
    json!({"id":uuid::Uuid::new_v4().to_string(),"name":"","purpose":"","owner_id":"human:operator","agent_ids":[],"stages":[],"revision":0})
}
pub fn new_skill() -> Value {
    json!({"id":uuid::Uuid::new_v4().to_string(),"name":"","description":"","instructions":"","tool_ids":[],"context_refs":[],"revision":0})
}
pub fn new_stage(agent: &str, previous: Option<&str>) -> Value {
    json!({"id":uuid::Uuid::new_v4().to_string(),"name":"New stage","agent_id":agent,"kind":"work",
        "instructions":"","depends_on":previous.into_iter().collect::<Vec<_>>(),"requires_approval":false})
}

/// The reviewed serialized payload is the same byte string sent to the API.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct VerifiedMessage {
    pub bytes: String,
    pub sha256: String,
    pub recipient_id: String,
}
impl VerifiedMessage {
    pub fn from_bytes(bytes: String, snapshot: &Value) -> Result<Self, String> {
        let payload: Value = serde_json::from_str(&bytes).map_err(|e| e.to_string())?;
        let message = Self {
            sha256: format!("{:x}", Sha256::digest(bytes.as_bytes())),
            recipient_id: text(&payload, "to_agent_id").to_owned(),
            bytes,
        };
        if text(&payload, "key").is_empty()
            || text(&payload, "text").trim().is_empty()
            || text(&payload, "text").len() > 8000
        {
            return Err("Invalid retained message payload".into());
        }
        message.verify(snapshot)?;
        Ok(message)
    }
    pub fn stage(
        snapshot: &Value,
        sender: &str,
        recipient: &str,
        run: &str,
        body: &str,
    ) -> Result<Self, String> {
        if find(snapshot, "agents", sender).is_none()
            || find(snapshot, "agents", recipient).is_none()
        {
            return Err("Select an existing sender and recipient.".into());
        }
        if body.trim().is_empty() || body.len() > 8000 {
            return Err("Message must contain 1 to 8,000 bytes.".into());
        }
        let payload = json!({"key":uuid::Uuid::new_v4().to_string(),"from_agent_id":sender,"to_agent_id":recipient,
            "run_id":if run.is_empty(){Value::Null}else{json!(run)},"text":body});
        let bytes = serde_json::to_string(&payload).map_err(|e| e.to_string())?;
        let sha256 = format!("{:x}", Sha256::digest(bytes.as_bytes()));
        Ok(Self {
            bytes,
            sha256,
            recipient_id: recipient.into(),
        })
    }
    pub fn verify(&self, snapshot: &Value) -> Result<(), String> {
        if format!("{:x}", Sha256::digest(self.bytes.as_bytes())) != self.sha256 {
            return Err("Message changed after readback.".into());
        }
        let body: Value = serde_json::from_str(&self.bytes).map_err(|e| e.to_string())?;
        if text(&body, "to_agent_id") != self.recipient_id
            || find(snapshot, "agents", &self.recipient_id).is_none()
            || find(snapshot, "agents", text(&body, "from_agent_id")).is_none()
        {
            return Err(
                "The registered sender or recipient changed. Review the message again.".into(),
            );
        }
        Ok(())
    }
    pub fn matches_receipt(&self, receipt: &Value) -> bool {
        serde_json::from_str::<Value>(&self.bytes)
            .ok()
            .is_some_and(|payload| payload == receipt["payload"])
            && text(receipt, "payload_hash") == self.sha256
            && text(receipt, "state") == "delivered"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_payload_and_destination_are_bound() {
        let snapshot = json!({"agents":[{"id":"writer"},{"id":"reviewer"}]});
        let mut message = VerifiedMessage::stage(
            &snapshot,
            "writer",
            "reviewer",
            "run-1",
            "Full body\nSecond paragraph",
        )
        .unwrap();
        message.verify(&snapshot).unwrap();
        assert_eq!(
            serde_json::from_str::<Value>(&message.bytes).unwrap()["text"],
            "Full body\nSecond paragraph"
        );
        message.bytes = message
            .bytes
            .replace("Second paragraph", "Changed paragraph");
        assert!(message.verify(&snapshot).is_err());
    }
    #[test]
    fn missing_or_changed_recipient_never_sends() {
        let snapshot = json!({"agents":[{"id":"writer"},{"id":"reviewer"}]});
        assert!(VerifiedMessage::stage(&snapshot, "writer", "unknown", "", "Hello").is_err());
        let message = VerifiedMessage::stage(&snapshot, "writer", "reviewer", "", "Hello").unwrap();
        assert!(
            message
                .verify(&json!({"agents":[{"id":"writer"}]}))
                .is_err()
        );
    }
    #[test]
    fn receipt_requires_entire_payload_hash_and_delivered_state() {
        let snapshot = json!({"agents":[{"id":"a"},{"id":"b"}]});
        let message =
            VerifiedMessage::stage(&snapshot, "a", "b", "run-one", "Full message").unwrap();
        let payload: Value = serde_json::from_str(&message.bytes).unwrap();
        let mut receipt =
            json!({"payload":payload,"payload_hash":message.sha256,"state":"delivered"});
        assert!(message.matches_receipt(&receipt));
        receipt["payload"]["run_id"] = json!("different-run");
        assert!(!message.matches_receipt(&receipt));
        receipt["payload"]["run_id"] = json!("run-one");
        receipt["state"] = json!("submitted");
        assert!(!message.matches_receipt(&receipt));
    }
}
