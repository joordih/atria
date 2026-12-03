use std::collections::BTreeSet;

use serde_json::{Map, Value, json};

use crate::catalog::refs::{annotate_ref_descriptions, collect_local_def_refs, rewrite_refs_local};
use crate::catalog::{COMMON_TYPES_V1_JSON, Catalog};
use crate::error::{A2uiError, ErrorCode};

impl Catalog {
    pub fn validation_schema(&self) -> Result<Value, A2uiError> {
        let common: Value =
            serde_json::from_str(COMMON_TYPES_V1_JSON).map_err(|e| A2uiError::Catalog {
                code: ErrorCode::CatalogError,
                message: format!("Failed to parse common_types.json: {e}"),
                surface_id: None,
            })?;

        let common_defs = common
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let id_prop_schema = common_defs
            .get("ComponentCommon")
            .and_then(Value::as_object)
            .and_then(|c| c.get("properties"))
            .and_then(Value::as_object)
            .and_then(|p| p.get("id"))
            .map(rewrite_refs_local);

        let mut components_out = Map::new();
        let mut any_comp_refs = Vec::new();
        let mut comp_names: Vec<String> = self
            .raw_document
            .get("components")
            .and_then(Value::as_object)
            .map_or_default(|m| {
                m.keys()
                    .filter(|k| self.components.contains_key(*k))
                    .cloned()
                    .collect()
            });
        for k in self.components.keys() {
            if !comp_names.contains(k) {
                comp_names.push(k.clone());
            }
        }
        for name in &comp_names {
            let spec = &self.components[name];
            let mut comp_schema = spec.raw_schema.clone();
            flatten_component_for_validation(
                name,
                &mut comp_schema,
                &common_defs,
                &self.defs,
                id_prop_schema.as_ref(),
            );
            comp_schema = rewrite_refs_local(&comp_schema);
            components_out.insert(name.clone(), comp_schema);
            any_comp_refs.push(json!({ "$ref": format!("#/components/{name}") }));
        }

        let mut fn_out = Map::new();
        let mut any_fn_refs = Vec::new();
        let mut fn_names: Vec<String> = self
            .raw_document
            .get("functions")
            .and_then(Value::as_object)
            .map_or_default(|m| {
                m.keys()
                    .filter(|k| self.functions.contains_key(*k))
                    .cloned()
                    .collect()
            });
        for k in self.functions.keys() {
            if !fn_names.contains(k) {
                fn_names.push(k.clone());
            }
        }
        for name in &fn_names {
            let spec = &self.functions[name];
            fn_out.insert(name.clone(), rewrite_refs_local(&spec.raw_schema));
            any_fn_refs.push(json!({ "$ref": format!("#/functions/{name}") }));
        }

        let mut all_local_defs = Map::new();
        for (k, v) in &common_defs {
            if k != "ComponentCommon" && k != "Surface" && k != "Checkable" {
                all_local_defs.insert(k.clone(), rewrite_refs_local(v));
            }
        }
        for (k, v) in &self.defs {
            if k != "anyComponent" && k != "anyFunction" {
                all_local_defs.insert(k.clone(), rewrite_refs_local(v));
            }
        }

        let mut referenced = BTreeSet::new();
        let mut queue: Vec<String> = Vec::new();
        for v in components_out.values().chain(fn_out.values()) {
            collect_local_def_refs(v, &mut queue);
        }
        while let Some(def_name) = queue.pop() {
            if referenced.insert(def_name.clone())
                && let Some(def_val) = all_local_defs.get(&def_name)
            {
                collect_local_def_refs(def_val, &mut queue);
            }
        }

        let mut defs_out = Map::new();
        for def_name in &referenced {
            if let Some(v) = all_local_defs.get(def_name) {
                defs_out.insert(def_name.clone(), v.clone());
            }
        }
        defs_out.insert(
            "anyComponent".to_string(),
            if any_comp_refs.is_empty() {
                json!({ "not": {} })
            } else {
                json!({
                    "oneOf": any_comp_refs,
                    "discriminator": { "propertyName": "component" }
                })
            },
        );
        defs_out.insert(
            "anyFunction".to_string(),
            if any_fn_refs.is_empty() {
                json!({ "not": {} })
            } else {
                json!({ "oneOf": any_fn_refs })
            },
        );

        let mut root = Map::new();
        root.insert(
            "$schema".to_string(),
            Value::String("https://json-schema.org/draft/2020-12/schema".to_string()),
        );
        root.insert(
            "catalogId".to_string(),
            Value::String(self.catalog_id.clone()),
        );
        root.insert(
            "protocolVersion".to_string(),
            Value::String(self.protocol_version.clone()),
        );
        if let Some(instr) = &self.instructions {
            root.insert("instructions".to_string(), Value::String(instr.clone()));
        }
        if !components_out.is_empty() {
            root.insert("components".to_string(), Value::Object(components_out));
        }
        if !fn_out.is_empty() {
            root.insert("functions".to_string(), Value::Object(fn_out));
        }
        root.insert("$defs".to_string(), Value::Object(defs_out));
        let mut val = Value::Object(root);
        let common_only_defs: Map<String, Value> = common_defs
            .iter()
            .filter(|(k, _)| !self.defs.contains_key(*k))
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        annotate_ref_descriptions(&mut val, &common_only_defs);
        Ok(val)
    }
}

