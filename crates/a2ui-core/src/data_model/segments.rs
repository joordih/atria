use serde_json::{Map, Value};

use crate::data_model::{MAX_ARRAY_INDEX, parse_rfc6901_array_index};
use crate::error::A2uiError;

pub(super) fn paths_related(a: &[String], b: &[String]) -> bool {
    let min_len = a.len().min(b.len());
    a[..min_len] == b[..min_len]
}

pub(super) fn strip_pointer_prefix<'a>(path: &'a str, prefix: &str) -> Option<&'a str> {
    if prefix == "/" {
        return (path != "/").then_some(path);
    }
    path.strip_prefix(prefix)
        .filter(|rest| rest.starts_with('/'))
}

pub(super) fn get_at_segments<'a>(mut cur: &'a Value, segments: &[String]) -> Option<&'a Value> {
    for seg in segments {
        match cur {
            Value::Object(map) => {
                cur = map.get(seg)?;
            }
            Value::Array(arr) => {
                let idx = parse_rfc6901_array_index(seg)?;
                let item = arr.get(idx)?;
                if item.is_null() {
                    return None;
                }
                cur = item;
            }
            _ => return None,
        }
    }
    Some(cur)
}

pub(super) fn set_at_segments(
    cur: &mut Value,
    segments: &[String],
    value: Value,
) -> Result<(), A2uiError> {
    if segments.is_empty() {
        *cur = value;
        return Ok(());
    }
    let seg = &segments[0];
    let rest = &segments[1..];

    if cur.is_null() {
        if parse_rfc6901_array_index(seg).is_some() {
            *cur = Value::Array(Vec::new());
        } else {
            *cur = Value::Object(Map::new());
        }
    }

    match cur {
        Value::Object(map) => {
            if rest.is_empty() {
                map.insert(seg.clone(), value);
                return Ok(());
            }
            let needs_array = parse_rfc6901_array_index(&rest[0]).is_some();
            let child = map.entry(seg.clone()).or_insert_with(|| {
                if needs_array {
                    Value::Array(Vec::new())
                } else {
                    Value::Object(Map::new())
                }
            });
            set_at_segments(child, rest, value)
        }
        Value::Array(arr) => {
            let idx = parse_rfc6901_array_index(seg).ok_or_else(|| A2uiError::Data {
                message: format!("Invalid non-numeric segment '{seg}' for array"),
            })?;
            if idx > MAX_ARRAY_INDEX {
                return Err(A2uiError::Data {
                    message: format!("Array index {idx} exceeds maximum bound ({MAX_ARRAY_INDEX})"),
                });
            }
            if idx >= arr.len() {
                arr.resize(idx + 1, Value::Null);
            }
            if rest.is_empty() {
                arr[idx] = value;
                return Ok(());
            }
            if arr[idx].is_null() {
                let needs_array = parse_rfc6901_array_index(&rest[0]).is_some();
                arr[idx] = if needs_array {
                    Value::Array(Vec::new())
                } else {
                    Value::Object(Map::new())
                };
            }
            set_at_segments(&mut arr[idx], rest, value)
        }
        other => Err(A2uiError::Data {
            message: format!(
                "Cannot set path segment '{seg}' through primitive {}",
                value_type_name(other)
            ),
        }),
    }
}

pub(super) fn delete_at_segments(cur: &mut Value, segments: &[String]) -> Result<bool, A2uiError> {
    if segments.is_empty() {
        return Ok(false);
    }
    let seg = &segments[0];
    let rest = &segments[1..];

    match cur {
        Value::Object(map) => {
            if rest.is_empty() {
                return Ok(map.remove(seg).is_some());
            }
            let Some(child) = map.get_mut(seg) else {
                return Ok(false);
            };
            delete_at_segments(child, rest)
        }
        Value::Array(arr) => {
            let Some(idx) = parse_rfc6901_array_index(seg) else {
                return Err(A2uiError::Data {
                    message: format!("Invalid non-numeric segment '{seg}' for array"),
                });
            };
            if idx >= arr.len() {
                return Ok(false);
            }
            if rest.is_empty() {
                if arr[idx].is_null() {
                    return Ok(false);
                }
                arr[idx] = Value::Null;
                return Ok(true);
            }
            delete_at_segments(&mut arr[idx], rest)
        }
        _ => Ok(false),
    }
}

const fn value_type_name(v: &Value) -> &'static str {
    match v {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
