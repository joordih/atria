mod actions;
mod identity;
mod scan;
mod view_tree;

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use a2ui_core::catalog::CatalogRegistry;
use a2ui_core::functions::FunctionRegistry;
use a2ui_core::limits::{Limits, ValidationConfig};
use a2ui_core::{
    A2uiError, AppliedBatch, Catalog, CreateSurfaceMessage, ErrorCode, MessageProcessor,
    RendererToAgentMessage, ResolvedNode, ResourceLoader, StructuredError, WorkspaceResourceLoader,
};
use gpui_kit::{Context, EventEmitter};
use serde_json::Value;

pub use view_tree::ViewTreeNode;

use crate::catalog_api::{RegisteredCatalog, RenderComponent, RendererCatalogRegistry};
use crate::catalogs;
use crate::state_cache::WidgetStateCache;
use scan::{ErrorEnvelope, collect_fallback_error_envelopes};

const FIRST_VIEW_IDENTITY: u64 = 1;
const AGENT_FUNCTION_FAILED_MESSAGE: &str = "Agent function call failed";

#[derive(Debug, Clone)]
pub enum RuntimeEvent {
    SurfaceUpdated(String),
    SurfaceDeleted(String),
    OutboundMessages(Vec<RendererToAgentMessage>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ActionTrigger {
    pub template_index: Option<usize>,
    pub user_activated: bool,
}

pub struct A2uiRuntime {
    processor: MessageProcessor,
    registry: RendererCatalogRegistry,
    resource_loader: Arc<dyn ResourceLoader>,
    cache: WidgetStateCache,
    view_identities: HashMap<(String, String), (u64, String)>,
    pending_action_calls: HashMap<String, String>,
    next_identity: u64,
}

impl EventEmitter<RuntimeEvent> for A2uiRuntime {}

impl A2uiRuntime {
    pub fn new(
        catalogs_reg: CatalogRegistry,
        functions: FunctionRegistry,
        limits: Limits,
        validation: ValidationConfig,
        resource_loader: Arc<dyn ResourceLoader>,
    ) -> Self {
        Self {
            processor: MessageProcessor::new(catalogs_reg, functions, limits, validation),
            registry: RendererCatalogRegistry::new(),
            resource_loader,
            cache: WidgetStateCache::new(),
            view_identities: HashMap::new(),
            pending_action_calls: HashMap::new(),
            next_identity: FIRST_VIEW_IDENTITY,
        }
    }

    pub fn with_default_catalogs(
        resource_loader: Arc<dyn ResourceLoader>,
    ) -> Result<Self, A2uiError> {
        let mut runtime = Self::new(
            CatalogRegistry::with_defaults()?,
            FunctionRegistry::with_defaults(),
            Limits::default(),
            ValidationConfig::default(),
            resource_loader,
        );
        runtime.register_catalog(catalogs::basic::build_basic_catalog());
        runtime.register_catalog(catalogs::report::build_report_catalog());
        Ok(runtime)
    }

    pub fn with_workspace_defaults(workspace_root: &std::path::Path) -> Result<Self, A2uiError> {
        let loader =
            WorkspaceResourceLoader::new(workspace_root).map_err(|e| A2uiError::Integrity {
                message: e.to_string(),
                surface_id: None,
                path: None,
            })?;
        Self::with_default_catalogs(Arc::new(loader))
    }

    pub fn register_catalog(&mut self, catalog: RegisteredCatalog) {
        if let Some(schema) = &catalog.schema {
            self.processor.add_catalog(schema.clone());
        }
        self.registry
            .install(&catalog, Some(self.processor.functions_mut()));
    }

    pub fn add_catalog_schema(&mut self, catalog: Catalog) {
        self.processor.add_catalog(catalog);
    }

    pub fn set_limits(&mut self, limits: Limits) {
        self.processor.set_limits(limits);
    }

    pub fn set_validation_config(&mut self, config: ValidationConfig) {
        self.processor.set_validation_config(config);
    }

    pub fn set_resource_loader(&mut self, loader: Arc<dyn ResourceLoader>) {
        self.resource_loader = loader;
    }

    #[must_use]
    pub fn resource_loader(&self) -> Arc<dyn ResourceLoader> {
        Arc::clone(&self.resource_loader)
    }

    #[must_use]
    pub fn resolve_renderer(
        &self,
        catalog_id: &str,
        component_name: &str,
    ) -> Option<Arc<dyn RenderComponent>> {
        self.registry.resolve(catalog_id, component_name)
    }

    #[must_use]
    pub fn processor(&self) -> &MessageProcessor {
        &self.processor
    }

    pub fn processor_mut(&mut self) -> &mut MessageProcessor {
        &mut self.processor
    }

    #[must_use]
    pub fn cache(&self) -> &WidgetStateCache {
        &self.cache
    }

    pub fn cache_mut(&mut self) -> &mut WidgetStateCache {
        &mut self.cache
    }

    #[must_use]
    pub fn surface_ids(&self) -> Vec<String> {
        self.processor
            .surfaces()
            .surfaces()
            .keys()
            .cloned()
            .collect()
    }

    pub fn apply_messages_json(
        &mut self,
        messages: &[Value],
        cx: &mut Context<Self>,
    ) -> Result<AppliedBatch, Vec<StructuredError>> {
        let applied = self.processor.apply_batch(messages)?;

        for deleted in &applied.deleted_surfaces {
            self.cache.prune_surface(deleted);
            self.view_identities.retain(|(s, _), _| s != deleted);
            cx.emit(RuntimeEvent::SurfaceDeleted(deleted.clone()));
        }

        let mut outbound = applied.outbound_messages.clone();
        for msg in messages {
            if let Some(resp) = msg.get("agentFunctionResponse").and_then(Value::as_object)
                && let Some(cid) = resp.get("functionCallId").and_then(Value::as_str)
                && let Some(sid) = self.pending_action_calls.remove(cid)
                && let Some(err_obj) = resp.get("error").and_then(Value::as_object)
            {
                let err_msg = err_obj
                    .get("message")
                    .and_then(Value::as_str)
                    .unwrap_or(AGENT_FUNCTION_FAILED_MESSAGE)
                    .to_string();
                outbound.push(
                    ErrorEnvelope {
                        code: ErrorCode::ExpressionError.to_string(),
                        message: err_msg,
                        surface_id: sid,
                        function_call_id: Some(cid.to_string()),
                        path: None,
                    }
                    .into(),
                );
            }
        }
        for touched in &applied.touched_surfaces {
            if let Some(root) = self.processor.resolve_surface(touched) {
                collect_fallback_error_envelopes(touched, &root, &mut outbound);
            }
            self.refresh_identities_for_surface(touched);
            cx.emit(RuntimeEvent::SurfaceUpdated(touched.clone()));
        }

        if !outbound.is_empty() {
            cx.emit(RuntimeEvent::OutboundMessages(outbound));
        }
        cx.notify();
        Ok(applied)
    }

    pub fn snapshot(&self, surface_id: &str) -> Result<CreateSurfaceMessage, A2uiError> {
        self.processor.snapshot(surface_id)
    }

    pub fn restore_snapshot(
        &mut self,
        snapshot: &CreateSurfaceMessage,
        cx: &mut Context<Self>,
    ) -> Result<(), Vec<StructuredError>> {
        let surface_id = snapshot.create_surface.surface_id.clone();
        self.processor.restore_snapshot(snapshot)?;
        self.refresh_identities_for_surface(&surface_id);
        cx.emit(RuntimeEvent::SurfaceUpdated(surface_id));
        cx.notify();
        Ok(())
    }

    pub fn resolve_surface(&mut self, surface_id: &str) -> Option<ResolvedNode> {
        let resolved = self.processor.resolve_surface(surface_id);
        if resolved.is_some() {
            self.refresh_identities_for_surface(surface_id);
        }
        resolved
    }

    pub fn view_tree_snapshot(&mut self, surface_id: &str) -> Option<ViewTreeNode> {
        let resolved = self.processor.resolve_surface(surface_id)?;
        self.refresh_identities_for_surface(surface_id);
        Some(self.build_view_tree(surface_id, &resolved))
    }

    #[must_use]
    pub fn surface_catalog_id(&self, surface_id: &str) -> Option<String> {
        self.processor
            .surfaces()
            .get(surface_id)
            .and_then(|s| s.catalog_id().map(str::to_string))
    }

    #[must_use]
    pub fn effective_data_model(&self, surface_id: &str) -> Option<BTreeMap<String, Value>> {
        let surf = self.processor.surfaces().get(surface_id)?;
        let merged = match surf.data_model().get("") {
            Ok(root) => root?,
            Err(err) => {
                tracing::warn!(surface_id, error = %err, "data model root could not be read");
                return None;
            }
        };
        merged
            .as_object()
            .map(|o| o.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
    }

    pub fn write_ui_input(
        &mut self,
        surface_id: &str,
        path: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) {
        if let Err(err) = self.set_ui_value(surface_id, path, value, cx) {
            tracing::warn!(surface_id, path, error = %err, "user input was not written to the data model");
        }
    }

    pub fn set_ui_value(
        &mut self,
        surface_id: &str,
        path: &str,
        value: Value,
        cx: &mut Context<Self>,
    ) -> Result<(), A2uiError> {
        let Some(surf) = self.processor.surfaces_mut().get_mut(surface_id) else {
            return Err(A2uiError::Integrity {
                message: format!("Surface not found: {surface_id}"),
                surface_id: Some(surface_id.to_string()),
                path: Some(path.to_string()),
            });
        };
        surf.data_model_mut().set_ui(path, value)?;
        self.refresh_identities_for_surface(surface_id);
        cx.emit(RuntimeEvent::SurfaceUpdated(surface_id.to_string()));
        cx.notify();
        Ok(())
    }

    pub fn drain_outbound(&mut self) -> Vec<RendererToAgentMessage> {
        self.processor.drain_outbound_messages()
    }
}