fn flatten_component_for_validation(
    comp_name: &str,
    comp_schema: &mut Value,
    common_defs: &Map<String, Value>,
    local_defs: &Map<String, Value>,
    id_prop_schema: Option<&Value>,
) {
    let Some(obj) = comp_schema.as_object_mut() else {
        return;
    };
    obj.remove("allowedParents");
    obj.remove("allowedChildren");
    obj.remove("metadata");

    if let Some(Value::Array(all_of)) = obj.remove("allOf") {
        let mut merged_props = obj
            .get("properties")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let mut merged_req = obj
            .get("required")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut leftover_all_of = Vec::new();
        for item in all_of {
            if let Some(raw_branch) = item.as_object()
                && let Some(item_obj) = resolve_mixin_branch(raw_branch, common_defs, local_defs)
            {
                let is_component_common = raw_branch
                    .get("$ref")
                    .and_then(Value::as_str)
                    .is_some_and(|r| r.ends_with("#/$defs/ComponentCommon"));
                if let Some(p) = item_obj.get("properties").and_then(Value::as_object) {
                    for (k, v) in p {
                        if is_component_common && k == "@catalogId" {
                            continue;
                        }
                        merged_props.insert(k.clone(), v.clone());
                    }
                }
                if let Some(r) = item_obj.get("required").and_then(Value::as_array) {
                    for req in r {
                        if !merged_req.contains(req) {
                            merged_req.push(req.clone());
                        }
                    }
                }
                if let Some(ap) = item_obj.get("additionalProperties")
                    && ap == &Value::Bool(false)
                {
                    obj.entry("unevaluatedProperties".to_string())
                        .or_insert_with(|| Value::Bool(false));
                }
                if let Some(up) = item_obj.get("unevaluatedProperties") {
                    obj.entry("unevaluatedProperties".to_string())
                        .or_insert_with(|| up.clone());
                }
                for comb in ["oneOf", "anyOf", "allOf"] {
                    if let Some(sub) = item_obj.get(comb) {
                        let mut m = Map::new();
                        m.insert(comb.to_string(), sub.clone());
                        leftover_all_of.push(Value::Object(m));
                    }
                }
            }
        }
        if !leftover_all_of.is_empty() {
            obj.insert("allOf".to_string(), Value::Array(leftover_all_of));
        }
        obj.insert("properties".to_string(), Value::Object(merged_props));
        if !merged_req.is_empty() {
            obj.insert("required".to_string(), Value::Array(merged_req));
        }
    }

    let props = obj
        .entry("properties".to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    if let Some(p_map) = props.as_object_mut() {
        p_map
            .entry("component".to_string())
            .or_insert_with(|| json!({ "const": comp_name }));
        if !p_map.contains_key("id")
            && let Some(id_s) = id_prop_schema
        {
            p_map.insert("id".to_string(), id_s.clone());
        }
    }
    let req = obj
        .entry("required".to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    if let Some(arr) = req.as_array_mut() {
        if !arr.iter().any(|v| v.as_str() == Some("id")) {
            arr.push(Value::String("id".to_string()));
        }
        if !arr.iter().any(|v| v.as_str() == Some("component")) {
            arr.push(Value::String("component".to_string()));
        }
    }
    obj.entry("type".to_string())
        .or_insert_with(|| Value::String("object".to_string()));
}

fn resolve_mixin_branch<'a>(
    branch: &'a Map<String, Value>,
    common_defs: &'a Map<String, Value>,
    local_defs: &'a Map<String, Value>,
) -> Option<&'a Map<String, Value>> {
    if let Some(r) = branch.get("$ref").and_then(Value::as_str) {
        if let Some((_, frag)) = r.split_once("common_types.json#/$defs/") {
            return common_defs.get(frag).and_then(Value::as_object);
        }
        if let Some(frag) = r.strip_prefix("#/$defs/") {
            return local_defs
                .get(frag)
                .or_else(|| common_defs.get(frag))
                .and_then(Value::as_object);
        }
        None
    } else {
        Some(branch)
    }
}
