use std::sync::{Arc, Mutex};

use serde_json::{Map, Value};

use crate::catalog::{AllowedCallers, BASIC_CATALOG_ID};
use crate::data_model::DataContext;
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::functions::{CollectionCache, EvalContext};
use crate::node_resolver::eval_action_value;
use crate::processor::{DispatchActionOptions, MessageProcessor};
use crate::protocol::{
    ActionPayload, CallFunctionPayload, RendererToAgentMessage, validate_extensions,
};

impl MessageProcessor {
    pub fn dispatch_action(
        &mut self,
        surface_id: &str,
        source_component_id: &str,
        action: &Value,
        data_context: &DataContext,
        options: DispatchActionOptions<'_>,
    ) -> Result<Option<RendererToAgentMessage>, A2uiError> {
        let DispatchActionOptions {
            template_index,
            user_activated,
            timestamp,
            metadata: dispatch_metadata,
        } = options;
        let surface = self
            .surfaces
            .get(surface_id)
            .ok_or_else(|| A2uiError::Integrity {
                message: format!("Surface not found for action: {surface_id}"),
                surface_id: Some(surface_id.to_string()),
                path: None,
            })?;

        let surface_cat = surface.catalog_id();
        let action_obj = action.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(ErrorCode::InvalidAction, "Action must be an object")
                    .with_surface_id(surface_id.to_string())
                    .with_component_id(source_component_id.to_string()),
            ))
        })?;

        let validated_meta =
            if let Some(mval) = dispatch_metadata.or_else(|| action_obj.get("metadata")) {
                let mobj = mval.as_object().ok_or_else(|| {
                    A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            "Action dispatch metadata must be an object",
                        )
                        .with_path("/metadata")
                        .with_surface_id(surface_id.to_string())
                        .with_component_id(source_component_id.to_string()),
                    ))
                })?;
                for mk in mobj.keys() {
                    if mk != "extensions" {
                        return Err(A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                format!("Unexpected key '{mk}' in action dispatch metadata"),
                            )
                            .with_path(format!("/metadata/{mk}"))
                            .with_surface_id(surface_id.to_string())
                            .with_component_id(source_component_id.to_string()),
                        )));
                    }
                }
                if let Some(ext) = mobj.get("extensions") {
                    let ext_map = ext.as_object().ok_or_else(|| {
                        A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "Action metadata.extensions must be an object",
                            )
                            .with_path("/metadata/extensions")
                            .with_surface_id(surface_id.to_string())
                            .with_component_id(source_component_id.to_string()),
                        ))
                    })?;
                    validate_extensions(ext_map, "/metadata/extensions", Some(surface_id))?;
                }
                Some(mval.clone())
            } else {
                None
            };

        let event_obj = action_obj
            .get("event")
            .and_then(Value::as_object)
            .or_else(|| {
                (!action_obj.contains_key("functionCall") && action_obj.contains_key("name"))
                    .then_some(action_obj)
            });

        if let Some(ev) = event_obj {
            let name = ev
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| {
                    A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::InvalidAction,
                            "action.event.name is required",
                        )
                        .with_surface_id(surface_id.to_string())
                        .with_component_id(source_component_id.to_string()),
                    ))
                })?
                .to_string();

            let mut resolved_ctx = Map::new();
            if let Some(ctx_map) = ev.get("context").and_then(Value::as_object) {
                for (k, v) in ctx_map {
                    let resolved = eval_action_value(
                        v,
                        surface.data_model(),
                        data_context,
                        template_index,
                        surface_cat,
                        &self.functions,
                        &self.limits,
                    )?;
                    resolved_ctx.insert(k.clone(), resolved);
                }
            }

            let user_message = match ev.get("userMessage") {
                None => None,
                Some(um) => {
                    let v = eval_action_value(
                        um,
                        surface.data_model(),
                        data_context,
                        template_index,
                        surface_cat,
                        &self.functions,
                        &self.limits,
                    )?;
                    match v {
                        Value::String(s) => Some(s),
                        other => {
                            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::InvalidAction, format!(
                                    "action.event.userMessage must evaluate to a string, got {other}"
                                )).with_path("/action/event/userMessage").with_surface_id(surface_id.to_string()).with_component_id(source_component_id.to_string()))));
                        }
                    }
                }
            };

            let envelope = RendererToAgentMessage::action(ActionPayload {
                name,
                user_message,
                surface_id: surface_id.to_string(),
                source_component_id: source_component_id.to_string(),
                timestamp: timestamp.to_string(),
                context: resolved_ctx,
                metadata: validated_meta,
            });
            self.outbound_messages.push(envelope.clone());
            return Ok(Some(envelope));
        }

        if let Some(fc_val) = action_obj.get("functionCall") {
            let fc: CallFunctionPayload = serde_json::from_value(fc_val.clone()).map_err(|e| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::InvalidFunctionCall,
                        format!("Invalid action.functionCall: {e}"),
                    )
                    .with_surface_id(surface_id.to_string())
                    .with_component_id(source_component_id.to_string()),
                ))
            })?;

            let cat_id = fc.catalog_id.as_deref().or(surface_cat);
            let cache = Arc::new(Mutex::new(CollectionCache::default()));
            let urls = Arc::new(Mutex::new(Vec::new()));
            let eval_ctx = EvalContext {
                data_model: surface.data_model(),
                data_context,
                template_index,
                user_activated,
                enclosing_catalog_id: cat_id,
                surface_default_catalog_id: surface_cat,
                available_catalogs: None,
                in_template_expr: false,
                limits: &self.limits,
                collection_cache: &cache,
                opened_urls: &urls,
            };

            let target_cat = cat_id.unwrap_or(BASIC_CATALOG_ID);
            if self.functions.has_function(target_cat, &fc.call) {
                self.functions
                    .call_function(&fc.call, Some(target_cat), &fc.args, &eval_ctx)?;
                return Ok(None);
            }

            if let Some(cat) = self.catalogs.get(target_cat)
                && let Some(spec) = cat.functions.get(&fc.call)
                && spec.allowed_callers != AllowedCallers::RendererOnly
            {
                if spec.requires_user_activation && !user_activated {
                    return Err(A2uiError::Expression {
                        message: format!("Function '{}' requires user activation", fc.call),
                        function_call_id: None,
                    });
                }
                let mut stamped = fc;
                stamped.catalog_id = Some(cat.catalog_id.clone());
                self.action_calls_issued += 1;
                let envelope = RendererToAgentMessage::call_agent_function(
                    crate::protocol::CallAgentFunctionPayload {
                        surface_id: surface_id.to_string(),
                        function_call_id: format!("act_{}", self.action_calls_issued),
                        call_function: stamped,
                    },
                );
                self.outbound_messages.push(envelope.clone());
                return Ok(Some(envelope));
            }

            return Err(A2uiError::Expression {
                message: format!("Unknown function '{}' in catalog '{target_cat}'", fc.call),
                function_call_id: None,
            });
        }

        Err(A2uiError::Validation(Box::new(
            ValidationErrorDetail::new(
                ErrorCode::InvalidAction,
                "Action must specify either 'event' or 'functionCall'",
            )
            .with_surface_id(surface_id.to_string())
            .with_component_id(source_component_id.to_string()),
        )))
    }
}
