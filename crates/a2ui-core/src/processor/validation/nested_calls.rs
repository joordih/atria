use serde_json::Value;

use crate::catalog::AllowedCallers;
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::limits::ValidationConfig;
use crate::processor::MessageProcessor;
use crate::protocol::PROTOCOL_VERSION;

impl MessageProcessor {
    pub(super) fn validate_nested_calls_in_value(
        &self,
        val: &Value,
        surface_default_cat_id: Option<&str>,
        path: &str,
        surface_id: &str,
        cfg: &ValidationConfig,
    ) -> Result<(), A2uiError> {
        match val {
            Value::Array(arr) => {
                for (i, v) in arr.iter().enumerate() {
                    self.validate_nested_calls_in_value(
                        v,
                        surface_default_cat_id,
                        &format!("{path}/{i}"),
                        surface_id,
                        cfg,
                    )?;
                }
            }
            Value::Object(map) => {
                if let Some(p_val) = map.get("@path").and_then(Value::as_str)
                    && let Err(mut e) = crate::data_model::validate_pointer_syntax(p_val, false)
                {
                    if let A2uiError::Validation(ref mut detail) = e {
                        detail.surface_id = Some(surface_id.to_string());
                        detail.path = Some(format!("{path}/@path"));
                    }
                    return Err(e);
                }
                if let Some(call_name) = map.get("@call").and_then(Value::as_str) {
                    if call_name != "@index" {
                        if !crate::protocol::is_valid_identifier(call_name) {
                            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::ValidationFailed, format!(
                                    "Function name '{call_name}' is not a valid UAX #31 identifier"
                                )).with_path(path.to_string()).with_surface_id(surface_id.to_string()))));
                        }
                        let cat_id = map
                            .get("catalogId")
                            .and_then(Value::as_str)
                            .or(surface_default_cat_id)
                            .ok_or_else(|| A2uiError::Catalog {
                                code: ErrorCode::CatalogNotFound,
                                message: format!(
                                    "Surface '{surface_id}' has no default catalogId and function '{call_name}' specifies no catalogId"
                                ),
                                surface_id: Some(surface_id.to_string()),
                            })?;
                        let cat = self
                            .catalogs
                            .get(cat_id)
                            .ok_or_else(|| A2uiError::Catalog {
                                code: ErrorCode::CatalogNotFound,
                                message: format!("Catalog not found: {cat_id}"),
                                surface_id: Some(surface_id.to_string()),
                            })?;
                        if cat.protocol_version != PROTOCOL_VERSION {
                            return Err(A2uiError::Catalog {
                                code: ErrorCode::CatalogNotFound,
                                message: format!(
                                    "Catalog '{cat_id}' has incompatible protocolVersion '{}'",
                                    cat.protocol_version
                                ),
                                surface_id: Some(surface_id.to_string()),
                            });
                        }
                        if let Some(spec) = cat.functions.get(call_name) {
                            if spec.allowed_callers == AllowedCallers::AgentOnly {
                                return Err(A2uiError::Validation(Box::new(
                                    ValidationErrorDetail::new(ErrorCode::ValidationFailed, format!(
                                            "Function '{call_name}' has allowedCallers='agentOnly' and cannot be called from renderer"
                                        )).with_path(path.to_string()).with_surface_id(surface_id.to_string()),
                                )));
                            }
                            if let Some(args) = map.get("args") {
                                if let Err(err) = cat.validate_function_args(call_name, args) {
                                    let sub_p = match &err {
                                        A2uiError::Validation(detail) => detail
                                            .path
                                            .as_deref()
                                            .filter(|p| !p.is_empty())
                                            .unwrap_or("")
                                            .to_string(),
                                        _ => String::new(),
                                    };
                                    return Err(A2uiError::Validation(Box::new(
                                        ValidationErrorDetail::new(
                                            ErrorCode::ValidationFailed,
                                            err.to_string(),
                                        )
                                        .with_path(format!("{path}/args{sub_p}"))
                                        .with_surface_id(surface_id.to_string()),
                                    )));
                                }
                                if call_name == "formatString"
                                    && let Some(tpl) = args.get("value").and_then(Value::as_str)
                                {
                                    crate::expressions::parse_expression_template(tpl).map_err(
                                        |e| {
                                            A2uiError::Validation(Box::new(
                                                ValidationErrorDetail::new(
                                                    ErrorCode::ValidationFailed,
                                                    e.to_string(),
                                                )
                                                .with_path(format!("{path}/args/value"))
                                                .with_surface_id(surface_id.to_string()),
                                            ))
                                        },
                                    )?;
                                }
                                self.validate_nested_calls_in_value(
                                    args,
                                    surface_default_cat_id,
                                    &format!("{path}/args"),
                                    surface_id,
                                    cfg,
                                )?;
                            }
                        } else if cfg.strict_mode {
                            return Err(A2uiError::Validation(Box::new(
                                ValidationErrorDetail::new(
                                    ErrorCode::ValidationFailed,
                                    format!(
                                        "Unrecognized function '{call_name}' in catalog '{}'",
                                        cat.catalog_id
                                    ),
                                )
                                .with_path(path.to_string())
                                .with_surface_id(surface_id.to_string()),
                            )));
                        }
                    } else if let Some(args) = map.get("args") {
                        self.validate_nested_calls_in_value(
                            args,
                            surface_default_cat_id,
                            &format!("{path}/args"),
                            surface_id,
                            cfg,
                        )?;
                    }
                    return Ok(());
                }
                for (k, v) in map {
                    self.validate_nested_calls_in_value(
                        v,
                        surface_default_cat_id,
                        &format!("{path}/{k}"),
                        surface_id,
                        cfg,
                    )?;
                }
            }
            _ => {}
        }
        Ok(())
    }
}
