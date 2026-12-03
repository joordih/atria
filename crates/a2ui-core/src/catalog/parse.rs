use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::catalog::refs::{check_disallowed_external_refs, collect_union_refs};
use crate::catalog::{AllowedCallers, Catalog, CatalogComponentSpec, CatalogFunctionSpec};
use crate::error::{A2uiError, ErrorCode};
use crate::protocol::{PROTOCOL_VERSION, is_valid_identifier, validate_extensions};

impl Catalog {
    pub fn from_json(mut doc: Value, override_catalog_id: Option<&str>) -> Result<Self, A2uiError> {
        let catalog_id = {
            let obj = doc.as_object_mut().ok_or_else(|| A2uiError::Catalog {
                code: ErrorCode::CatalogError,
                message: "Catalog document must be a JSON object".to_string(),
                surface_id: None,
            })?;

            if let Some(cid) = override_catalog_id {
                obj.insert("catalogId".to_string(), Value::String(cid.to_string()));
            }

            obj.get("catalogId")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: "catalog_id must be provided or exist in catalog schema".to_string(),
                    surface_id: None,
                })?
                .to_string()
        };

        check_disallowed_external_refs(&doc)?;

        let obj = doc.as_object().ok_or_else(|| A2uiError::Catalog {
            code: ErrorCode::CatalogError,
            message: "Catalog document must be a JSON object".to_string(),
            surface_id: None,
        })?;

        let protocol_version = obj
            .get("protocolVersion")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL_VERSION)
            .to_string();
        let title = obj.get("title").and_then(Value::as_str).map(str::to_string);
        let description = obj
            .get("description")
            .and_then(Value::as_str)
            .map(str::to_string);
        let instructions = obj
            .get("instructions")
            .and_then(Value::as_str)
            .map(str::to_string);
        let metadata = obj.get("metadata").cloned();

        if let Some(meta_val) = &metadata
            && !meta_val.is_object()
        {
            return Err(A2uiError::Catalog {
                code: ErrorCode::CatalogError,
                message: "Catalog metadata must be an object".to_string(),
                surface_id: None,
            });
        }

        let defs = obj
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let union_allowed_components = collect_union_refs(&defs, "anyComponent", "#/components/");
        let union_allowed_functions = collect_union_refs(&defs, "anyFunction", "#/functions/");

        let mut components = BTreeMap::new();
        if let Some(comp_map) = obj.get("components").and_then(Value::as_object) {
            for (name, schema) in comp_map {
                if name == "Surface" {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: "Catalog cannot define reserved 'Surface' component".to_string(),
                        surface_id: None,
                    });
                }
                if !is_valid_identifier(name) {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!("Invalid UAX #31 component identifier: '{name}'"),
                        surface_id: None,
                    });
                }
                let schema_obj = schema.as_object().ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Component '{name}' schema must be an object"),
                    surface_id: None,
                })?;
                if schema_obj.contains_key("anyOf") || schema_obj.contains_key("oneOf") {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!(
                            "Component '{name}' schema cannot use root-level 'anyOf' or 'oneOf'"
                        ),
                        surface_id: None,
                    });
                }

                let comp_desc = schema_obj
                    .get("description")
                    .and_then(Value::as_str)
                    .map(str::to_string);
                if let Some(comp_meta) = schema_obj.get("metadata")
                    && let Some(ext) = comp_meta.get("extensions").and_then(Value::as_object)
                {
                    validate_extensions(
                        ext,
                        &format!("/components/{name}/metadata/extensions"),
                        None,
                    )?;
                }
                let allowed_parents = parse_string_array_opt(schema_obj.get("allowedParents"))?;
                let allowed_children = parse_string_array_opt(schema_obj.get("allowedChildren"))?;
                let (declared_properties, has_checkable) = collect_declared_properties(schema_obj);

                for prop_name in &declared_properties {
                    if !matches!(
                        prop_name.as_str(),
                        "@catalogId" | "@accessibility" | "@metadata" | "@checks"
                    ) && !is_valid_identifier(prop_name)
                    {
                        return Err(A2uiError::Catalog {
                            code: ErrorCode::CatalogError,
                            message: format!(
                                "Invalid UAX #31 property identifier '{prop_name}' on component '{name}'"
                            ),
                            surface_id: None,
                        });
                    }
                }

                if let Some(allowed) = &union_allowed_components
                    && !allowed.contains(name)
                {
                    continue;
                }

                components.insert(
                    name.clone(),
                    CatalogComponentSpec {
                        name: name.clone(),
                        description: comp_desc,
                        allowed_parents,
                        allowed_children,
                        raw_schema: schema.clone(),
                        declared_properties,
                        has_checkable,
                    },
                );
            }
        }

        let mut functions = BTreeMap::new();
        if let Some(fn_map) = obj.get("functions").and_then(Value::as_object) {
            for (name, schema) in fn_map {
                if !is_valid_identifier(name) {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!("Invalid UAX #31 function identifier: '{name}'"),
                        surface_id: None,
                    });
                }
                let schema_obj = schema.as_object().ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Function '{name}' schema must be an object"),
                    surface_id: None,
                })?;
                let return_type = schema_obj
                    .get("returnType")
                    .and_then(Value::as_str)
                    .unwrap_or("any")
                    .to_string();
                let allowed_callers = match schema_obj
                    .get("allowedCallers")
                    .and_then(Value::as_str)
                    .unwrap_or("rendererOnly")
                {
                    "rendererOnly" => AllowedCallers::RendererOnly,
                    "agentOnly" => AllowedCallers::AgentOnly,
                    "rendererOrAgent" => AllowedCallers::RendererOrAgent,
                    other => {
                        return Err(A2uiError::Catalog {
                            code: ErrorCode::CatalogError,
                            message: format!(
                                "Function '{name}' has invalid allowedCallers '{other}'"
                            ),
                            surface_id: None,
                        });
                    }
                };
                let requires_user_activation = schema_obj
                    .get("requiresUserActivation")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if requires_user_activation && allowed_callers != AllowedCallers::RendererOnly {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!(
                            "Function '{name}' with requiresUserActivation=true must have allowedCallers='rendererOnly'"
                        ),
                        surface_id: None,
                    });
                }
                let args_schema = schema_obj
                    .get("properties")
                    .and_then(Value::as_object)
                    .and_then(|p| p.get("args"))
                    .cloned();

                if let Some(arg_props) = args_schema
                    .as_ref()
                    .and_then(|a| a.get("properties"))
                    .and_then(Value::as_object)
                {
                    for arg_name in arg_props.keys() {
                        if !is_valid_identifier(arg_name) {
                            return Err(A2uiError::Catalog {
                                code: ErrorCode::CatalogError,
                                message: format!(
                                    "Invalid UAX #31 argument identifier '{arg_name}' on function '{name}'"
                                ),
                                surface_id: None,
                            });
                        }
                    }
                }
                if let Some(param_obj) = schema_obj.get("parameters").and_then(Value::as_object) {
                    let param_props = param_obj
                        .get("properties")
                        .and_then(Value::as_object)
                        .unwrap_or(param_obj);
                    for arg_name in param_props.keys() {
                        if !is_valid_identifier(arg_name) {
                            return Err(A2uiError::Catalog {
                                code: ErrorCode::CatalogError,
                                message: format!(
                                    "Invalid UAX #31 argument identifier '{arg_name}' on function '{name}'"
                                ),
                                surface_id: None,
                            });
                        }
                    }
                }

                if let Some(allowed) = &union_allowed_functions
                    && !allowed.contains(name)
                {
                    continue;
                }

                functions.insert(
                    name.clone(),
                    CatalogFunctionSpec {
                        name: name.clone(),
                        description: schema_obj
                            .get("description")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        return_type,
                        allowed_callers,
                        requires_user_activation,
                        raw_schema: schema.clone(),
                        args_schema,
                    },
                );
            }
        }

        let mut catalog = Self {
            catalog_id,
            protocol_version,
            title,
            description,
            instructions,
            metadata,
            components,
            functions,
            defs,
            raw_document: doc,
            component_validators: BTreeMap::new(),
            function_args_validators: BTreeMap::new(),
        };
        catalog.compile_validators()?;
        Ok(catalog)
    }
}

