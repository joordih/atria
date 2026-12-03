use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

use crate::data_model::{DataContext, DataModel};
use crate::error::A2uiError;
use crate::functions::{CollectionCache, EvalContext, FunctionRegistry};
use crate::limits::Limits;

pub fn eval_action_value(
    raw: &Value,
    data_model: &DataModel,
    context: &DataContext,
    template_index: Option<usize>,
    catalog_id: Option<&str>,
    functions: &FunctionRegistry,
    limits: &Limits,
) -> Result<Value, A2uiError> {
    let cache = Arc::new(Mutex::new(CollectionCache::default()));
    let urls = Arc::new(Mutex::new(Vec::new()));
    let ctx = EvalContext {
        data_model,
        data_context: context,
        template_index,
        user_activated: true,
        enclosing_catalog_id: catalog_id,
        surface_default_catalog_id: catalog_id,
        available_catalogs: None,
        in_template_expr: false,
        limits,
        collection_cache: &cache,
        opened_urls: &urls,
    };
    match raw {
        Value::Object(map) if map.contains_key("@path") || map.contains_key("@call") => {
            functions.eval_dynamic_value(raw, &ctx)
        }
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                let uk = if let Some(rest) = k.strip_prefix("@@") {
                    format!("@{rest}")
                } else {
                    k.clone()
                };
                out.insert(
                    uk,
                    eval_action_value(
                        v,
                        data_model,
                        context,
                        template_index,
                        catalog_id,
                        functions,
                        limits,
                    )?,
                );
            }
            Ok(Value::Object(out))
        }
        Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for v in items {
                out.push(eval_action_value(
                    v,
                    data_model,
                    context,
                    template_index,
                    catalog_id,
                    functions,
                    limits,
                )?);
            }
            Ok(Value::Array(out))
        }
        _ => Ok(raw.clone()),
    }
}
