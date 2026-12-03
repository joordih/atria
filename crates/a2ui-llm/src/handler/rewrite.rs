use a2ui_core::error::{ErrorCode, StructuredError};
use serde_json::{Map, Value, json};

const KIND_PREFIX: &str = "kind='";
const RECEIVED_PREFIX: &str = "received ";

pub(super) fn rewrite_messages_surface_id(
    messages: &[Value],
    target_surface_id: &str,
    default_catalog_id: Option<&str>,
    synthesize_create_if_missing: bool,
) -> Vec<Value> {
    let mut out = Vec::with_capacity(messages.len() + 1);
    let has_create = messages.iter().any(|m| {
        m.as_object()
            .is_some_and(|o| o.contains_key("createSurface"))
    });

    if synthesize_create_if_missing && !has_create {
        let mut cs = Map::new();
        cs.insert(
            "surfaceId".to_string(),
            Value::String(target_surface_id.to_string()),
        );
        if let Some(cid) = default_catalog_id {
            cs.insert("catalogId".to_string(), Value::String(cid.to_string()));
        }
        out.push(json!({
            "version": "1.0",
            "createSurface": cs
        }));
    }

    for msg in messages {
        let mut cloned = msg.clone();
        if let Some(obj) = cloned.as_object_mut() {
            for key in [
                "createSurface",
                "updateComponents",
                "updateDataModel",
                "deleteSurface",
            ] {
                if let Some(Value::Object(inner)) = obj.get_mut(key) {
                    inner.insert(
                        "surfaceId".to_string(),
                        Value::String(target_surface_id.to_string()),
                    );
                    if key == "createSurface"
                        && !inner.contains_key("catalogId")
                        && let Some(cid) = default_catalog_id
                    {
                        inner.insert("catalogId".to_string(), Value::String(cid.to_string()));
                    }
                }
            }
        }
        out.push(cloned);
    }
    out
}

pub(super) fn enrich_report_errors(errors: Vec<StructuredError>) -> Vec<StructuredError> {
    errors
        .into_iter()
        .map(|mut err| {
            if err.code == ErrorCode::UnsupportedInV1.as_str() {
                if let Some(pos) = err.message.find(KIND_PREFIX)
                    && let Some(rest) = err.message.get(pos + KIND_PREFIX.len()..)
                    && let Some(end) = rest.find('\'')
                {
                    let kind = &rest[..end];
                    err.expected = Some(format!("1 serie para kind={kind}"));
                }
                if let Some(pos) = err.message.find(RECEIVED_PREFIX)
                    && let Some(rest) = err.message.get(pos + RECEIVED_PREFIX.len()..)
                    && let Some(end) = rest.find(" series")
                {
                    let cnt = &rest[..end];
                    err.got = Some(format!("{cnt} series"));
                }
            }
            err
        })
        .collect()
}
