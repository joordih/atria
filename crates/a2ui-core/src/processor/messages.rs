use serde_json::Value;

use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::limits::ValidationConfig;
use crate::processor::{AppliedBatch, MessageProcessor};
use crate::protocol::PROTOCOL_VERSION;
use crate::rpc::RpcState;
use crate::surface::SurfaceRegistry;

mod create_surface;
mod function_calls;

const ACTION_KEYS: [&str; 6] = [
    "createSurface",
    "updateComponents",
    "updateDataModel",
    "deleteSurface",
    "callRendererFunction",
    "agentFunctionResponse",
];

impl MessageProcessor {
    pub(super) fn apply_single_message(
        &self,
        msg: &Value,
        msg_idx: usize,
        cfg: &ValidationConfig,
        surfaces: &mut SurfaceRegistry,
        applied: &mut AppliedBatch,
        rpc: &mut RpcState,
    ) -> Result<(), A2uiError> {
        let obj = msg.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "Message must be a JSON object",
                )
                .with_path(format!("messages.{msg_idx}")),
            ))
        })?;

        let msg_version = obj
            .get("version")
            .and_then(Value::as_str)
            .unwrap_or(PROTOCOL_VERSION);
        match obj.get("version").and_then(Value::as_str) {
            Some(PROTOCOL_VERSION) => {}
            Some("v0.9") if obj.contains_key("createSurface") => {}
            Some(other) => {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unsupported protocol version '{other}'; expected '1.0'"),
                    )
                    .with_path(format!("messages.{msg_idx}.version")),
                )));
            }
            None => {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "Missing required version field",
                    )
                    .with_path(format!("messages.{msg_idx}.version")),
                )));
            }
        }

        let present_actions: Vec<&str> = ACTION_KEYS
            .iter()
            .copied()
            .filter(|k| obj.contains_key(*k))
            .collect();

        if present_actions.is_empty() {
            for k in obj.keys() {
                if k != "version" {
                    return Err(A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            format!("action '{k}' is not supported in protocol version 1.0"),
                        )
                        .with_path(format!("messages.{msg_idx}.{k}")),
                    )));
                }
            }
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::ValidationFailed, "Message must contain one of createSurface, updateComponents, updateDataModel, deleteSurface, callRendererFunction, agentFunctionResponse").with_path(format!("messages.{msg_idx}")))));
        }
        if present_actions.len() > 1 {
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "Message contains multiple conflicting update actions",
                )
                .with_path(format!("messages.{msg_idx}")),
            )));
        }

        for k in obj.keys() {
            if k != "version" && !ACTION_KEYS.contains(&k.as_str()) {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unexpected top-level property '{k}' on message"),
                    )
                    .with_path(format!("messages.{msg_idx}.{k}")),
                )));
            }
        }

        let action_key = present_actions[0];
        let body = &obj[action_key];
        match action_key {
            "createSurface" => {
                self.handle_create_surface(body, msg_idx, msg_version, cfg, surfaces, applied)
            }
            "updateComponents" => {
                self.handle_update_components(body, msg_idx, cfg, surfaces, applied)
            }
            "updateDataModel" => Self::handle_update_data_model(body, msg_idx, surfaces, applied),
            "deleteSurface" => Self::handle_delete_surface(body, msg_idx, surfaces, applied),
            "callRendererFunction" => {
                self.handle_call_renderer_function_msg(body, msg_idx, surfaces, rpc)
            }
            "agentFunctionResponse" => Self::handle_agent_function_response_msg(body, msg_idx, rpc),
            _ => Ok(()),
        }
    }

    fn handle_update_components(
        &self,
        body: &Value,
        msg_idx: usize,
        cfg: &ValidationConfig,
        surfaces: &mut SurfaceRegistry,
        applied: &mut AppliedBatch,
    ) -> Result<(), A2uiError> {
        let obj = body.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "updateComponents must be an object",
                )
                .with_path(format!("messages.{msg_idx}.updateComponents")),
            ))
        })?;
        for k in obj.keys() {
            if k != "surfaceId" && k != "components" {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unexpected property '{k}' in updateComponents"),
                    )
                    .with_path(format!("messages.{msg_idx}.updateComponents.{k}")),
                )));
            }
        }
        let surface_id = obj
            .get("surfaceId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "updateComponents.surfaceId must be a string",
                    )
                    .with_path(format!("messages.{msg_idx}.updateComponents.surfaceId")),
                ))
            })?
            .to_string();

        let comps_arr = obj
            .get("components")
            .and_then(Value::as_array)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "updateComponents.components must be an array",
                    )
                    .with_path(format!("messages.{msg_idx}.updateComponents.components"))
                    .with_surface_id(surface_id.clone()),
                ))
            })?;
        if comps_arr.is_empty() {
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "updateComponents.components cannot be empty (minItems: 1)",
                )
                .with_path(format!("messages.{msg_idx}.updateComponents.components"))
                .with_surface_id(surface_id),
            )));
        }

        let surface = surfaces
            .get_mut(&surface_id)
            .ok_or_else(|| A2uiError::Integrity {
                message: format!("Surface not found for message: {surface_id}"),
                surface_id: Some(surface_id.clone()),
                path: Some(format!("messages.{msg_idx}.updateComponents.surfaceId")),
            })?;

        self.validate_and_merge_components(
            surface,
            comps_arr,
            &format!("messages.{msg_idx}.updateComponents.components"),
            cfg,
        )?;
        applied.touched_surfaces.push(surface_id);
        Ok(())
    }

    fn handle_update_data_model(
        body: &Value,
        msg_idx: usize,
        surfaces: &mut SurfaceRegistry,
        applied: &mut AppliedBatch,
    ) -> Result<(), A2uiError> {
        let obj = body.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "updateDataModel must be an object",
                )
                .with_path(format!("messages.{msg_idx}.updateDataModel")),
            ))
        })?;
        for k in obj.keys() {
            if k != "surfaceId" && k != "path" && k != "value" {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unexpected property '{k}' in updateDataModel"),
                    )
                    .with_path(format!("messages.{msg_idx}.updateDataModel.{k}")),
                )));
            }
        }
        let surface_id = obj
            .get("surfaceId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "updateDataModel.surfaceId must be a string",
                    )
                    .with_path(format!("messages.{msg_idx}.updateDataModel.surfaceId")),
                ))
            })?
            .to_string();

        let value = obj.get("value").ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "updateDataModel missing required 'value' field",
                )
                .with_path(format!("messages.{msg_idx}.updateDataModel.value"))
                .with_surface_id(surface_id.clone()),
            ))
        })?;

        let path = match obj.get("path") {
            None => "/",
            Some(v) => v.as_str().ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "updateDataModel.path must be a string",
                    )
                    .with_path(format!("messages.{msg_idx}.updateDataModel.path"))
                    .with_surface_id(surface_id.clone()),
                ))
            })?,
        };

        crate::data_model::validate_pointer_syntax(path, true).map_err(|mut e| {
            if let A2uiError::Validation(ref mut detail) = e {
                detail.surface_id = Some(surface_id.clone());
                detail.path = Some("/path".to_string());
            }
            e
        })?;

        let surface = surfaces
            .get_mut(&surface_id)
            .ok_or_else(|| A2uiError::Integrity {
                message: format!("Surface not found for message: {surface_id}"),
                surface_id: Some(surface_id.clone()),
                path: Some(format!("messages.{msg_idx}.updateDataModel.surfaceId")),
            })?;

        surface
            .data_model_mut()
            .set(path, value.clone())
            .map_err(|e| match e {
                A2uiError::Data { message } => A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(ErrorCode::DataError, message)
                        .with_surface_id(surface_id.clone()),
                )),
                other => other,
            })?;
        applied.touched_surfaces.push(surface_id);
        Ok(())
    }

    fn handle_delete_surface(
        body: &Value,
        msg_idx: usize,
        surfaces: &mut SurfaceRegistry,
        applied: &mut AppliedBatch,
    ) -> Result<(), A2uiError> {
        let obj = body.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "deleteSurface must be an object",
                )
                .with_path(format!("messages.{msg_idx}.deleteSurface")),
            ))
        })?;
        for k in obj.keys() {
            if k != "surfaceId" {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unexpected property '{k}' in deleteSurface"),
                    )
                    .with_path(format!("messages.{msg_idx}.deleteSurface.{k}")),
                )));
            }
        }
        let surface_id = obj
            .get("surfaceId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "deleteSurface.surfaceId must be a string",
                    )
                    .with_path("/surfaceId")
                    .with_surface_id(String::new()),
                ))
            })?;

        if surfaces.remove(surface_id).is_some() {
            applied.deleted_surfaces.push(surface_id.to_string());
        }
        Ok(())
    }
}
