use a2ui_core::{
    ActionPayload, CallAgentFunctionPayload, ErrorPayload, PROTOCOL_VERSION,
    RendererToAgentMessage, ResolvedNode,
};
use gpui_kit::component::ActiveTheme as _;
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Styled as _, Subscription, Window, div, px,
};

use crate::a11y::AccessibilityTreeSnapshot;
use crate::catalog_api::RenderContext;
use crate::fonts::{ARTIFACT_FONT_FAMILY, register_artifact_fonts};
use crate::runtime::{A2uiRuntime, RuntimeEvent, ViewTreeNode};

#[derive(Debug, Clone)]
pub enum SurfaceEvent {
    Action(ActionPayload),
    Error(ErrorPayload),
    FunctionCall(CallAgentFunctionPayload),
}

pub struct SurfaceView {
    runtime: Entity<A2uiRuntime>,
    surface_id: String,
    _subscription: Subscription,
}

impl EventEmitter<SurfaceEvent> for SurfaceView {}

impl SurfaceView {
    pub fn new(
        runtime: Entity<A2uiRuntime>,
        surface_id: impl Into<String>,
        cx: &mut Context<Self>,
    ) -> Self {
        register_artifact_fonts(cx);
        let surface_id = surface_id.into();
        let watched_id = surface_id.clone();
        let subscription = cx.subscribe(&runtime, move |_, _, event, cx| match event {
            RuntimeEvent::SurfaceUpdated(sid) | RuntimeEvent::SurfaceDeleted(sid) => {
                if sid == &watched_id {
                    cx.notify();
                }
            }
            RuntimeEvent::OutboundMessages(msgs) => {
                for msg in msgs {
                    match msg {
                        RendererToAgentMessage::Action { action, .. }
                            if action.surface_id == watched_id =>
                        {
                            cx.emit(SurfaceEvent::Action(action.clone()));
                        }
                        RendererToAgentMessage::Error { error, .. }
                            if error.surface_id.as_deref() == Some(watched_id.as_str()) =>
                        {
                            cx.emit(SurfaceEvent::Error(error.clone()));
                        }
                        RendererToAgentMessage::CallAgentFunction {
                            call_agent_function,
                            ..
                        } if call_agent_function.surface_id == watched_id => {
                            cx.emit(SurfaceEvent::FunctionCall(call_agent_function.clone()));
                        }
                        RendererToAgentMessage::RendererFunctionResponse { .. }
                        | RendererToAgentMessage::Action { .. }
                        | RendererToAgentMessage::Error { .. }
                        | RendererToAgentMessage::CallAgentFunction { .. } => {}
                    }
                }
            }
        });

        Self {
            runtime,
            surface_id,
            _subscription: subscription,
        }
    }

    pub fn set_surface_id(&mut self, surface_id: impl Into<String>, cx: &mut Context<Self>) {
        let next = surface_id.into();
        if self.surface_id != next {
            self.surface_id = next;
            cx.notify();
        }
    }

    #[must_use]
    pub fn surface_id(&self) -> &str {
        &self.surface_id
    }

    #[must_use]
    pub fn runtime(&self) -> &Entity<A2uiRuntime> {
        &self.runtime
    }

    pub fn view_tree_snapshot(&self, cx: &mut App) -> Option<ViewTreeNode> {
        let sid = self.surface_id.clone();
        self.runtime.update(cx, |rt, _| rt.view_tree_snapshot(&sid))
    }

    pub fn accessibility_tree_snapshot(&self, cx: &mut App) -> Option<AccessibilityTreeSnapshot> {
        let resolved: ResolvedNode = self
            .runtime
            .update(cx, |rt, _| rt.resolve_surface(&self.surface_id))?;
        Some(AccessibilityTreeSnapshot::from_resolved(&resolved))
    }
}

const READABLE_CONTENT_MAX_WIDTH: f32 = 960.;
const SURFACE_PADDING_X: f32 = 32.;
const SURFACE_PADDING_Y: f32 = 28.;
const EMPTY_SURFACE_PADDING: f32 = 16.;

impl Render for SurfaceView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let resolved = self
            .runtime
            .update(cx, |rt, _| rt.resolve_surface(&self.surface_id));
        let catalog_id = self
            .runtime
            .read(cx)
            .surface_catalog_id(&self.surface_id)
            .unwrap_or_else(|| a2ui_core::BASIC_CATALOG_ID.to_string());
        let resource_loader = self.runtime.read(cx).resource_loader();

        let body: AnyElement = if let Some(root) = resolved {
            let mut render_ctx = RenderContext {
                runtime: self.runtime.clone(),
                surface_id: self.surface_id.clone(),
                surface_catalog_id: catalog_id,
                resource_loader,
                window,
                app: cx,
                accent: None,
            };
            render_ctx.render_node(&root)
        } else {
            let muted = cx.theme().muted_foreground;
            div()
                .p(px(EMPTY_SURFACE_PADDING))
                .text_sm()
                .text_color(muted)
                .child(format!(
                    "Surface '{}' has no root component yet (A2UI v{PROTOCOL_VERSION}).",
                    self.surface_id
                ))
                .into_any_element()
        };

        div()
            .id(SharedString::from(format!(
                "a2ui-surface:{}",
                self.surface_id
            )))
            .size_full()
            .font_family(ARTIFACT_FONT_FAMILY)
            .overflow_y_scrollbar()
            .child(
                div()
                    .w_full()
                    .max_w(px(READABLE_CONTENT_MAX_WIDTH))
                    .mx_auto()
                    .px(px(SURFACE_PADDING_X))
                    .py(px(SURFACE_PADDING_Y))
                    .child(body),
            )
    }
}
