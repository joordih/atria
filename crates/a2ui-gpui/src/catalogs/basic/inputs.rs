mod choice_picker;
mod date_time;
mod slider;
mod text_field;

use a2ui_core::ResolvedNode;
use gpui_kit::component::Disableable as _;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::component::checkbox::Checkbox;
use gpui_kit::{
    AnyElement, Div, Hsla, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div,
};
use serde_json::Value;

pub use choice_picker::ChoicePickerComponent;
pub use date_time::DateTimeInputComponent;
pub use slider::SliderComponent;
pub use text_field::TextFieldComponent;

use crate::a11y::{effective_accessible_label, is_node_hidden, maybe_live_region};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::GAP_XS;

const VALIDATION_ERROR_SEPARATOR: &str = "; ";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ButtonVariant {
    Primary,
    Borderless,
    #[default]
    Outlined,
}

impl From<&str> for ButtonVariant {
    fn from(name: &str) -> Self {
        match name {
            "primary" => Self::Primary,
            "borderless" => Self::Borderless,
            _ => Self::Outlined,
        }
    }
}

fn validation_error_line(node: &ResolvedNode, danger: Hsla) -> Option<Div> {
    if node.is_valid || node.validation_errors.is_empty() {
        return None;
    }
    Some(
        div()
            .text_xs()
            .text_color(danger)
            .child(node.validation_errors.join(VALIDATION_ERROR_SEPARATOR)),
    )
}

pub struct ButtonComponent;

impl RenderComponent for ButtonComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let variant = ButtonVariant::from(node.prop_str("variant").as_deref().unwrap_or_default());
        let label = effective_accessible_label(node);
        let children = ctx.render_children(node);
        let action_val = node.prop_value("action").cloned();
        let enabled = node.is_valid && action_val.is_some();

        let runtime_weak = ctx.runtime.downgrade();
        let surface_id = ctx.surface_id.clone();
        let component_id = node.component_id.clone();
        let data_context = node.data_context.clone();
        let template_index = node.template_index;

        let mut btn = KitButton::new(SharedString::from(format!("a2ui-btn:{}", node.instance_id)));
        btn = match variant {
            ButtonVariant::Primary => btn.primary(),
            ButtonVariant::Borderless => btn.ghost(),
            ButtonVariant::Outlined => btn.outline(),
        };
        if let Some(a11y_lbl) = &label {
            btn = btn.accessibility_label(a11y_lbl.clone());
        }
        if !enabled {
            btn = btn.disabled(true);
        }
        if children.is_empty() {
            if let Some(lbl) = label {
                btn = btn.label(lbl);
            }
        } else {
            btn = btn.children(children);
        }

        if let Some(action) = action_val
            && node.is_valid
        {
            btn = btn.on_click(move |_, _, cx| {
                let sid = surface_id.clone();
                let cid = component_id.clone();
                let dc = data_context.clone();
                let act = action.clone();
                if let Some(entity) = runtime_weak.upgrade() {
                    entity.update(cx, |rt, cx| {
                        rt.dispatch_action(&sid, &cid, &act, &dc, template_index, cx);
                    });
                }
            });
        }

        let mut wrap = div()
            .id(SharedString::from(format!(
                "a2ui-btn-wrap:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_XS)
            .child(btn);
        if let Some(errors) = validation_error_line(node, ctx.theme().danger) {
            wrap = wrap.child(errors);
        }
        if let Some(region) = maybe_live_region(
            SharedString::from(format!("a2ui-live:{}", node.instance_id)),
            node,
            None,
        ) {
            wrap = wrap.child(region);
        }
        wrap.into_any_element()
    }
}

pub struct CheckBoxComponent;

impl RenderComponent for CheckBoxComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let label = node.prop_str("label").unwrap_or_default();
        let checked = node.prop_bool("value").unwrap_or(false);
        let writable = node.writable_path("value").map(str::to_string);
        let a11y_label = effective_accessible_label(node);

        let rt_weak = ctx.runtime.downgrade();
        let surface_id = ctx.surface_id.clone();

        let mut cb = Checkbox::new(SharedString::from(format!(
            "a2ui-checkbox:{}",
            node.instance_id
        )))
        .checked(checked)
        .label(label);
        if let Some(a11y) = a11y_label {
            cb = cb.accessibility_label(a11y);
        }
        if let Some(path) = writable {
            cb = cb.on_change(move |next_val, _, cx| {
                let sid = surface_id.clone();
                let wp = path.clone();
                let v = *next_val;
                if let Some(entity) = rt_weak.upgrade() {
                    entity.update(cx, |rt, cx| {
                        rt.write_ui_input(&sid, &wp, Value::Bool(v), cx);
                    });
                }
            });
        }

        div()
            .id(SharedString::from(format!(
                "a2ui-checkbox-wrap:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_XS)
            .child(cb)
            .into_any_element()
    }
}
