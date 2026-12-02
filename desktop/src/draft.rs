use crate::data;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;

/// Raw editing buffers are deliberately not normalized on keystrokes.
#[derive(Clone, Serialize, Deserialize)]
pub struct TextBuffers {
    pub context: String,
    pub panel: String,
    pub panel_json: bool,
}
impl TextBuffers {
    pub fn from_value(value: &Value) -> Self {
        Self {
            context: data::strings(value, "context_refs").join("\n"),
            panel: if let Some(s) = value["data"].as_str() {
                s.to_owned()
            } else {
                serde_json::to_string_pretty(&value["data"]).unwrap_or_default()
            },
            panel_json: !value["data"].is_string(),
        }
    }
    pub fn apply(&self, value: &mut Value, is_panel: bool) -> Result<(), String> {
        if value.get("context_refs").is_some() {
            value["context_refs"] = json!(
                self.context
                    .lines()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
            );
        }
        if is_panel {
            value["data"] = if self.panel_json {
                serde_json::from_str(&self.panel)
                    .map_err(|e| format!("Panel JSON is incomplete or invalid: {e}"))?
            } else {
                json!(self.panel)
            };
        }
        Ok(())
    }
}

/// An uncertain request retains its key for exactly the same endpoint and body.
#[derive(Default, Serialize, Deserialize)]
pub struct ActionKeys(BTreeMap<String, String>);
impl ActionKeys {
    pub fn bind(&mut self, path: &str, body: &mut Value) {
        let Some(object) = body.as_object_mut() else {
            return;
        };
        if object.remove("key").is_none() {
            return;
        }
        let fingerprint = format!(
            "{path}:{}",
            serde_json::to_string(object).unwrap_or_default()
        );
        let key = self
            .0
            .entry(fingerprint)
            .or_insert_with(|| uuid::Uuid::new_v4().to_string())
            .clone();
        object.insert("key".into(), json!(key));
    }
    pub fn complete(&mut self, path: &str, bytes: &str) {
        if let Ok(mut value) = serde_json::from_str::<Value>(bytes)
            && let Some(object) = value.as_object_mut()
        {
            object.remove("key");
            let fingerprint = format!(
                "{path}:{}",
                serde_json::to_string(object).unwrap_or_default()
            );
            self.0.remove(&fingerprint);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn multiline_typing_preserves_newline_until_save() {
        let mut value = json!({"context_refs":["first"]});
        let mut draft = TextBuffers::from_value(&value);
        draft.context.push('\n');
        assert_eq!(draft.context, "first\n");
        draft.context.push_str(" second path ");
        draft.apply(&mut value, false).unwrap();
        assert_eq!(value["context_refs"], json!(["first", "second path"]));
        assert_eq!(draft.context, "first\n second path ");
    }
    #[test]
    fn panel_editing_does_not_coerce_or_reformat_each_keystroke() {
        let mut value = json!({"data":""});
        let mut draft = TextBuffers::from_value(&value);
        draft.panel = "12".into();
        draft.apply(&mut value, true).unwrap();
        assert_eq!(value["data"], json!("12"));
        draft.panel_json = true;
        draft.panel = "[1,".into();
        assert!(draft.apply(&mut value, true).is_err());
        assert_eq!(draft.panel, "[1,");
        draft.panel.push_str("2]");
        draft.apply(&mut value, true).unwrap();
        assert_eq!(value["data"], json!([1, 2]));
    }
    #[test]
    fn uncertain_action_keeps_key_until_confirmed_complete() {
        let mut keys = ActionKeys::default();
        let mut first = json!({"key":"ignored","brief":"same"});
        keys.bind("/runs", &mut first);
        let mut retry = json!({"key":"new","brief":"same"});
        keys.bind("/runs", &mut retry);
        assert_eq!(first, retry);
        let mut changed = json!({"key":"new","brief":"different"});
        keys.bind("/runs", &mut changed);
        assert_ne!(first["key"], changed["key"]);
        keys.complete("/runs", &first.to_string());
        let mut next = json!({"key":"new","brief":"same"});
        keys.bind("/runs", &mut next);
        assert_ne!(first["key"], next["key"]);
    }
}
