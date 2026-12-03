use a2ui_core::catalog::{Catalog, CatalogRegistry};
use serde_json::Value;

pub struct CatalogPromptGenerator;

impl CatalogPromptGenerator {
    #[must_use]
    pub fn build_system_prompt(catalogs: &CatalogRegistry, catalog_ids: &[&str]) -> String {
        let mut out = String::new();
        out.push_str(
            "You generate native interactive UIs and data reports using the A2UI v1.0 JSON wire protocol.\n\
             Always obey EVERY schema constraint below. Never invent component names, property names, or function names.\n\n\
             ## Wire Protocol Rules (A2UI v1.0)\n\
             - Use only A2UI v1.0 messages (`createSurface`, `updateComponents`, `updateDataModel`) wrapped with `\"version\": \"1.0\"`.\n\
             - Call `create_artifact` to create a new artifact (the host assigns `artifact_id` / `surfaceId`).\n\
             - Call `update_artifact` with `artifact_id` and `base_version` to apply incremental `updateComponents` / `updateDataModel` diffs or a full replacement `createSurface`.\n\
             - Call `read_artifact` whenever `VERSION_CONFLICT` or `UNKNOWN_COMPONENT_ID` occurs.\n\
             - Every surface component tree must have a root component with `\"id\": \"root\"` and no unreachable orphans or dangling IDs.\n\
             - Dynamic bindings MUST use v1.0 syntax: `{\"@path\": \"/pointer\"}` or `{\"@call\": \"fnName\", \"args\": {...}}`.\n\
             - Component metadata envelopes use `@catalogId`, `@accessibility`, `@metadata`, `@checks`.\n\n",
        );

        let selected: Vec<&Catalog> = if catalog_ids.is_empty() {
            catalogs.iter().map(std::sync::Arc::as_ref).collect()
        } else {
            catalog_ids
                .iter()
                .filter_map(|id| catalogs.get(id).map(std::sync::Arc::as_ref))
                .collect()
        };

        for cat in selected {
            out.push_str(&catalog_section(cat));
        }

        out
    }
}

fn catalog_section(cat: &Catalog) -> String {
    let mut parts = vec![format!(
        "## Catalog: `{}` (v{})\n",
        cat.catalog_id, cat.protocol_version
    )];
    if let Some(desc) = &cat.description {
        parts.push(format!("{desc}\n"));
    }
    if let Some(instr) = &cat.instructions {
        parts.push(format!("\n### Catalog Instructions\n{instr}\n"));
    }

    if !cat.components.is_empty() {
        parts.push("\n### Components\n".to_string());
        for (name, spec) in &cat.components {
            parts.push(format!("- **{name}**"));
            if let Some(d) = &spec.description {
                parts.push(format!(": {d}"));
            }
            parts.push("\n".to_string());
            if let Some(props) = extract_props_summary(&spec.raw_schema)
                && !props.is_empty()
            {
                parts.push(format!("  Properties: {props}\n"));
            }
            if let Some(req) = spec.raw_schema.get("required").and_then(Value::as_array) {
                let req_names: Vec<&str> = req.iter().filter_map(Value::as_str).collect();
                if !req_names.is_empty() {
                    parts.push(format!("  Required: {}\n", req_names.join(", ")));
                }
            }
        }
    }

    if !cat.functions.is_empty() {
        parts.push("\n### Functions\n".to_string());
        for (fname, fspec) in &cat.functions {
            let arg_names = fspec
                .args_schema
                .as_ref()
                .and_then(|a| a.get("properties"))
                .and_then(Value::as_object)
                .map_or_default(|m| m.keys().cloned().collect::<Vec<_>>().join(", "));
            parts.push(format!(
                "- `{fname}({arg_names})` -> `{}`",
                fspec.return_type
            ));
            if let Some(d) = &fspec.description {
                parts.push(format!(": {d}"));
            }
            parts.push("\n".to_string());
        }
    }
    parts.push("\n".to_string());
    parts.concat()
}

fn extract_props_summary(schema: &Value) -> Option<String> {
    let mut keys = Vec::new();
    if let Some(p) = schema.get("properties").and_then(Value::as_object) {
        for (k, v) in p {
            if k == "component" {
                continue;
            }
            let type_hint = v
                .get("$ref")
                .and_then(Value::as_str)
                .and_then(|r| r.rsplit('/').next())
                .or_else(|| v.get("type").and_then(Value::as_str))
                .unwrap_or("any");
            if let Some(enum_vals) = v.get("enum").and_then(Value::as_array) {
                let opts: Vec<String> = enum_vals
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect();
                if !opts.is_empty() {
                    keys.push(format!("`{k}` ({})", opts.join("|")));
                    continue;
                }
            }
            keys.push(format!("`{k}` ({type_hint})"));
        }
    }
    if let Some(all_of) = schema.get("allOf").and_then(Value::as_array) {
        for branch in all_of {
            if let Some(sub) = extract_props_summary(branch)
                && !sub.is_empty()
            {
                keys.push(sub);
            }
        }
    }
    if keys.is_empty() {
        None
    } else {
        Some(keys.join(", "))
    }
}
