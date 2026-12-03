use std::collections::BTreeMap;

use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::error::A2uiError;
use crate::protocol::{CreateSurfaceMessage, CreateSurfacePayload, PROTOCOL_VERSION};
use crate::surface::SurfaceModel;

#[must_use]
pub fn normalize_json_value(value: &Value) -> Value {
    match value {
        Value::Null | Value::Bool(_) | Value::String(_) => value.clone(),
        Value::Number(num) => {
            if let Some(f) = num.as_f64() {
                if f == 0.0 {
                    return Value::Number(Number::from(0));
                }
                if f.is_finite()
                    && f.fract() == 0.0
                    && f >= (i64::MIN as f64)
                    && f <= (i64::MAX as f64)
                {
                    #[allow(clippy::cast_possible_truncation)]
                    let int_val = f as i64;
                    return Value::Number(Number::from(int_val));
                }
            }
            Value::Number(num.clone())
        }
        Value::Array(items) => Value::Array(items.iter().map(normalize_json_value).collect()),
        Value::Object(map) => {
            let mut sorted: BTreeMap<String, Value> = BTreeMap::new();
            for (k, v) in map {
                sorted.insert(k.clone(), normalize_json_value(v));
            }
            let out: Map<String, Value> = sorted.into_iter().collect();
            Value::Object(out)
        }
    }
}

#[must_use]
pub fn canonical_json(value: &Value) -> String {
    let normalized = normalize_json_value(value);
    serde_json::to_string(&normalized).unwrap_or_else(|_| "null".to_string())
}

const HEX_DIGITS: &[u8; 16] = b"0123456789abcdef";

#[must_use]
pub fn canonical_sha256(value: &Value) -> String {
    let bytes = canonical_json(value);
    let mut hasher = Sha256::new();
    hasher.update(bytes.as_bytes());
    let digest = hasher.finalize();
    digest
        .iter()
        .flat_map(|byte| {
            [
                char::from(HEX_DIGITS[usize::from(byte >> 4)]),
                char::from(HEX_DIGITS[usize::from(byte & 0x0f)]),
            ]
        })
        .collect()
}

pub fn snapshot_surface(surface: &SurfaceModel) -> Result<CreateSurfaceMessage, A2uiError> {
    let mut components: Vec<Value> = surface
        .components()
        .values()
        .map(|comp| normalize_json_value(&comp.to_json_value()))
        .collect();
    let components_opt = (!components.is_empty()).then(|| {
        components.sort_by(|a, b| {
            let ka = a.get("id").and_then(Value::as_str).unwrap_or("");
            let kb = b.get("id").and_then(Value::as_str).unwrap_or("");
            ka.cmp(kb)
        });
        components
    });

    let data_model = match normalize_json_value(surface.data_model().agent_root()) {
        Value::Object(map) if !map.is_empty() => Some(map),
        _ => None,
    };

    Ok(CreateSurfaceMessage {
        version: PROTOCOL_VERSION.to_string(),
        create_surface: CreateSurfacePayload {
            surface_id: surface.surface_id().to_string(),
            catalog_id: surface.catalog_id().map(str::to_string),
            send_data_model: surface.send_data_model().then_some(true),
            components: components_opt,
            data_model,
            metadata: surface
                .metadata()
                .cloned()
                .map(|v| normalize_json_value(&v)),
        },
    })
}

pub fn snapshot_canonical_bytes(msg: &CreateSurfaceMessage) -> Result<String, A2uiError> {
    let val = serde_json::to_value(msg).map_err(|e| A2uiError::Parse {
        message: format!("Failed to serialize snapshot: {e}"),
    })?;
    Ok(canonical_json(&val))
}

pub fn snapshot_hash(msg: &CreateSurfaceMessage) -> Result<String, A2uiError> {
    let val = serde_json::to_value(msg).map_err(|e| A2uiError::Parse {
        message: format!("Failed to serialize snapshot: {e}"),
    })?;
    Ok(canonical_sha256(&val))
}
