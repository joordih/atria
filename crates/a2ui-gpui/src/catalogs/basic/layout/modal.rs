use a2ui_core::ResolvedNode;
use gpui_kit::component::button::{Button as KitButton, ButtonVariants as _};
use gpui_kit::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    StatefulInteractiveElement as _, Styled as _, div,
};

use crate::a11y::{effective_accessible_label, is_node_hidden};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::{GAP_MD, GAP_ROOMY, PADDING_PANEL, RADIUS_PANEL};

const FALLBACK_MODAL_TITLE: &str = "Details";

pub struct ModalComponent;

impl RenderComponent for ModalComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();
        let is_open = ctx.with_cache(|cache, _, _| {
            *cache
                .open_modals
                .get(&(surface_id.clone(), node_key.clone()))
                .unwrap_or(&false)
        });

        let trigger_el = node.named_slots.get("trigger").map(|n| ctx.render_node(n));
        let content_el = if is_open {
            node.named_slots.get("content").map(|n| ctx.render_node(n))
        } else {
            None
        };

        let bg = ctx.theme().background;
        let border = ctx.theme().border;
        let title =
            effective_accessible_label(node).unwrap_or_else(|| FALLBACK_MODAL_TITLE.to_string());

        let rt_open = ctx.runtime.downgrade();
        let sid_open = surface_id.clone();
        let key_open = node_key.clone();

        let rt_close = ctx.runtime.downgrade();
        let sid_close = surface_id;
        let key_close = node_key.clone();

        let mut container = div()
            .id(SharedString::from(format!(
                "a2ui-modal:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_MD);

        if let Some(trig) = trigger_el {
            let trigger_wrapper = div()
                .id(SharedString::from(format!("a2ui-modal-trigger:{node_key}")))
                .cursor_pointer()
                .on_click(move |_, _, cx| {
                    let sid = sid_open.clone();
                    let key = key_open.clone();
                    if let Some(entity) = rt_open.upgrade() {
                        entity.update(cx, |rt, cx| {
                            let cur = *rt
                                .cache()
                                .open_modals
                                .get(&(sid.clone(), key.clone()))
                                .unwrap_or(&false);
                            rt.cache_mut().open_modals.insert((sid, key), !cur);
                            cx.notify();
                        });
                    }
                });
            container = container.child(trigger_wrapper.child(trig));
        } else {
            container = container.child(
                KitButton::new(SharedString::from(format!(
                    "a2ui-modal-fallback-trigger:{node_key}"
                )))
                .outline()
                .label(title.clone())
                .on_click(move |_, _, cx| {
                    let sid = sid_open.clone();
                    let key = key_open.clone();
                    if let Some(entity) = rt_open.upgrade() {
                        entity.update(cx, |rt, cx| {
                            rt.cache_mut().open_modals.insert((sid, key), true);
                            cx.notify();
                        });
                    }
                }),
            );
        }

        if let Some(content) = content_el {
            let panel = div()
                .id(SharedString::from(format!("a2ui-modal-content:{node_key}")))
                .flex()
                .flex_col()
                .gap(GAP_ROOMY)
                .p(PADDING_PANEL)
                .rounded(RADIUS_PANEL)
                .border_1()
                .border_color(border)
                .bg(bg)
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(div().text_sm().child(title))
                        .child(
                            KitButton::new(SharedString::from(format!(
                                "a2ui-modal-close:{node_key}"
                            )))
                            .ghost()
                            .label("Close")
                            .on_click(move |_, _, cx| {
                                let sid = sid_close.clone();
                                let key = key_close.clone();
                                if let Some(entity) = rt_close.upgrade() {
                                    entity.update(cx, |rt, cx| {
                                        rt.cache_mut().open_modals.insert((sid, key), false);
                                        cx.notify();
                                    });
                                }
                            }),
                        ),
                )
                .child(content);
            container = container.child(panel);
        }

        container.into_any_element()
    }
}
