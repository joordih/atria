use std::collections::BTreeMap;

use serde_json::Value;

use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::protocol::{
    AccessibilityAttributes, CheckRule, ComponentData, is_single_at_key, is_valid_identifier,
    unescape_at_key, validate_and_unescape_dynamic_value, validate_extensions,
};

impl ComponentData {
    pub fn from_json_value(
        raw: &Value,
        path: &str,
        surface_id: Option<&str>,
        catalog_declares_prop: impl Fn(&str, &str) -> bool,
    ) -> Result<Self, A2uiError> {
        let obj = raw.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "Component must be a JSON object",
                )
                .with_path(path.to_string())
            }))
        })?;

        let id_val = obj.get("id").ok_or_else(|| {
            A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "Component missing required 'id' field",
                )
                .with_path(format!("{path}/id"))
            }))
        })?;
        let id = id_val
            .as_str()
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(ValidationErrorDetail {
                    surface_id: surface_id.map(str::to_string),
                    ..ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "Component 'id' must be a string",
                    )
                    .with_path(format!("{path}/id"))
                }))
            })?
            .to_string();
        if !is_valid_identifier(&id) {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    format!("Component id '{id}' must be a valid Unicode identifier (UAX #31)"),
                )
                .with_path(format!("{path}/id"))
                .with_component_id(id)
            })));
        }

        let comp_val = obj.get("component").ok_or_else(|| {
            A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "Component missing required 'component' discriminator",
                )
                .with_path(format!("{path}/component"))
                .with_component_id(id.clone())
            }))
        })?;
        let component = comp_val
            .as_str()
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(ValidationErrorDetail {
                    surface_id: surface_id.map(str::to_string),
                    ..ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "Component 'component' field must be a string",
                    )
                    .with_path(format!("{path}/component"))
                    .with_component_id(id.clone())
                }))
            })?
            .to_string();
        if component == "Surface" {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "'Surface' is a reserved implicit container and cannot appear in components",
                )
                .with_path(format!("{path}/component"))
                .with_component_id(id)
                .with_component(component)
            })));
        }
        if !is_valid_identifier(&component) {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    format!(
                        "Component type '{component}' is not a valid Unicode identifier (UAX #31)"
                    ),
                )
                .with_path(format!("{path}/component"))
                .with_component_id(id)
                .with_component(component)
            })));
        }

        for key in obj.keys() {
            if is_single_at_key(key)
                && !matches!(
                    key.as_str(),
                    "@catalogId" | "@accessibility" | "@metadata" | "@checks"
                )
            {
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                    surface_id: surface_id.map(str::to_string),
                    ..ValidationErrorDetail::new(
                        ErrorCode::InvalidReservedKey,
                        format!("Unknown reserved key '{key}' on component '{id}'"),
                    )
                    .with_path(format!("{path}/{key}"))
                    .with_component_id(id)
                    .with_component(component)
                })));
            }
        }

        for (at_key, bare_key) in [
            ("@catalogId", "catalogId"),
            ("@accessibility", "accessibility"),
            ("@metadata", "metadata"),
            ("@checks", "checks"),
        ] {
            if obj.contains_key(at_key)
                && obj.contains_key(bare_key)
                && !catalog_declares_prop(&component, bare_key)
            {
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                    surface_id: surface_id.map(str::to_string),
                    ..ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!(
                            "Component '{id}' specifies both '{at_key}' and legacy '{bare_key}'"
                        ),
                    )
                    .with_path(format!("{path}/{at_key}"))
                    .with_component_id(id)
                    .with_component(component)
                })));
            }
        }

        let catalog_id_raw = obj.get("@catalogId").or_else(|| {
            (!catalog_declares_prop(&component, "catalogId"))
                .then(|| obj.get("catalogId"))
                .flatten()
        });
        let catalog_id = match catalog_id_raw {
            None => None,
            Some(v) => Some(
                v.as_str()
                    .ok_or_else(|| {
                        A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "'@catalogId' must be a string",
                            )
                            .with_path(format!("{path}/@catalogId"))
                            .with_component_id(id.clone())
                            .with_component(component.clone())
                        }))
                    })?
                    .to_string(),
            ),
        };

        let acc_raw = obj.get("@accessibility").or_else(|| {
            (!catalog_declares_prop(&component, "accessibility"))
                .then(|| obj.get("accessibility"))
                .flatten()
        });
        let accessibility = match acc_raw {
            None => None,
            Some(v) => Some(
                serde_json::from_value::<AccessibilityAttributes>(v.clone()).map_err(|e| {
                    A2uiError::Validation(Box::new(ValidationErrorDetail {
                        surface_id: surface_id.map(str::to_string),
                        ..ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            format!("Invalid @accessibility: {e}"),
                        )
                        .with_path(format!("{path}/@accessibility"))
                        .with_component_id(id.clone())
                        .with_component(component.clone())
                    }))
                })?,
            ),
        };

        let meta_raw = obj.get("@metadata").or_else(|| {
            (!catalog_declares_prop(&component, "metadata"))
                .then(|| obj.get("metadata"))
                .flatten()
        });
        let metadata = match meta_raw {
            None => None,
            Some(v) => {
                let meta_obj = v.as_object().ok_or_else(|| {
                    A2uiError::Validation(Box::new(ValidationErrorDetail {
                        surface_id: surface_id.map(str::to_string),
                        ..ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            "'@metadata' must be an object",
                        )
                        .with_path(format!("{path}/@metadata"))
                        .with_component_id(id.clone())
                        .with_component(component.clone())
                    }))
                })?;
                for mk in meta_obj.keys() {
                    if mk != "extensions" {
                        return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                format!("Unexpected key '{mk}' in @metadata"),
                            )
                            .with_path(format!("{path}/@metadata/{mk}"))
                            .with_component_id(id.clone())
                            .with_component(component.clone())
                        })));
                    }
                }
                if let Some(ext) = meta_obj.get("extensions") {
                    let ext_map = ext.as_object().ok_or_else(|| {
                        A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "'@metadata.extensions' must be an object",
                            )
                            .with_path(format!("{path}/@metadata/extensions"))
                            .with_component_id(id.clone())
                            .with_component(component.clone())
                        }))
                    })?;
                    validate_extensions(
                        ext_map,
                        &format!("{path}/@metadata/extensions"),
                        surface_id,
                    )?;
                }
                Some(v.clone())
            }
        };

        let checks_raw = obj.get("@checks").or_else(|| {
            (!catalog_declares_prop(&component, "checks"))
                .then(|| obj.get("checks"))
                .flatten()
        });
        let checks = match checks_raw {
            None => None,
            Some(v) => {
                let list = serde_json::from_value::<Vec<CheckRule>>(v.clone()).map_err(|e| {
                    A2uiError::Validation(Box::new(ValidationErrorDetail {
                        surface_id: surface_id.map(str::to_string),
                        ..ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            format!("Invalid @checks: {e}"),
                        )
                        .with_path(format!("{path}/@checks"))
                        .with_component_id(id.clone())
                        .with_component(component.clone())
                    }))
                })?;
                for (idx, rule) in list.iter().enumerate() {
                    let is_valid_cond = rule
                        .condition
                        .as_object()
                        .is_some_and(|m| m.contains_key("@path") || m.contains_key("@call"));
                    if !is_valid_cond {
                        return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                            surface_id: surface_id.map(str::to_string),
                            ..ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "CheckRule condition must be a DataBinding or FunctionCall",
                            )
                            .with_path(format!("{path}/@checks/{idx}/condition"))
                            .with_component_id(id.clone())
                            .with_component(component.clone())
                        })));
                    }
                }
                Some(list)
            }
        };

        let mut props = BTreeMap::new();
        for (k, v) in obj {
            if matches!(
                k.as_str(),
                "id" | "component" | "@catalogId" | "@accessibility" | "@metadata" | "@checks"
            ) {
                continue;
            }
            if matches!(
                k.as_str(),
                "catalogId" | "accessibility" | "metadata" | "checks"
            ) && !catalog_declares_prop(&component, k)
            {
                continue;
            }
            let normalized = if k == "children" || k == "action" {
                v.clone()
            } else {
                validate_and_unescape_dynamic_value(v, &format!("{path}/{k}"), surface_id)?
            };
            props.insert(unescape_at_key(k).to_string(), normalized);
        }

        Ok(Self {
            id,
            component,
            catalog_id,
            accessibility,
            metadata,
            checks,
            props,
        })
    }
}
