use std::collections::BTreeMap;
use std::sync::Arc;

use jsonschema::{Resource, Retrieve, Uri};
use serde_json::{Value, json};

use crate::catalog::refs::percent_encode_refs;
use crate::catalog::{COMMON_TYPES_V1_JSON, Catalog};
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};

impl Catalog {
    pub(super) fn compile_validators(&mut self) -> Result<(), A2uiError> {
        let mut bundled = self.validation_schema()?;
        use_shallow_function_call_schema(&mut bundled);
        percent_encode_refs(&mut bundled);

        let common_resource =
            Resource::from_contents(bundled.clone()).map_err(|e| A2uiError::Catalog {
                code: ErrorCode::CatalogError,
                message: format!("Failed to register validation schema resource: {e}"),
                surface_id: None,
            })?;

        let bundled_components = bundled
            .get("components")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        for (name, comp_schema) in bundled_components {
            let mut root_schema = comp_schema.as_object().cloned().unwrap_or_default();
            if let Some(props_obj) = root_schema
                .get_mut("properties")
                .and_then(Value::as_object_mut)
                && !props_obj.is_empty()
            {
                props_obj
                    .entry("@accessibility".to_string())
                    .or_insert_with(|| json!({ "type": "object" }));
                props_obj
                    .entry("@metadata".to_string())
                    .or_insert_with(|| json!({ "type": "object" }));
                if !root_schema.contains_key("additionalProperties")
                    && !root_schema.contains_key("unevaluatedProperties")
                {
                    root_schema.insert("unevaluatedProperties".to_string(), Value::Bool(false));
                }
            }
            if let Some(defs) = bundled.get("$defs") {
                root_schema.insert("$defs".to_string(), defs.clone());
            }
            if let Some(comps) = bundled.get("components") {
                root_schema.insert("components".to_string(), comps.clone());
            }
            if let Some(fns) = bundled.get("functions") {
                root_schema.insert("functions".to_string(), fns.clone());
            }
            let val = jsonschema::options()
                .with_draft(jsonschema::Draft::Draft202012)
                .with_retriever(OfflineRetriever::with_common_types(
                    Some(&bundled),
                    Some(&self.catalog_id),
                ))
                .with_resource(self.catalog_id.clone(), common_resource.clone())
                .build(&Value::Object(root_schema))
                .map_err(|e| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Failed to compile schema for component '{name}': {e}"),
                    surface_id: None,
                })?;
            self.component_validators.insert(name, Arc::new(val));
        }

