use std::collections::BTreeSet;

use serde_json::{Map, Value};

use crate::error::{A2uiError, ErrorCode};

pub(super) fn check_disallowed_external_refs(value: &Value) -> Result<(), A2uiError> {
    match value {
        Value::Array(items) => {
            for item in items {
                check_disallowed_external_refs(item)?;
            }
        }
        Value::Object(map) => {
            if let Some(Value::String(ref_str)) = map.get("$ref")
                && !ref_str.starts_with('#')
                && !ref_str.starts_with("common_types.json#")
                && !ref_str.starts_with("https://a2ui.org/specification/v1_0/common_types.json#")
                && !ref_str.starts_with("https://json-schema.org/")
            {
                return Err(A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!(
                        "Unsupported external $ref: '{ref_str}' (catalogs must not fetch remote schemas)"
                    ),
                    surface_id: None,
                });
            }
            for v in map.values() {
                check_disallowed_external_refs(v)?;
            }
        }
        _ => {}
    }
    Ok(())
}

pub(super) fn rewrite_refs_local(value: &Value) -> Value {
    match value {
        Value::Array(items) => Value::Array(items.iter().map(rewrite_refs_local).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                if k == "$ref"
                    && let Some(s) = v.as_str()
                {
                    if let Some((_, frag)) = s.split_once("common_types.json#") {
                        out.insert(k.clone(), Value::String(format!("#{frag}")));
                        continue;
                    }
                    if let Some(idx) = s.find("#/$defs/") {
                        out.insert(k.clone(), Value::String(s[idx..].to_string()));
                        continue;
                    }
                }
                out.insert(k.clone(), rewrite_refs_local(v));
            }
            Value::Object(out)
        }
        _ => value.clone(),
    }
}

pub(super) fn collect_union_refs(
    defs: &Map<String, Value>,
    union_name: &str,
    prefix: &str,
) -> Option<BTreeSet<String>> {
    let union = defs.get(union_name)?.as_object()?;
    let one_of = union.get("oneOf")?.as_array()?;
    let mut out = BTreeSet::new();
    for entry in one_of {
        if let Some(r) = entry.get("$ref").and_then(Value::as_str)
            && let Some(name) = r.strip_prefix(prefix)
        {
            out.insert(name.to_string());
        }
    }
    Some(out)
}

pub(super) fn percent_encode_refs(val: &mut Value) {
    match val {
        Value::Array(arr) => {
            for item in arr {
                percent_encode_refs(item);
            }
        }
        Value::Object(map) => {
            if let Some(Value::String(r)) = map.get_mut("$ref")
                && !r.is_ascii()
            {
                *r = r
                    .bytes()
                    .map(|b| {
                        if b.is_ascii() {
                            char::from(b).to_string()
                        } else {
                            format!("%{b:02X}")
                        }
                    })
                    .collect();
            }
            for v in map.values_mut() {
                percent_encode_refs(v);
            }
        }
        _ => {}
    }
}

pub(super) fn collect_local_def_refs(value: &Value, queue: &mut Vec<String>) {
    match value {
        Value::Array(items) => {
            for item in items {
                collect_local_def_refs(item, queue);
            }
        }
        Value::Object(map) => {
            if let Some(r) = map.get("$ref").and_then(Value::as_str)
                && let Some(name) = r.strip_prefix("#/$defs/")
            {
                queue.push(name.to_string());
            }
            for v in map.values() {
                collect_local_def_refs(v, queue);
            }
        }
        _ => {}
    }
}

pub(super) fn annotate_ref_descriptions(value: &mut Value, defs: &Map<String, Value>) {
    match value {
        Value::Array(items) => {
            for item in items {
                annotate_ref_descriptions(item, defs);
            }
        }
        Value::Object(map) => {
            if let Some(r) = map.get("$ref").and_then(Value::as_str)
                && let Some(name) = r.strip_prefix("#/$defs/")
                && !map.contains_key("description")
                && let Some(def_desc) = defs
                    .get(name)
                    .and_then(|d| d.get("description"))
                    .and_then(Value::as_str)
            {
                map.insert(
                    "description".to_string(),
                    Value::String(def_desc.to_string()),
                );
            }
            for (k, v) in map.iter_mut() {
                if k != "$defs" {
                    annotate_ref_descriptions(v, defs);
                }
            }
        }
        _ => {}
    }
}
