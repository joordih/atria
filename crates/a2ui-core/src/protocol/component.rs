use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

mod parse;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AccessibilityAttributes {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub live: Option<LiveMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hidden: Option<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LiveMode {
    #[default]
    Off,
    Polite,
    Assertive,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CheckRule {
    pub condition: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ComponentData {
    pub id: String,
    pub component: String,
    #[serde(rename = "@catalogId", skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    #[serde(rename = "@accessibility", skip_serializing_if = "Option::is_none")]
    pub accessibility: Option<AccessibilityAttributes>,
    #[serde(rename = "@metadata", skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
    #[serde(rename = "@checks", skip_serializing_if = "Option::is_none")]
    pub checks: Option<Vec<CheckRule>>,
    #[serde(flatten)]
    pub props: BTreeMap<String, Value>,
}

impl ComponentData {
    #[must_use]
    pub fn to_json_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".to_string(), Value::String(self.id.clone()));
        map.insert(
            "component".to_string(),
            Value::String(self.component.clone()),
        );
        if let Some(cid) = &self.catalog_id {
            map.insert("@catalogId".to_string(), Value::String(cid.clone()));
        }
        if let Some(acc) = &self.accessibility
            && let Ok(v) = serde_json::to_value(acc)
        {
            map.insert("@accessibility".to_string(), v);
        }
        if let Some(meta) = &self.metadata {
            map.insert("@metadata".to_string(), meta.clone());
        }
        if let Some(checks) = &self.checks
            && let Ok(v) = serde_json::to_value(checks)
        {
            map.insert("@checks".to_string(), v);
        }
        for (k, v) in &self.props {
            map.insert(k.clone(), v.clone());
        }
        Value::Object(map)
    }
}
