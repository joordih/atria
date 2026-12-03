use std::collections::BTreeMap;

use a2ui_core::catalog::CatalogRegistry;
use a2ui_core::functions::FunctionRegistry;
use a2ui_core::{ErrorCode, ErrorPayload, NodeStatus, RendererToAgentMessage, ResolvedNode};
use serde_json::Value;

pub(super) struct ErrorEnvelope {
    pub code: String,
    pub message: String,
    pub surface_id: String,
    pub function_call_id: Option<String>,
    pub path: Option<String>,
}

impl From<ErrorEnvelope> for RendererToAgentMessage {
    fn from(envelope: ErrorEnvelope) -> Self {
        Self::Error {
            version: a2ui_core::PROTOCOL_VERSION.to_string(),
            error: ErrorPayload {
                code: envelope.code,
                message: envelope.message,
                surface_id: Some(envelope.surface_id),
                function_call_id: envelope.function_call_id,
                path: envelope.path,
                extra: BTreeMap::new(),
            },
        }
    }
}

pub(super) fn collect_fallback_error_envelopes(
    surface_id: &str,
    node: &ResolvedNode,
    out: &mut Vec<RendererToAgentMessage>,
) {
    match node.status {
        NodeStatus::UnknownType => {
            out.push(
                ErrorEnvelope {
                    code: ErrorCode::UnknownComponentType.to_string(),
                    message: format!(
                        "Unknown component type '{}' for '{}'",
                        node.component_type, node.component_id
                    ),
                    surface_id: surface_id.to_string(),
                    function_call_id: None,
                    path: None,
                }
                .into(),
            );
        }
        NodeStatus::Cyclic => {
            out.push(
                ErrorEnvelope {
                    code: ErrorCode::CyclicReference.to_string(),
                    message: format!("Cyclic reference detected at '{}'", node.component_id),
                    surface_id: surface_id.to_string(),
                    function_call_id: None,
                    path: None,
                }
                .into(),
            );
        }
        NodeStatus::Resolved | NodeStatus::Pending | NodeStatus::Truncated => {}
    }
    for c in &node.children {
        collect_fallback_error_envelopes(surface_id, c, out);
    }
    for (slot_name, s) in &node.named_slots {
        if slot_name != "child" {
            collect_fallback_error_envelopes(surface_id, s, out);
        }
    }
}

pub(super) fn find_nested_agent_function_call(
    action: &Value,
    surface_catalog_id: Option<&str>,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
) -> Option<Value> {
    let args = action.get("functionCall")?.get("args")?;
    find_agent_call_in_value(args, surface_catalog_id, catalogs, functions)
}

fn find_agent_call_in_value(
    val: &Value,
    surface_catalog_id: Option<&str>,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
) -> Option<Value> {
    if let Some(obj) = val.as_object() {
        if let Some(call_name) = obj.get("@call").and_then(Value::as_str) {
            let cat_id = obj
                .get("catalogId")
                .and_then(Value::as_str)
                .or(surface_catalog_id)
                .unwrap_or(a2ui_core::BASIC_CATALOG_ID);
            if !functions.has_function(cat_id, call_name)
                && let Some(cat) = catalogs.get(cat_id)
                && let Some(spec) = cat.functions.get(call_name)
                && spec.allowed_callers != a2ui_core::AllowedCallers::RendererOnly
            {
                return Some(val.clone());
            }
        }
        for v in obj.values() {
            if let Some(found) =
                find_agent_call_in_value(v, surface_catalog_id, catalogs, functions)
            {
                return Some(found);
            }
        }
    } else if let Some(arr) = val.as_array() {
        for v in arr {
            if let Some(found) =
                find_agent_call_in_value(v, surface_catalog_id, catalogs, functions)
            {
                return Some(found);
            }
        }
    }
    None
}

pub(super) fn collect_matching_modals(
    node: &ResolvedNode,
    trigger_id: &str,
    out: &mut Vec<String>,
) {
    if node.component_type == "Modal"
        && let Some(trig) = node.named_slots.get("trigger")
        && trig.component_id == trigger_id
    {
        out.push(node.instance_id.clone());
    }
    for c in &node.children {
        collect_matching_modals(c, trigger_id, out);
    }
    for s in node.named_slots.values() {
        collect_matching_modals(s, trigger_id, out);
    }
}
