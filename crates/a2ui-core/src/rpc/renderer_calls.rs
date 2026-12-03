use serde_json::Value;

use crate::catalog::{AllowedCallers, CatalogRegistry};
use crate::error::RpcErrorCode;
use crate::functions::{EvalContext, FunctionRegistry};
use crate::protocol::{
    CallRendererFunctionPayload, FunctionErrorDetail, FunctionResponsePayload,
    RendererToAgentMessage,
};
use crate::rpc::RpcState;
use crate::rpc::args::resolve_rpc_args_map;
use crate::rpc::boundaries::check_nested_rpc_boundaries;

impl RpcState {
    #[allow(clippy::too_many_arguments)]
    #[must_use]
    pub fn handle_call_renderer_function(
        &self,
        payload: &CallRendererFunctionPayload,
        catalogs: &CatalogRegistry,
        functions: &FunctionRegistry,
        eval_ctx: &EvalContext<'_>,
        override_meta: Option<(AllowedCallers, bool)>,
    ) -> RendererToAgentMessage {
        let call_id = &payload.function_call_id;
        let fn_name = &payload.call_function.call;

        let Some(cat_id) = payload.call_function.catalog_id.as_deref() else {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: "callRendererFunction requires explicit catalogId".to_string(),
                }),
            });
        };

        let Some(cat) = catalogs.get(cat_id) else {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: format!("Catalog not found: {cat_id}"),
                }),
            });
        };

        if cat.protocol_version != crate::protocol::PROTOCOL_VERSION {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: format!(
                        "Catalog '{cat_id}' protocol version '{}' does not match message protocol version '{}'",
                        cat.protocol_version,
                        crate::protocol::PROTOCOL_VERSION
                    ),
                }),
            });
        }

        let canonical_cat = catalogs.resolve_id(cat_id).unwrap_or(cat_id);
        let meta_from_reg = functions.get_meta(canonical_cat, fn_name);
        let meta_from_cat = cat.functions.get(fn_name);

        let (allowed_callers, requires_activation) = if let Some((ac, act)) = override_meta {
            (ac, act)
        } else if let Some(m) = meta_from_reg {
            (m.allowed_callers, m.requires_user_activation)
        } else if let Some(spec) = meta_from_cat {
            (spec.allowed_callers, spec.requires_user_activation)
        } else {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: format!("Function not found: {fn_name}"),
                }),
            });
        };

        if allowed_callers == AllowedCallers::RendererOnly {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: format!(
                        "Function '{fn_name}' cannot be called by agent (allowedCallers is rendererOnly)."
                    ),
                }),
            });
        }

        if requires_activation && !eval_ctx.user_activated {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: format!(
                        "Function '{fn_name}' requires user activation context to execute."
                    ),
                }),
            });
        }

        if let Err(e) =
            cat.validate_function_args(fn_name, &Value::Object(payload.call_function.args.clone()))
        {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(FunctionErrorDetail {
                    code: RpcErrorCode::InvalidFunctionCall.as_str().to_string(),
                    message: e.to_string(),
                }),
            });
        }

        if let Err(detail) = check_nested_rpc_boundaries(
            &Value::Object(payload.call_function.args.clone()),
            canonical_cat,
            catalogs,
            functions,
            eval_ctx,
        ) {
            return RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                function_call_id: call_id.clone(),
                value: None,
                error: Some(detail),
            });
        }

        let resolved_args = match resolve_rpc_args_map(
            &payload.call_function.args,
            canonical_cat,
            catalogs,
            functions,
            eval_ctx,
        ) {
            Ok(m) => m,
            Err(detail) => {
                return RendererToAgentMessage::renderer_function_response(
                    FunctionResponsePayload {
                        function_call_id: call_id.clone(),
                        value: None,
                        error: Some(detail),
                    },
                );
            }
        };

        let scoped_ctx = EvalContext {
            enclosing_catalog_id: Some(canonical_cat),
            ..*eval_ctx
        };
        match functions.call_function_as_agent(
            fn_name,
            Some(canonical_cat),
            &resolved_args,
            &scoped_ctx,
        ) {
            Ok(val) => {
                RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                    function_call_id: call_id.clone(),
                    value: Some(val),
                    error: None,
                })
            }
            Err(e) => {
                let code = if e.matches_category("ValidationError") {
                    RpcErrorCode::InvalidFunctionCall
                } else {
                    RpcErrorCode::ExecutionError
                };
                RendererToAgentMessage::renderer_function_response(FunctionResponsePayload {
                    function_call_id: call_id.clone(),
                    value: None,
                    error: Some(FunctionErrorDetail {
                        code: code.as_str().to_string(),
                        message: e.to_string(),
                    }),
                })
            }
        }
    }
}
