use serde_json::{Map, Value};

use crate::catalog::Catalog;
use crate::error::{A2uiError, ErrorCode};

impl Catalog {
    pub fn derive(
        &self,
        new_catalog_id: &str,
        include_components: Option<&[String]>,
        include_functions: Option<&[String]>,
        extra_components: Option<&Map<String, Value>>,
        extra_functions: Option<&Map<String, Value>>,
        instructions: Option<&str>,
    ) -> Result<Self, A2uiError> {
        let mut comps = Map::new();
        if let Some(list) = include_components {
            for name in list {
                let spec = self
                    .components
                    .get(name)
                    .ok_or_else(|| A2uiError::Catalog {
                        code: ErrorCode::CatalogError,
                        message: format!("Unknown component '{name}' in derive"),
                        surface_id: None,
                    })?;
                comps.insert(name.clone(), spec.raw_schema.clone());
            }
        } else {
            for (name, spec) in &self.components {
                comps.insert(name.clone(), spec.raw_schema.clone());
            }
        }
        if let Some(extra) = extra_components {
            for (k, v) in extra {
                comps.insert(k.clone(), v.clone());
            }
        }

        let mut fns = Map::new();
        if let Some(list) = include_functions {
            for name in list {
                let spec = self.functions.get(name).ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogError,
                    message: format!("Unknown function '{name}' in derive"),
                    surface_id: None,
                })?;
                fns.insert(name.clone(), spec.raw_schema.clone());
            }
        } else {
            for (name, spec) in &self.functions {
                fns.insert(name.clone(), spec.raw_schema.clone());
            }
        }
        if let Some(extra) = extra_functions {
            for (k, v) in extra {
                fns.insert(k.clone(), v.clone());
            }
        }

        let mut doc = Map::new();
        doc.insert(
            "$schema".to_string(),
            Value::String("https://json-schema.org/draft/2020-12/schema".to_string()),
        );
        doc.insert(
            "catalogId".to_string(),
            Value::String(new_catalog_id.to_string()),
        );
        doc.insert(
            "protocolVersion".to_string(),
            Value::String(self.protocol_version.clone()),
        );
        if let Some(theme) = self.raw_document.get("theme") {
            doc.insert("theme".to_string(), theme.clone());
        }
        if let Some(instr) = instructions {
            doc.insert("instructions".to_string(), Value::String(instr.to_string()));
        }
        if !comps.is_empty() {
            doc.insert("components".to_string(), Value::Object(comps));
        }
        if !fns.is_empty() {
            doc.insert("functions".to_string(), Value::Object(fns));
        }
        let mut derived_defs = self.defs.clone();
        derived_defs.remove("anyComponent");
        derived_defs.remove("anyFunction");
        if !derived_defs.is_empty() {
            doc.insert("$defs".to_string(), Value::Object(derived_defs));
        }

        Self::from_json(Value::Object(doc), None)
    }
}
