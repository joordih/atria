use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::catalog::{BASIC_CATALOG_ID, Catalog};
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::limits::ValidationConfig;
use crate::processor::MessageProcessor;
use crate::processor::queries::normalize_renderer_error_path;
use crate::processor::topology::direct_child_ids;
use crate::protocol::{ComponentData, PROTOCOL_VERSION};
use crate::surface::SurfaceModel;

mod nested_calls;
mod report_rules;

impl MessageProcessor {
    pub(super) fn validate_and_merge_components(
        &self,
        surface: &mut SurfaceModel,
        raw_components: &[Value],
        path_prefix: &str,
        cfg: &ValidationConfig,
    ) -> Result<(), A2uiError> {
        let surface_id = surface.surface_id().to_string();
        let surface_default_cat_id = surface.catalog_id().map(str::to_string);
        let mut batch_ids = BTreeSet::new();
        let mut comp_paths: BTreeMap<String, String> = BTreeMap::new();
        let mut parsed_items = Vec::with_capacity(raw_components.len());

        for (idx, raw) in raw_components.iter().enumerate() {
            let item_path = format!("{path_prefix}/{idx}");
            let comp_type_hint = raw
                .get("component")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let default_declares_catalog_id = surface_default_cat_id
                .as_deref()
                .and_then(|id| self.catalogs.get(id))
                .and_then(|c| c.components.get(comp_type_hint))
                .is_some_and(|spec| spec.declared_properties.contains("catalogId"));
            let comp_cat_hint = raw
                .get("@catalogId")
                .and_then(Value::as_str)
                .or_else(|| {
                    (!default_declares_catalog_id)
                        .then(|| raw.get("catalogId").and_then(Value::as_str))
                        .flatten()
                })
                .or(surface_default_cat_id.as_deref())
                .unwrap_or(BASIC_CATALOG_ID);

            let comp = ComponentData::from_json_value(
                raw,
                &item_path,
                Some(&surface_id),
                |comp_name, prop_name| {
                    if prop_name == "catalogId" {
                        return surface_default_cat_id
                            .as_deref()
                            .and_then(|id| self.catalogs.get(id))
                            .and_then(|c| c.components.get(comp_name))
                            .is_some_and(|spec| spec.declared_properties.contains("catalogId"));
                    }
                    self.catalogs
                        .get(comp_cat_hint)
                        .and_then(|c| c.components.get(comp_name))
                        .is_some_and(|spec| spec.declared_properties.contains(prop_name))
                },
            )?;

            if !batch_ids.insert(comp.id.clone()) {
                return Err(A2uiError::Integrity {
                    message: format!("Duplicate component ID '{}' in batch", comp.id),
                    surface_id: Some(surface_id),
                    path: Some(format!("{item_path}/id")),
                });
            }

            let cat_id = comp
                .catalog_id
                .as_deref()
                .or(surface_default_cat_id.as_deref())
                .ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogNotFound,
                    message: format!(
                        "Component '{}' has no @catalogId and surface '{}' has no default catalogId",
                        comp.id, surface_id
                    ),
                    surface_id: Some(surface_id.clone()),
                })?;

