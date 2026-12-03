use std::collections::HashMap;
use std::sync::Arc;

use a2ui_core::functions::{FunctionHandler, FunctionMeta};
use a2ui_core::{
    ActionPayload, Catalog, DataContext, FunctionRegistry, NodeStatus, ResolvedNode, ResourceLoader,
};
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{AnyElement, App, Entity, Hsla, IntoElement as _, Window, div};
use serde_json::Value;

use crate::runtime::A2uiRuntime;
use crate::state_cache::WidgetStateCache;

pub trait RenderComponent: Send + Sync + 'static {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement;
}

pub struct RegisteredCatalog {
    pub catalog_id: String,
    pub aliases: Vec<String>,
    pub schema: Option<Catalog>,
    pub components: HashMap<String, Arc<dyn RenderComponent>>,
    pub functions: Vec<(FunctionMeta, FunctionHandler)>,
}

pub struct CatalogBuilder {
    catalog_id: String,
    aliases: Vec<String>,
    schema: Option<Catalog>,
    components: HashMap<String, Arc<dyn RenderComponent>>,
    functions: Vec<(FunctionMeta, FunctionHandler)>,
}

impl CatalogBuilder {
    #[must_use]
    pub fn new(catalog_id: impl Into<String>) -> Self {
        Self {
            catalog_id: catalog_id.into(),
            aliases: Vec::new(),
            schema: None,
            components: HashMap::new(),
            functions: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_alias(mut self, alias: impl Into<String>) -> Self {
        self.aliases.push(alias.into());
        self
    }

    #[must_use]
    pub fn with_schema(mut self, schema: Catalog) -> Self {
        self.schema = Some(schema);
        self
    }

    #[must_use]
    pub fn component(
        mut self,
        component_name: impl Into<String>,
        renderer: impl RenderComponent,
    ) -> Self {
        self.components
            .insert(component_name.into(), Arc::new(renderer));
        self
    }

    #[must_use]
    pub fn component_arc(
        mut self,
        component_name: impl Into<String>,
        renderer: Arc<dyn RenderComponent>,
    ) -> Self {
        self.components.insert(component_name.into(), renderer);
        self
    }

    #[must_use]
    pub fn function(
        mut self,
        meta: FunctionMeta,
        handler: impl Fn(
            &serde_json::Map<String, Value>,
            &a2ui_core::EvalContext<'_>,
            &FunctionRegistry,
        ) -> Result<Value, a2ui_core::A2uiError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        self.functions.push((meta, Arc::new(handler)));
        self
    }

    #[must_use]
    pub fn build(self) -> RegisteredCatalog {
        RegisteredCatalog {
            catalog_id: self.catalog_id,
            aliases: self.aliases,
            schema: self.schema,
            components: self.components,
            functions: self.functions,
        }
    }
}

#[derive(Default, Clone)]
pub struct RendererCatalogRegistry {
    by_catalog: HashMap<String, HashMap<String, Arc<dyn RenderComponent>>>,
}

impl RendererCatalogRegistry {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    pub fn install(
        &mut self,
        catalog: &RegisteredCatalog,
        functions: Option<&mut FunctionRegistry>,
    ) {
        let mut ids = vec![catalog.catalog_id.clone()];
        ids.extend(catalog.aliases.iter().cloned());
        for cid in ids {
            let entry = self.by_catalog.entry(cid).or_default();
            for (name, imp) in &catalog.components {
                entry.insert(name.clone(), Arc::clone(imp));
            }
        }
        if let Some(fns) = functions {
            for (meta, handler) in &catalog.functions {
                let handler_clone = Arc::clone(handler);
                fns.register(meta.clone(), move |args, ctx, reg| {
                    handler_clone(args, ctx, reg)
                });
            }
        }
    }

    #[must_use]
    pub fn resolve(
        &self,
        catalog_id: &str,
        component_name: &str,
    ) -> Option<Arc<dyn RenderComponent>> {
        self.by_catalog
            .get(catalog_id)
            .and_then(|m| m.get(component_name))
            .map(Arc::clone)
    }
}

pub struct RenderContext<'w, 'a> {
    pub runtime: Entity<A2uiRuntime>,
    pub surface_id: String,
    pub surface_catalog_id: String,
    pub resource_loader: Arc<dyn ResourceLoader>,
    pub window: &'w mut Window,
    pub app: &'a mut App,
    pub accent: Option<Hsla>,
}

impl RenderContext<'_, '_> {
    #[must_use]
    pub fn theme(&self) -> &Theme {
        self.app.theme()
    }

    #[must_use]
    pub fn accent(&self) -> Hsla {
        self.accent.unwrap_or_else(|| self.app.theme().primary)
    }

    pub fn render_children_with_accent(
        &mut self,
        node: &ResolvedNode,
        accent: Hsla,
    ) -> Vec<AnyElement> {
        let previous = self.accent.replace(accent);
        let children = self.render_children(node);
        self.accent = previous;
        children
    }

    #[must_use]
    pub fn node_key(node: &ResolvedNode) -> String {
        node.instance_id.clone()
    }

    pub fn render_node(&mut self, node: &ResolvedNode) -> AnyElement {
        match node.status {
            NodeStatus::Pending
            | NodeStatus::UnknownType
            | NodeStatus::Cyclic
            | NodeStatus::Truncated => {
                return div().into_any_element();
            }
            NodeStatus::Resolved => {}
        }

        let renderer = self
            .runtime
            .read(self.app)
            .resolve_renderer(&node.catalog_id, &node.component_type)
            .or_else(|| {
                self.runtime
                    .read(self.app)
                    .resolve_renderer(&self.surface_catalog_id, &node.component_type)
            });

        if let Some(imp) = renderer {
            imp.render(node, self)
        } else {
            div().into_any_element()
        }
    }

    pub fn render_children(&mut self, node: &ResolvedNode) -> Vec<AnyElement> {
        node.children.iter().map(|c| self.render_node(c)).collect()
    }

    pub fn render_single_child(&mut self, node: &ResolvedNode) -> Option<AnyElement> {
        node.children.first().map(|c| self.render_node(c))
    }

    pub fn set_ui_value(&mut self, path: &str, value: Value) {
        let surface_id = self.surface_id.clone();
        self.runtime.update(self.app, |rt, cx| {
            rt.write_ui_input(&surface_id, path, value, cx);
        });
    }

    pub fn dispatch_action(
        &mut self,
        component_id: &str,
        data_context: &DataContext,
        template_index: Option<usize>,
        action: Value,
    ) {
        let surface_id = self.surface_id.clone();
        self.runtime.update(self.app, |rt, cx| {
            rt.dispatch_action(
                &surface_id,
                component_id,
                &action,
                data_context,
                template_index,
                cx,
            );
        });
    }

    pub fn dispatch_event_payload(
        &mut self,
        component_id: &str,
        data_context: &DataContext,
        action: ActionPayload,
    ) {
        match serde_json::to_value(action) {
            Ok(val) => self.dispatch_action(component_id, data_context, None, val),
            Err(err) => {
                tracing::warn!(component_id, error = %err, "action payload could not be serialized");
            }
        }
    }

    pub fn with_cache<R>(
        &mut self,
        f: impl FnOnce(&mut WidgetStateCache, &mut Window, &mut App) -> R,
    ) -> R {
        let runtime = self.runtime.clone();
        let window: &mut Window = self.window;
        let app: &mut App = self.app;
        runtime.update(app, |rt, cx| f(rt.cache_mut(), window, cx))
    }
}
