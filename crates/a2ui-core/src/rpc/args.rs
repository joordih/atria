use serde_json::{Map, Value};

use crate::catalog::CatalogRegistry;
use crate::error::RpcErrorCode;
use crate::functions::{EvalContext, FunctionRegistry};
use crate::protocol::FunctionErrorDetail;

pub(super) fn resolve_rpc_args_map(
    args: &Map<String, Value>,
    scope_cat: &str,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
    eval_ctx: &EvalContext<'_>,
) -> Result<Map<String, Value>, FunctionErrorDetail> {
    let mut out = Map::new();
    for (k, v) in args {
        out.insert(
            k.clone(),
            resolve_rpc_value(v, scope_cat, catalogs, functions, eval_ctx)?,
        );
    }
    Ok(out)
}

fn resolve_rpc_value(
    val: &Value,
    scope_cat: &str,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
    eval_ctx: &EvalContext<'_>,
) -> Result<Value, FunctionErrorDetail> {
    match val {
        Value::Array(arr) => {
            let mut out = Vec::with_capacity(arr.len());
            for item in arr {
                out.push(resolve_rpc_value(
                    item, scope_cat, catalogs, functions, eval_ctx,
                )?);
            }
            Ok(Value::Array(out))
        }
        Value::Object(map) => {
            if let Some(path) = map.get("@path").and_then(Value::as_str) {
                return crate::expressions::resolve_data_binding(
                    path,
                    eval_ctx.data_model,
                    eval_ctx.data_context,
                )
                .map(|opt| opt.unwrap_or(Value::Null))
                .map_err(|e| FunctionErrorDetail {
                    code: RpcErrorCode::ExecutionError.as_str().to_string(),
                    message: e.to_string(),
                });
            }
            if let Some(call_name) = map.get("@call").and_then(Value::as_str) {
                let target_cat_raw = map
                    .get("catalogId")
                    .and_then(Value::as_str)
                    .unwrap_or(scope_cat);
                let target_cat = catalogs
                    .resolve_id(target_cat_raw)
                    .unwrap_or(target_cat_raw);
                let raw_args = map
                    .get("args")
                    .and_then(Value::as_object)
                    .cloned()
                    .unwrap_or_default();
                let resolved_args = if map.get("@call").and_then(Value::as_str) == Some("@index") {
                    raw_args
                } else {
                    resolve_rpc_args_map(&raw_args, target_cat, catalogs, functions, eval_ctx)?
                };
                let scoped = EvalContext {
                    enclosing_catalog_id: Some(target_cat),
                    ..*eval_ctx
                };
                return functions
                    .call_function_as_agent(
                        call_name,
                        (call_name != "@index").then_some(target_cat),
                        &resolved_args,
                        &scoped,
                    )
                    .map_err(|e| FunctionErrorDetail {
                        code: if e.matches_category("ValidationError") {
                            RpcErrorCode::InvalidFunctionCall
                        } else {
                            RpcErrorCode::ExecutionError
                        }
                        .as_str()
                        .to_string(),
                        message: e.to_string(),
                    });
            }
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(
                    k.clone(),
                    resolve_rpc_value(v, scope_cat, catalogs, functions, eval_ctx)?,
                );
            }
            Ok(Value::Object(out))
        }
        _ => Ok(val.clone()),
    }
}
