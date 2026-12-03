use a2ui_core::ResolvedNode;
use gpui_kit::component::tab::{Tab, TabBar};
use gpui_kit::{
    AnyElement, InteractiveElement as _, IntoElement as _, ParentElement as _, SharedString,
    Styled as _, div,
};

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::tokens::GAP_MD;

pub struct TabsComponent;

impl RenderComponent for TabsComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }

        let titles: Vec<String> = node
            .prop_value("tabs")
            .and_then(|v| v.as_array())
            .map_or_default(|arr| {
                arr.iter()
                    .enumerate()
                    .map(|(ix, item)| {
                        item.get("title")
                            .and_then(|t| t.as_str())
                            .map_or_else(|| format!("Tab {}", ix + 1), str::to_string)
                    })
                    .collect()
            });

        if titles.is_empty() {
            return div().into_any_element();
        }

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();
        let selected = ctx
            .with_cache(|cache, _, _| {
                *cache
                    .selected_tabs
                    .get(&(surface_id.clone(), node_key.clone()))
                    .unwrap_or(&0)
            })
            .min(titles.len().saturating_sub(1));

        let active_body = node
            .named_slots
            .get(&format!("tabs/{selected}"))
            .map(|child_node| ctx.render_node(child_node));

        let runtime_weak = ctx.runtime.downgrade();
        let key_for_click = node_key.clone();
        let sid_for_click = surface_id;

        let bar = TabBar::new(SharedString::from(format!("a2ui-tabs:{node_key}")))
            .underline()
            .selected_index(selected)
            .children(titles.into_iter().map(|t| Tab::new().label(t)))
            .on_click(move |ix, _, cx| {
                let target_ix = *ix;
                let key = key_for_click.clone();
                let sid = sid_for_click.clone();
                if let Some(entity) = runtime_weak.upgrade() {
                    entity.update(cx, |rt, cx| {
                        rt.cache_mut().selected_tabs.insert((sid, key), target_ix);
                        cx.notify();
                    });
                }
            });

        let mut root = div()
            .id(SharedString::from(format!(
                "a2ui-tabs-wrap:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_MD)
            .w_full()
            .child(bar);
        if let Some(body) = active_body {
            root = root.child(div().w_full().child(body));
        }
        if node.weight.is_some() {
            root = root.flex_1();
        }
        root.into_any_element()
    }
}
