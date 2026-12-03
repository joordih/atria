use serde_json::Value;

use crate::catalog::{Catalog, CatalogRegistry};
use crate::error::{A2uiError, ErrorCode, StructuredError, ValidationErrorDetail};
use crate::functions::FunctionRegistry;
use crate::limits::{Limits, ValidationConfig};
use crate::node_resolver::ResolvedNode;
use crate::protocol::{CreateSurfaceMessage, RendererToAgentMessage};
use crate::rpc::RpcState;
use crate::snapshot::snapshot_surface;
use crate::surface::SurfaceRegistry;

mod actions;
mod messages;
mod queries;
mod topology;
mod validation;

use queries::normalize_renderer_error_path;

pub const MAX_JSON_DEPTH: usize = 50;

#[derive(Debug, Clone, Default)]
pub struct AppliedBatch {
    pub touched_surfaces: Vec<String>,
    pub deleted_surfaces: Vec<String>,
    pub outbound_messages: Vec<RendererToAgentMessage>,
}

#[derive(Debug, Clone, Copy)]
pub struct DispatchActionOptions<'a> {
    pub template_index: Option<usize>,
    pub user_activated: bool,
    pub timestamp: &'a str,
    pub metadata: Option<&'a Value>,
}

#[derive(Debug, Clone)]
pub struct MessageProcessor {
    catalogs: CatalogRegistry,
    functions: FunctionRegistry,
    surfaces: SurfaceRegistry,
    limits: Limits,
    validation_config: ValidationConfig,
    enforce_limits: bool,
    outbound_messages: Vec<RendererToAgentMessage>,
    action_calls_issued: u64,
}

impl Default for MessageProcessor {
    fn default() -> Self {
        Self::with_defaults().unwrap_or_else(|_| Self {
            catalogs: CatalogRegistry::new(),
            functions: FunctionRegistry::new(),
            surfaces: SurfaceRegistry::new(),
            limits: Limits::default(),
            validation_config: ValidationConfig::default(),
            enforce_limits: true,
            outbound_messages: Vec::new(),
            action_calls_issued: 0,
        })
    }
}

impl MessageProcessor {
    pub fn with_defaults() -> Result<Self, A2uiError> {
        Ok(Self {
            catalogs: CatalogRegistry::with_defaults()?,
            functions: FunctionRegistry::with_defaults(),
            surfaces: SurfaceRegistry::new(),
            limits: Limits::default(),
            validation_config: ValidationConfig::default(),
            enforce_limits: true,
            outbound_messages: Vec::new(),
            action_calls_issued: 0,
        })
    }

    #[must_use]
    pub fn new(
        catalogs: CatalogRegistry,
        functions: FunctionRegistry,
        limits: Limits,
        validation_config: ValidationConfig,
    ) -> Self {
        Self {
            catalogs,
            functions,
            surfaces: SurfaceRegistry::new(),
            limits,
            validation_config,
            enforce_limits: true,
            outbound_messages: Vec::new(),
            action_calls_issued: 0,
        }
    }

    pub fn set_enforce_limits(&mut self, enforce: bool) {
        self.enforce_limits = enforce;
    }

    pub fn set_validation_config(&mut self, cfg: ValidationConfig) {
        self.validation_config = cfg;
    }

    #[must_use]
    pub const fn validation_config(&self) -> &ValidationConfig {
        &self.validation_config
    }

    #[must_use]
    pub const fn limits(&self) -> &Limits {
        &self.limits
    }

    pub fn set_limits(&mut self, limits: Limits) {
        self.limits = limits;
    }

    #[must_use]
    pub const fn catalogs(&self) -> &CatalogRegistry {
        &self.catalogs
    }

    pub fn catalogs_mut(&mut self) -> &mut CatalogRegistry {
        &mut self.catalogs
    }

    #[must_use]
    pub const fn functions(&self) -> &FunctionRegistry {
        &self.functions
    }

    pub fn functions_mut(&mut self) -> &mut FunctionRegistry {
        &mut self.functions
    }

    #[must_use]
    pub const fn surfaces(&self) -> &SurfaceRegistry {
        &self.surfaces
    }

    pub fn surfaces_mut(&mut self) -> &mut SurfaceRegistry {
        &mut self.surfaces
    }

    pub fn add_catalog(&mut self, catalog: Catalog) {
        self.catalogs.register(catalog);
    }

    pub fn drain_outbound_messages(&mut self) -> Vec<RendererToAgentMessage> {
        std::mem::take(&mut self.outbound_messages)
    }