fn parse_string_array_opt(value: Option<&Value>) -> Result<Option<Vec<String>>, A2uiError> {
    let Some(val) = value else {
        return Ok(None);
    };
    let arr = val.as_array().ok_or_else(|| A2uiError::Catalog {
        code: ErrorCode::CatalogError,
        message: "allowedParents/allowedChildren must be an array of strings".to_string(),
        surface_id: None,
    })?;
    let mut out = Vec::with_capacity(arr.len());
    for item in arr {
        let s = item.as_str().ok_or_else(|| A2uiError::Catalog {
            code: ErrorCode::CatalogError,
            message: "allowedParents/allowedChildren entries must be strings".to_string(),
            surface_id: None,
        })?;
        out.push(s.to_string());
    }
    Ok(Some(out))
}

fn collect_declared_properties(schema_obj: &Map<String, Value>) -> (BTreeSet<String>, bool) {
    let mut props = BTreeSet::new();
    let mut has_checkable = false;
    collect_props_recursive(schema_obj, &mut props, &mut has_checkable);
    (props, has_checkable)
}

fn collect_props_recursive(
    schema_obj: &Map<String, Value>,
    props: &mut BTreeSet<String>,
    has_checkable: &mut bool,
) {
    if let Some(p) = schema_obj.get("properties").and_then(Value::as_object) {
        let has_inline_id = p.contains_key("id");
        for (k, v) in p {
            if is_standard_inline_envelope_prop(k, v, has_inline_id) {
                continue;
            }
            props.insert(k.clone());
        }
    }
    for combiner in ["allOf", "oneOf", "anyOf"] {
        if let Some(arr) = schema_obj.get(combiner).and_then(Value::as_array) {
            for branch in arr {
                if let Some(obj) = branch.as_object() {
                    if obj
                        .get("$ref")
                        .and_then(Value::as_str)
                        .is_some_and(|r| r.ends_with("#/$defs/Checkable"))
                    {
                        *has_checkable = true;
                    }
                    collect_props_recursive(obj, props, has_checkable);
                }
            }
        }
    }
}

fn is_standard_inline_envelope_prop(key: &str, prop_schema: &Value, has_inline_id: bool) -> bool {
    if !has_inline_id {
        return false;
    }
    let Some(obj) = prop_schema.as_object() else {
        return false;
    };
    match key {
        "catalogId" => obj.get("type").and_then(Value::as_str) == Some("string") && obj.len() <= 2,
        "metadata" => {
            if obj.get("type").and_then(Value::as_str) != Some("object") {
                return false;
            }
            if let Some(sub) = obj.get("properties").and_then(Value::as_object) {
                sub.len() == 1 && sub.contains_key("extensions")
            } else {
                false
            }
        }
        "accessibility" => obj
            .get("$ref")
            .and_then(Value::as_str)
            .is_some_and(|r| r.ends_with("#/$defs/AccessibilityAttributes")),
        _ => false,
    }
}