        let bundled_fns = bundled
            .get("functions")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        for (name, fn_schema) in bundled_fns {
            if let Some(args_schema) = fn_schema
                .get("properties")
                .and_then(Value::as_object)
                .and_then(|p| p.get("args"))
            {
                let mut root_schema = args_schema.as_object().cloned().unwrap_or_default();
                if let Some(defs) = bundled.get("$defs") {
                    root_schema.insert("$defs".to_string(), defs.clone());
                }
                if let Some(fns) = bundled.get("functions") {
                    root_schema.insert("functions".to_string(), fns.clone());
                }
                let val = jsonschema::options()
                    .with_draft(jsonschema::Draft::Draft202012)
                    .with_retriever(OfflineRetriever::with_common_types(
                        Some(&bundled),
                        Some(&self.catalog_id),
                    ))
                    .build(&Value::Object(root_schema))
                    .map_err(|e| A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!(
                            "Failed to compile args schema for function '{name}': {e}"
                        ),
                        surface_id: None,
                    })?;
                self.function_args_validators.insert(name, Arc::new(val));
            }
        }

        Ok(())
    }

    pub fn validate_component(
        &self,
        component_type: &str,
        raw_component: &Value,
        path: &str,
        surface_id: Option<&str>,
    ) -> Result<(), A2uiError> {
        let validator = self
            .component_validators
            .get(component_type)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(ValidationErrorDetail {
                    surface_id: surface_id.map(str::to_string),
                    component_id: raw_component
                        .get("id")
                        .and_then(Value::as_str)
                        .map(str::to_string),
                    ..ValidationErrorDetail::new(
                        ErrorCode::UnknownComponentType,
                        format!(
                            "Unknown component type '{component_type}' in catalog '{}'",
                            self.catalog_id
                        ),
                    )
                    .with_path(format!("{path}/component"))
                    .with_component(component_type.to_string())
                }))
            })?;

        let errs: Vec<_> = validator.iter_errors(raw_component).collect();
        let chosen = errs
            .iter()
            .find(|e| {
                let s = e.to_string();
                s.contains("was unexpected") || s.contains("were unexpected")
            })
            .or_else(|| errs.first());
        if let Some(err) = chosen {
            let err_msg_str = err.to_string();
            let p = err.instance_path.to_string();
            let has_all_of = self
                .components
                .get(component_type)
                .and_then(|s| s.raw_schema.as_object())
                .is_some_and(|o| o.contains_key("allOf"));
            let mut err_path = if p.is_empty() {
                path.to_string()
            } else {
                format!("{path}{p}")
            };
            if p.is_empty()
                && !has_all_of
                && (err_msg_str.contains("were unexpected")
                    || err_msg_str.contains("was unexpected"))
            {
                if let Some(start) = err_msg_str.find("('")
                    && let Some(rest) = err_msg_str.get(start + 2..)
                    && let Some(end) = rest.find('\'')
                {
                    let extra_key = &rest[..end];
                    err_path = format!("{err_path}/{extra_key}");
                }
            } else if p.is_empty()
                && err_msg_str.contains("is a required property")
                && let Some(start) = err_msg_str.find('"')
                && let Some(rest) = err_msg_str.get(start + 1..)
                && let Some(end) = rest.find('"')
            {
                let req_key = &rest[..end];
                err_path = format!("{err_path}/{req_key}");
            }
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                component_id: raw_component
                    .get("id")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    format!("Component '{component_type}' schema error: {err_msg_str}"),
                )
                .with_path(err_path)
                .with_component(component_type.to_string())
            })));
        }
        Ok(())
    }

    pub fn validate_function_args(&self, fn_name: &str, args: &Value) -> Result<(), A2uiError> {
        let Some(validator) = self.function_args_validators.get(fn_name) else {
            return Ok(());
        };
        if let Some(err) = validator.iter_errors(args).next() {
            let p = err.instance_path.to_string();
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::InvalidFunctionCall,
                    format!("Invalid arguments for function '{fn_name}' at '{p}': {err}"),
                )
                .with_path(p),
            )));
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub fn check_composition(
        &self,
        parent_id: &str,
        parent_type: &str,
        parent_catalog: Option<&Self>,
        child_id: &str,
        child_type: &str,
        child_catalog: Option<&Self>,
        surface_id: &str,
        child_component_path: &str,
        child_ref_path: &str,
    ) -> Result<(), A2uiError> {
        if let Some(p_cat) = parent_catalog
            && let Some(p_spec) = p_cat.components.get(parent_type)
            && let Some(allowed) = &p_spec.allowed_children
            && !allowed.iter().any(|c| c == child_type)
        {
            let allowed_fmt: Vec<String> = allowed.iter().map(|s| format!("'{s}'")).collect();
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::UnallowedChild, format!(
                    "Container '{parent_id}' ({parent_type}) cannot contain child '{child_id}' ({child_type}). Allowed children: [{}].",
                    allowed_fmt.join(", ")
                )).with_path(child_ref_path.to_string()).with_surface_id(surface_id.to_string()).with_component_id(child_id.to_string()).with_component(child_type.to_string()))));
        }
        if let Some(c_cat) = child_catalog
            && let Some(c_spec) = c_cat.components.get(child_type)
            && let Some(allowed) = &c_spec.allowed_parents
            && !allowed.iter().any(|p| p == parent_type)
        {
            let allowed_fmt: Vec<String> = allowed.iter().map(|s| format!("'{s}'")).collect();
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::UnallowedParent, format!(
                    "Component '{child_id}' ({child_type}) cannot be placed under parent '{parent_id}' ({parent_type}). Allowed parents: [{}].",
                    allowed_fmt.join(", ")
                )).with_path(child_component_path.to_string()).with_surface_id(surface_id.to_string()).with_component_id(child_id.to_string()).with_component(child_type.to_string()))));
        }
        Ok(())
    }
}

struct OfflineRetriever {
    resources: BTreeMap<String, Value>,
}

impl OfflineRetriever {
    fn with_common_types(catalog_doc: Option<&Value>, catalog_id: Option<&str>) -> Self {
        let mut resources = BTreeMap::new();
        if let Ok(common) = serde_json::from_str::<Value>(COMMON_TYPES_V1_JSON) {
            resources.insert(
                "https://a2ui.org/specification/v1_0/common_types.json".to_string(),
                common.clone(),
            );
            resources.insert(
                "https://a2ui.org/specification/v1_0/catalogs/basic/common_types.json".to_string(),
                common.clone(),
            );
            resources.insert("common_types.json".to_string(), common);
        }
        if let Some(doc) = catalog_doc {
            resources.insert("catalog.json".to_string(), doc.clone());
            if let Some(id) = catalog_id {
                resources.insert(id.to_string(), doc.clone());
            }
            if let Some(id) = doc.get("$id").and_then(Value::as_str) {
                resources.insert(id.to_string(), doc.clone());
            }
        }
        Self { resources }
    }
}

impl Retrieve for OfflineRetriever {
    fn retrieve(
        &self,
        uri: &Uri<String>,
    ) -> Result<Value, Box<dyn std::error::Error + Send + Sync>> {
        let s = uri.as_str();
        if let Some(val) = self.resources.get(s) {
            return Ok(val.clone());
        }
        if (s.ends_with("/common_types.json") || s.ends_with("common_types.json"))
            && let Some(val) = self.resources.get("common_types.json")
        {
            return Ok(val.clone());
        }
        if (s.ends_with("/catalog.json") || s == "catalog.json")
            && let Some(val) = self.resources.get("catalog.json")
        {
            return Ok(val.clone());
        }
        Err(format!("External schema reference '{s}' cannot be fetched over network").into())
    }
}

fn use_shallow_function_call_schema(bundled: &mut Value) {
    if let Some(defs) = bundled.get_mut("$defs").and_then(Value::as_object_mut)
        && defs.contains_key("FunctionCall")
    {
        defs.insert(
            "FunctionCall".to_string(),
            json!({
                "type": "object",
                "properties": {
                    "@call": { "type": "string", "minLength": 1 },
                    "catalogId": { "type": "string" },
                    "args": { "type": "object" }
                },
                "required": ["@call"],
                "additionalProperties": false
            }),
        );
    }
}