            let cat = self
                .catalogs
                .get(cat_id)
                .ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogNotFound,
                    message: format!(
                        "Catalog not found: '{cat_id}' (for component '{}')",
                        comp.id
                    ),
                    surface_id: Some(surface_id.clone()),
                })?;

            if !surface.allows_catalog(&cat.catalog_id) {
                return Err(A2uiError::Catalog {
                    code: ErrorCode::CatalogNotFound,
                    message: format!(
                        "Catalog '{cat_id}' is not available on surface '{surface_id}'"
                    ),
                    surface_id: Some(surface_id),
                });
            }

            if cat.protocol_version != PROTOCOL_VERSION {
                return Err(A2uiError::Catalog {
                    code: ErrorCode::CatalogNotFound,
                    message: format!(
                        "Catalog '{cat_id}' has incompatible protocolVersion '{}'",
                        cat.protocol_version
                    ),
                    surface_id: Some(surface_id),
                });
            }

            let rel_item_path = normalize_renderer_error_path(&item_path);
            comp_paths.insert(comp.id.clone(), rel_item_path.clone());

            if cat.components.contains_key(&comp.component) {
                let raw_for_schema = prepare_raw_component_for_schema(
                    raw,
                    cat,
                    &comp.component,
                    default_declares_catalog_id,
                );
                self.validate_nested_calls_in_value(
                    &raw_for_schema,
                    surface_default_cat_id.as_deref(),
                    &rel_item_path,
                    &surface_id,
                    cfg,
                )?;
                cat.validate_component(
                    &comp.component,
                    &raw_for_schema,
                    &rel_item_path,
                    Some(&surface_id),
                )?;
                self.validate_report_specific_rules(&comp, cat_id, &rel_item_path, &surface_id)?;
            } else {
                self.validate_nested_calls_in_value(
                    raw,
                    surface_default_cat_id.as_deref(),
                    &rel_item_path,
                    &surface_id,
                    cfg,
                )?;
                if !cfg.allow_unknown_elements {
                    return Err(A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            format!(
                                "Unknown component type '{}' in catalog '{}'",
                                comp.component, cat.catalog_id
                            ),
                        )
                        .with_path(format!("{rel_item_path}/component"))
                        .with_surface_id(surface_id)
                        .with_component_id(comp.id)
                        .with_component(comp.component),
                    )));
                }
            }

            parsed_items.push((item_path, comp));
        }

        for (_, comp) in parsed_items {
            surface.components_mut().insert(comp.id.clone(), comp);
        }

        if self.enforce_limits
            && surface.components().len() > self.limits.max_components_per_surface
        {
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Surface '{surface_id}' exceeds max_components_per_surface limit ({})",
                        self.limits.max_components_per_surface
                    ),
                )
                .with_path(normalize_renderer_error_path(path_prefix))
                .with_surface_id(surface_id)
                .with_hint(
                    "Paginate, aggregate, or split content into multiple surfaces.".to_string(),
                ),
            )));
        }

        let rel_prefix = normalize_renderer_error_path(path_prefix);

        self.check_surface_composition(surface, &rel_prefix, &comp_paths)?;

        Self::check_index_scopes(surface, &rel_prefix)?;

        if cfg.check_topology {
            self.check_surface_topology(surface, cfg, &rel_prefix, &comp_paths)?;
        }

        Ok(())
    }

    fn check_index_scopes(surface: &SurfaceModel, path_prefix: &str) -> Result<(), A2uiError> {
        let mut template_scoped = BTreeSet::new();
        let mut queue = Vec::new();
        for comp in surface.components().values() {
            if let Some(children) = comp.props.get("children").and_then(Value::as_object)
                && let Some(tpl_id) = children.get("componentId").and_then(Value::as_str)
                && template_scoped.insert(tpl_id.to_string())
            {
                queue.push(tpl_id.to_string());
            }
        }
        while let Some(cid) = queue.pop() {
            if let Some(comp) = surface.components().get(&cid) {
                for child_id in direct_child_ids(comp) {
                    if template_scoped.insert(child_id.clone()) {
                        queue.push(child_id);
                    }
                }
            }
        }
        for (cid, comp) in surface.components() {
            if template_scoped.contains(cid) {
                continue;
            }
            let val = comp.to_json_value();
            if contains_index_call(&val) {
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::ValidationFailed, "@index function can only be evaluated inside a collection template iteration scope.").with_path(path_prefix.to_string()).with_surface_id(surface.surface_id().to_string()).with_component_id(cid.clone()).with_component(comp.component.clone()))));
            }
        }
        Ok(())
    }
}

fn prepare_raw_component_for_schema(
    raw: &Value,
    cat: &Catalog,
    comp_name: &str,
    default_declares_catalog_id: bool,
) -> Value {
    let Some(obj) = raw.as_object() else {
        return raw.clone();
    };
    let declared = cat
        .components
        .get(comp_name)
        .map(|s| &s.declared_properties);
    let mut out = Map::new();
    for (k, v) in obj {
        let is_declared = if k == "catalogId" {
            default_declares_catalog_id
        } else {
            declared.is_some_and(|d| d.contains(k))
        };
        match k.as_str() {
            "@catalogId" if !default_declares_catalog_id => {}
            "catalogId" if !is_declared => {}
            "accessibility" | "metadata" | "checks" if !is_declared => {
                out.insert(format!("@{k}"), v.clone());
            }
            _ => {
                out.insert(k.clone(), v.clone());
            }
        }
    }
    Value::Object(out)
}

fn contains_index_call(val: &Value) -> bool {
    match val {
        Value::Array(arr) => arr.iter().any(contains_index_call),
        Value::Object(map) => {
            if map.get("@call").and_then(Value::as_str) == Some("@index") {
                return true;
            }
            map.values().any(contains_index_call)
        }
        _ => false,
    }
}
