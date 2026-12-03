use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use unicode_ident::{is_xid_continue, is_xid_start};

use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};

mod component;
mod dynamic_value;

pub use component::{AccessibilityAttributes, CheckRule, ComponentData, LiveMode};
pub use dynamic_value::validate_and_unescape_dynamic_value;

pub const PROTOCOL_VERSION: &str = "1.0";

pub const ROOT_COMPONENT_ID: &str = "root";

#[must_use]
pub fn is_valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if first != '_' && !is_xid_start(first) {
        return false;
    }
    chars.all(is_xid_continue)
}

pub fn validate_extensions(
    extensions: &Map<String, Value>,
    path_prefix: &str,
    surface_id: Option<&str>,
) -> Result<(), A2uiError> {
    for key in extensions.keys() {
        if !is_valid_identifier(key) {
            return Err(A2uiError::Validation(Box::new(ValidationErrorDetail {
                surface_id: surface_id.map(str::to_string),
                ..ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    format!("Extension key '{key}' is not a valid Unicode identifier (UAX #31)"),
                )
                .with_path(format!("{path_prefix}/{key}"))
            })));
        }
    }
    Ok(())
}

#[must_use]
pub fn is_single_at_key(key: &str) -> bool {
    let Some(rest) = key.strip_prefix('@') else {
        return false;
    };
    !rest.starts_with('@')
}

#[must_use]
pub fn unescape_at_key(key: &str) -> &str {
    key.strip_prefix('@')
        .filter(|_| key.starts_with("@@"))
        .unwrap_or(key)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateSurfacePayload {
    pub surface_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub send_data_model: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub components: Option<Vec<Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data_model: Option<Map<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CreateSurfaceMessage {
    pub version: String,
    #[serde(rename = "createSurface")]
    pub create_surface: CreateSurfacePayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateComponentsPayload {
    pub surface_id: String,
    pub components: Vec<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct UpdateDataModelPayload {
    pub surface_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub value: Value,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct DeleteSurfacePayload {
    pub surface_id: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallFunctionPayload {
    #[serde(rename = "@call")]
    pub call: String,
    #[serde(rename = "catalogId", skip_serializing_if = "Option::is_none")]
    pub catalog_id: Option<String>,
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub args: Map<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallRendererFunctionPayload {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<String>,
    pub function_call_id: String,
    pub call_function: CallFunctionPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct FunctionResponsePayload {
    pub function_call_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub value: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<FunctionErrorDetail>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FunctionErrorDetail {
    pub code: String,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq)]
pub enum AgentToRendererMessage {
    CreateSurface(CreateSurfacePayload),
    UpdateComponents(UpdateComponentsPayload),
    UpdateDataModel(UpdateDataModelPayload),
    DeleteSurface(DeleteSurfacePayload),
    CallRendererFunction(CallRendererFunctionPayload),
    AgentFunctionResponse(FunctionResponsePayload),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ActionPayload {
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub user_message: Option<String>,
    pub surface_id: String,
    pub source_component_id: String,
    pub timestamp: String,
    pub context: Map<String, Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub metadata: Option<Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CallAgentFunctionPayload {
    pub surface_id: String,
    pub function_call_id: String,
    pub call_function: CallFunctionPayload,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ErrorPayload {
    pub code: String,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub surface_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub function_call_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum RendererToAgentMessage {
    Action {
        version: String,
        action: ActionPayload,
    },
    CallAgentFunction {
        version: String,
        #[serde(rename = "callAgentFunction")]
        call_agent_function: CallAgentFunctionPayload,
    },
    RendererFunctionResponse {
        version: String,
        #[serde(rename = "rendererFunctionResponse")]
        renderer_function_response: FunctionResponsePayload,
    },
    Error {
        version: String,
        error: ErrorPayload,
    },
}

impl RendererToAgentMessage {
    #[must_use]
    pub fn action(action: ActionPayload) -> Self {
        Self::Action {
            version: PROTOCOL_VERSION.to_string(),
            action,
        }
    }

    #[must_use]
    pub fn call_agent_function(call_agent_function: CallAgentFunctionPayload) -> Self {
        Self::CallAgentFunction {
            version: PROTOCOL_VERSION.to_string(),
            call_agent_function,
        }
    }

    #[must_use]
    pub fn renderer_function_response(renderer_function_response: FunctionResponsePayload) -> Self {
        Self::RendererFunctionResponse {
            version: PROTOCOL_VERSION.to_string(),
            renderer_function_response,
        }
    }

    #[must_use]
    pub fn error(error: ErrorPayload) -> Self {
        Self::Error {
            version: PROTOCOL_VERSION.to_string(),
            error,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RendererCapabilities {
    #[serde(rename = "1.0")]
    pub v1_0: RendererCapabilitiesV1,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RendererCapabilitiesV1 {
    pub supported_catalog_ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inline_catalogs: Option<Vec<Value>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RendererDataModel {
    pub version: String,
    pub surfaces: BTreeMap<String, Value>,
}
