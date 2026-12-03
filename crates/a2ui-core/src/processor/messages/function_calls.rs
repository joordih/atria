use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::data_model::DataContext;
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::functions::{CollectionCache, EvalContext};
use crate::processor::MessageProcessor;
use crate::rpc::RpcState;
use crate::surface::{SurfaceModel, SurfaceRegistry};

impl MessageProcessor {
    pub(super) fn handle_call_renderer_function_msg(
        &self,
        body: &Value,
        msg_idx: usize,
        surfaces: &SurfaceRegistry,
        rpc: &mut RpcState,
    ) -> Result<(), A2uiError> {
        let fcid = body
            .get("functionCallId")
            .and_then(Value::as_str)
            .map(str::to_string);
        if body.get("callFunction").and_then(Value::as_str).is_none() {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                hint: fcid,
                ..ValidationErrorDetail::new(
                    ErrorCode::InvalidFunctionCall,
                    "callRendererFunction missing required 'callFunction'",
                )
                .with_path("/callFunction")
            })));
        }
        if body.get("catalogId").and_then(Value::as_str).is_none() {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                hint: fcid,
                ..ValidationErrorDetail::new(
                    ErrorCode::InvalidFunctionCall,
                    "callRendererFunction missing required 'catalogId'",
                )
                .with_path("/catalogId")
            })));
        }
        if let Some(args) = body.get("args")
            && !args.is_object()
        {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                hint: fcid,
                ..ValidationErrorDetail::new(
                    ErrorCode::InvalidFunctionCall,
                    "callRendererFunction.args must be an object",
                )
                .with_path("/args")
            })));
        }
        let payload: crate::protocol::CallRendererFunctionPayload =
            serde_json::from_value(body.clone()).map_err(|e| {
                A2uiError::Validation(Box::new(ValidationErrorDetail {
                    hint: fcid,
                    ..ValidationErrorDetail::new(
                        ErrorCode::InvalidFunctionCall,
                        format!("Invalid callRendererFunction payload: {e}"),
                    )
                    .with_path(format!("messages.{msg_idx}.callRendererFunction"))
                }))
            })?;

        let empty_dm = crate::data_model::DataModel::new();
        let dm = payload
            .surface_id
            .as_deref()
            .and_then(|sid| surfaces.get(sid))
            .map_or(&empty_dm, SurfaceModel::data_model);
        let ctx_path = DataContext::default();
        let cache = Arc::new(Mutex::new(CollectionCache::default()));
        let urls = Arc::new(Mutex::new(Vec::new()));
        let eval_ctx = EvalContext {
            data_model: dm,
            data_context: &ctx_path,
            template_index: None,
            user_activated: false,
            enclosing_catalog_id: None,
            surface_default_catalog_id: None,
            available_catalogs: None,
            in_template_expr: false,
            limits: &self.limits,
            collection_cache: &cache,
            opened_urls: &urls,
        };
        let resp = rpc.handle_call_renderer_function(
            &payload,
            &self.catalogs,
            &self.functions,
            &eval_ctx,
            None,
        );
        rpc.outbound_messages.push(resp);
        Ok(())
    }

    pub(super) fn handle_agent_function_response_msg(
        body: &Value,
        msg_idx: usize,
        rpc: &mut RpcState,
    ) -> Result<(), A2uiError> {
        let payload: crate::protocol::FunctionResponsePayload =
            serde_json::from_value(body.clone()).map_err(|e| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Invalid agentFunctionResponse payload: {e}"),
                    )
                    .with_path(format!("messages.{msg_idx}.agentFunctionResponse")),
                ))
            })?;
        rpc.handle_agent_function_response(&payload);
        Ok(())
    }
}
