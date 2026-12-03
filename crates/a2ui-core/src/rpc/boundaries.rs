use serde_json::Value;

use crate::catalog::{AllowedCallers, CatalogRegistry};
use crate::error::RpcErrorCode;
use crate::functions::{EvalContext, FunctionRegistry};
use crate::protocol::FunctionErrorDetail;

fn check_single_fn_boundary(
    fn_name: &str,
    cat_id: &str,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
    user_activated: bool,
) -> Result<(), FunctionErrorDetail> {
    let canonical = catalogs.resolve_id(cat_id).unwrap_or(cat_id);
    let meta = functions
        .get_meta(canonical, fn_name)
        .map(|m| (m.allowed_callers, m.requires_user_activation))
        .or_else(|| {
            catalogs
                .get(canonical)
                .and_then(|c| c.functions.get(fn_name))
                .map(|s| (s.allowed_callers, s.requires_user_activation))
        });

    if let Some((allowed, req_act)) = meta {
        if allowed == AllowedCallers::RendererOnly {
            return Err(FunctionErrorDetail {
                code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                message: format!(
                    "Function '{fn_name}' cannot be called by agent (allowedCallers is rendererOnly)."
                ),
            });
        }
        if req_act && !user_activated {
            return Err(FunctionErrorDetail {
                code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                message: format!(
                    "Function '{fn_name}' requires user activation context to execute."
                ),
            });
        }
    }
    Ok(())
}

fn check_template_boundaries(
    tpl: &str,
    scope_cat: &str,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
    user_activated: bool,
) -> Result<(), FunctionErrorDetail> {
    if !tpl.contains("${") {
        return Ok(());
    }
    if let Ok(parts) = crate::expressions::parse_expression_template(tpl) {
        for part in parts {
            if let crate::expressions::ExpressionPart::Call { name, args } = part {
                if name != "@index" {
                    check_single_fn_boundary(
                        &name,
                        scope_cat,
                        catalogs,
                        functions,
                        user_activated,
                    )?;
                }
                for v in args.values() {
                    if let Value::String(sub) = v {
                        check_template_boundaries(
                            sub,
                            scope_cat,
                            catalogs,
                            functions,
                            user_activated,
                        )?;
                    }
                }
            }
        }
    }
    Ok(())
}

pub(super) fn check_nested_rpc_boundaries(
    val: &Value,
    scope_cat: &str,
    catalogs: &CatalogRegistry,
    functions: &FunctionRegistry,
    eval_ctx: &EvalContext<'_>,
) -> Result<(), FunctionErrorDetail> {
    match val {
        Value::String(s) => {
            check_template_boundaries(s, scope_cat, catalogs, functions, eval_ctx.user_activated)
        }
        Value::Array(arr) => {
            for item in arr {
                check_nested_rpc_boundaries(item, scope_cat, catalogs, functions, eval_ctx)?;
            }
            Ok(())
        }
        Value::Object(map) => {
            if let Some(call_name) = map.get("@call").and_then(Value::as_str) {
                let next_cat = map
                    .get("catalogId")
                    .and_then(Value::as_str)
                    .unwrap_or(scope_cat);
                if call_name != "@index" {
                    check_single_fn_boundary(
                        call_name,
                        next_cat,
                        catalogs,
                        functions,
                        eval_ctx.user_activated,
                    )?;
                }
                if let Some(args) = map.get("args") {
                    check_nested_rpc_boundaries(args, next_cat, catalogs, functions, eval_ctx)?;
                }
                return Ok(());
            }
            for v in map.values() {
                check_nested_rpc_boundaries(v, scope_cat, catalogs, functions, eval_ctx)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}