    pub fn resolve_surface(&mut self, surface_id: &str) -> Option<ResolvedNode> {
        let surface = self.surfaces.get_mut(surface_id)?;
        let (root, _diff) = surface.resolve(&self.catalogs, &self.functions, &self.limits);
        root
    }

    pub fn snapshot(&self, surface_id: &str) -> Result<CreateSurfaceMessage, A2uiError> {
        let surface = self
            .surfaces
            .get(surface_id)
            .ok_or_else(|| A2uiError::Integrity {
                message: format!("Surface not found for snapshot: {surface_id}"),
                surface_id: Some(surface_id.to_string()),
                path: None,
            })?;
        snapshot_surface(surface)
    }

    pub fn restore_snapshot(
        &mut self,
        snapshot: &CreateSurfaceMessage,
    ) -> Result<AppliedBatch, Vec<StructuredError>> {
        let val = serde_json::to_value(snapshot).map_err(|e| {
            vec![StructuredError::new(
                ErrorCode::ValidationFailed,
                format!("Failed to serialize snapshot: {e}"),
            )]
        })?;
        self.apply_batch(&[val])
    }

    pub fn process_payload(
        &mut self,
        payload: &Value,
        config_override: Option<&ValidationConfig>,
    ) -> Result<AppliedBatch, Vec<StructuredError>> {
        let (messages, container_depth) = unpack_messages_payload(payload).map_err(|e| {
            let s = e.to_structured();
            self.emit_renderer_error(&s);
            vec![s]
        })?;
        self.apply_batch_internal(&messages, container_depth, config_override)
    }

    pub fn apply_batch(
        &mut self,
        messages: &[Value],
    ) -> Result<AppliedBatch, Vec<StructuredError>> {
        self.apply_batch_internal(messages, 1, None)
    }

    fn apply_batch_internal(
        &mut self,
        messages: &[Value],
        _container_depth: usize,
        config_override: Option<&ValidationConfig>,
    ) -> Result<AppliedBatch, Vec<StructuredError>> {
        let cfg = config_override
            .cloned()
            .unwrap_or_else(|| self.validation_config.clone());

        let mut candidate_surfaces = self.surfaces.clone();
        let mut applied = AppliedBatch::default();
        let mut rpc = RpcState::new(false);

        for (msg_idx, msg) in messages.iter().enumerate() {
            if let Err(e) = check_json_depth(msg, 0, MAX_JSON_DEPTH) {
                let mut structured = e.to_structured().with_message_index(msg_idx);
                if structured.path.is_none() {
                    structured.path = Some("/".to_string());
                }
                self.emit_renderer_error(&structured);
                return Err(vec![structured]);
            }

            if let Err(e) = self.apply_single_message(
                msg,
                msg_idx,
                &cfg,
                &mut candidate_surfaces,
                &mut applied,
                &mut rpc,
            ) {
                let mut structured = e.to_structured().with_message_index(msg_idx);
                if let Some(p) = structured.path.take() {
                    structured.path = Some(normalize_renderer_error_path(&p));
                }
                self.emit_renderer_error(&structured);
                return Err(vec![structured]);
            }
        }

        self.surfaces = candidate_surfaces;
        let rpc_msgs = rpc.drain_outbound();
        applied.outbound_messages.extend(rpc_msgs.clone());
        self.outbound_messages.extend(rpc_msgs);
        Ok(applied)
    }
}

fn unpack_messages_payload(payload: &Value) -> Result<(Vec<Value>, usize), A2uiError> {
    match payload {
        Value::Array(arr) => Ok((arr.clone(), 1)),
        Value::Object(map) => {
            if let Some(msgs) = map.get("messages") {
                let arr = msgs.as_array().ok_or_else(|| {
                    A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            "'messages' wrapper property must be an array",
                        )
                        .with_path("messages"),
                    ))
                })?;
                Ok((arr.clone(), 2))
            } else {
                Ok((vec![payload.clone()], 0))
            }
        }
        _ => Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(
            ErrorCode::ValidationFailed,
            "Payload must be a message object, array, or {messages: [...]}",
        )))),
    }
}

fn check_json_depth(value: &Value, depth: usize, max_depth: usize) -> Result<(), A2uiError> {
    if depth > max_depth {
        return Err(A2uiError::Recursion {
            message: format!(
                "Global recursion limit exceeded: JSON nesting depth exceeded maximum limit ({max_depth})"
            ),
            surface_id: None,
            path: None,
        });
    }
    match value {
        Value::Array(arr) => {
            for item in arr {
                check_json_depth(item, depth + 1, max_depth)?;
            }
        }
        Value::Object(map) => {
            for v in map.values() {
                check_json_depth(v, depth + 1, max_depth)?;
            }
        }
        _ => {}
    }
    Ok(())
}
