use a2ui_core::ResolvedNode;
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::{
    AnyElement, App, AppContext as _, Entity, Focusable as _, InteractiveElement as _,
    IntoElement as _, ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div,
};
use serde_json::Value;

use super::validation_error_line;
use crate::a11y::{effective_accessible_label, is_node_hidden};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::runtime::A2uiRuntime;
use crate::state_cache::{CachedInput, CachedTextarea, WidgetStateCache};
use crate::tokens::GAP_XS;

const LONG_TEXT_ROWS: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum TextFieldVariant {
    #[default]
    ShortText,
    LongText,
    Obscured,
}

impl From<&str> for TextFieldVariant {
    fn from(name: &str) -> Self {
        match name {
            "longText" => Self::LongText,
            "obscured" => Self::Obscured,
            _ => Self::ShortText,
        }
    }
}

struct FieldBinding {
    key: (String, String),
    surface_id: String,
    bound: String,
    placeholder: String,
    writable_path: Option<String>,
    runtime: WeakEntity<A2uiRuntime>,
}

impl FieldBinding {
    fn write_on_change(
        &self,
        read_value: impl Fn(&App) -> Option<String> + 'static,
    ) -> impl FnMut(&InputEvent, &mut App) + 'static {
        let surface_id = self.surface_id.clone();
        let writable_path = self.writable_path.clone();
        let runtime = self.runtime.clone();
        move |event, cx| {
            if matches!(event, InputEvent::Change)
                && let Some(path) = &writable_path
                && let Some(text) = read_value(cx)
                && let Some(entity) = runtime.upgrade()
            {
                entity.update(cx, |rt, cx| {
                    rt.write_ui_input(&surface_id, path, Value::String(text), cx);
                });
            }
        }
    }
}

fn cached_textarea(
    binding: &FieldBinding,
    cache: &mut WidgetStateCache,
    window: &mut Window,
    cx: &mut App,
) -> Entity<TextareaState> {
    if let Some(existing) = cache.textareas.get_mut(&binding.key) {
        let is_focused = existing.entity.read(cx).focus_handle(cx).is_focused(window);
        if !is_focused && existing.last_bound != binding.bound {
            existing.last_bound.clone_from(&binding.bound);
            existing.entity.update(cx, |s, cx| {
                s.set_value(binding.bound.clone(), window, cx);
            });
        }
        return existing.entity.clone();
    }
    let state = cx.new(|cx| {
        TextareaState::new(window, cx)
            .rows(LONG_TEXT_ROWS)
            .placeholder(binding.placeholder.clone())
            .default_value(binding.bound.clone())
    });
    let state_weak = state.downgrade();
    let mut on_change = binding.write_on_change(move |cx| {
        state_weak
            .upgrade()
            .map(|st| st.read(cx).value().to_string())
    });
    let subscription = cx.subscribe(&state, move |_, event, cx| on_change(event, cx));
    cache.textareas.insert(
        binding.key.clone(),
        CachedTextarea {
            entity: state.clone(),
            last_bound: binding.bound.clone(),
            _subscription: subscription,
        },
    );
    state
}

fn cached_input(
    binding: &FieldBinding,
    masked: bool,
    cache: &mut WidgetStateCache,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    if let Some(existing) = cache.inputs.get_mut(&binding.key) {
        let is_focused = existing.entity.read(cx).focus_handle(cx).is_focused(window);
        if !is_focused && existing.last_bound != binding.bound {
            existing.last_bound.clone_from(&binding.bound);
            existing.entity.update(cx, |s, cx| {
                s.set_value(binding.bound.clone(), window, cx);
            });
        }
        return existing.entity.clone();
    }
    let state = cx.new(|cx| {
        let st = InputState::new(window, cx)
            .placeholder(binding.placeholder.clone())
            .default_value(binding.bound.clone());
        if masked { st.masked(true) } else { st }
    });
    let state_weak = state.downgrade();
    let mut on_change = binding.write_on_change(move |cx| {
        state_weak
            .upgrade()
            .map(|st| st.read(cx).value().to_string())
    });
    let subscription = cx.subscribe(&state, move |_, event, cx| on_change(event, cx));
    cache.inputs.insert(
        binding.key.clone(),
        CachedInput {
            entity: state.clone(),
            last_bound: binding.bound.clone(),
            _subscription: subscription,
        },
    );
    state
}

pub struct TextFieldComponent;

impl RenderComponent for TextFieldComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let label = node.prop_str("label");
        let variant =
            TextFieldVariant::from(node.prop_str("variant").as_deref().unwrap_or_default());
        let binding = FieldBinding {
            key: (ctx.surface_id.clone(), RenderContext::node_key(node)),
            surface_id: ctx.surface_id.clone(),
            bound: node.prop_str("value").unwrap_or_default(),
            placeholder: label.clone().unwrap_or_default(),
            writable_path: node.writable_path("value").map(str::to_string),
            runtime: ctx.runtime.downgrade(),
        };

        let fg = ctx.theme().foreground;
        let danger = ctx.theme().danger;

        let input_el: AnyElement = if variant == TextFieldVariant::LongText {
            let entity =
                ctx.with_cache(|cache, window, cx| cached_textarea(&binding, cache, window, cx));
            Textarea::new(&entity).into_any_element()
        } else {
            let masked = variant == TextFieldVariant::Obscured;
            let entity = ctx
                .with_cache(|cache, window, cx| cached_input(&binding, masked, cache, window, cx));
            let mut input = Input::new(&entity).id(SharedString::from(format!(
                "a2ui-input:{}",
                node.instance_id
            )));
            if let Some(a11y) = effective_accessible_label(node) {
                input = input.aria_label(a11y);
            }
            input.into_any_element()
        };

        let mut col = div()
            .id(SharedString::from(format!(
                "a2ui-textfield:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_XS)
            .w_full();
        if let Some(lbl) = label {
            col = col.child(div().text_xs().text_color(fg).child(lbl));
        }
        col = col.child(input_el);
        if let Some(errors) = validation_error_line(node, danger) {
            col = col.child(errors);
        }
        col.into_any_element()
    }
}
