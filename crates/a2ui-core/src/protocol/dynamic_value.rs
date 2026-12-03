use serde_json::{Map, Value};

use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::protocol::{is_single_at_key, unescape_at_key};

pub fn validate_and_unescape_dynamic_value(
    value: &Value,
    path: &str,
    surface_id: Option<&str>,
) -> Result<Value, A2uiError> {
    match value {
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for (idx, item) in items.iter().enumerate() {
                out.push(validate_and_unescape_dynamic_value(
                    item,
                    &format!("{path}/{idx}"),
                    surface_id,
                )?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            if map.contains_key("@path") {
                if map.len() != 1 || !map.get("@path").is_some_and(Value::is_string) {
                    return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                        surface_id: surface_id.map(str::to_string),
                        ..ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            "DataBinding must contain only string '@path'",
                        )
                        .with_path(path.to_string())
                    })));
                }
                return Ok(value.clone());
            }
            if map.contains_key("@call") {
                for (k, v) in map {
                    if is_single_at_key(k) && k != "@call" {
                        return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::InvalidReservedKey,
                                format!("Unknown reserved key '{k}' in function call"),
                            )
                            .with_path(format!("{path}/{k}"))
                        })));
                    }
                    if k != "@call" && k != "catalogId" && k != "args" {
                        return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                format!("Unexpected property '{k}' in function call"),
                            )
                            .with_path(format!("{path}/{k}"))
                        })));
                    }
                    if k == "args"
                        && let Some(args_obj) = v.as_object()
                    {
                        for (ak, av) in args_obj {
                            if is_single_at_key(ak) {
                                return Err(A2uiError::Validation(Box::new(
                                    ValidationErrorDetail {
                                        surface_id: surface_id.map(str::to_string),
                                        ..ValidationErrorDetail::new(
                                            ErrorCode::InvalidReservedKey,
                                            format!("Unknown reserved key '{ak}' in call args"),
                                        )
                                        .with_path(format!("{path}/args/{ak}"))
                                    },
                                )));
                            }
                            validate_and_unescape_dynamic_value(
                                av,
                                &format!("{path}/args/{ak}"),
                                surface_id,
                            )?;
                        }
                    }
                }
                return Ok(value.clone());
            }

            let mut out = Map::new();
            for (k, v) in map {
                if is_single_at_key(k) {
                    return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                        surface_id: surface_id.map(str::to_string),
                        ..ValidationErrorDetail::new(
                            ErrorCode::InvalidReservedKey,
                            format!("Unknown reserved key '{k}'"),
                        )
                        .with_path(format!("{path}/{k}"))
                    })));
                }
                let normalized_key = unescape_at_key(k).to_string();
                let normalized_val =
                    validate_and_unescape_dynamic_value(v, &format!("{path}/{k}"), surface_id)?;
                out.insert(normalized_key, normalized_val);
            }
            Ok(Value::Object(out))
        }
        _ => Ok(value.clone()),
    }
}
