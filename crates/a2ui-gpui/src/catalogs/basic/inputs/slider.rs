use a2ui_core::ResolvedNode;
use gpui_kit::component::slider::{Slider, SliderEvent, SliderState};
use gpui_kit::{
    AnyElement, AppContext as _, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div,
};
use serde_json::Value;

use crate::a11y::{effective_accessible_label, is_node_hidden};
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::state_cache::CachedSlider;
use crate::tokens::GAP_XS;

const DEFAULT_MIN: f64 = 0.;
const DEFAULT_MAX: f64 = 100.;
const MIN_RANGE_SPAN: f64 = 1.;
const DEFAULT_STEP: f32 = 1.;
const MIN_STEP: f32 = 0.01;
const BOUND_VALUE_EPSILON: f32 = 0.0001;

pub struct SliderComponent;

impl RenderComponent for SliderComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let label = node.prop_str("label");
        let min = node.prop_f64("min").unwrap_or(DEFAULT_MIN) as f32;
        let max = node
            .prop_f64("max")
            .unwrap_or(DEFAULT_MAX)
            .max(f64::from(min) + MIN_RANGE_SPAN) as f32;
        let val = node.prop_f64("value").unwrap_or(f64::from(min)) as f32;
        let steps = node.prop_f64("steps").map(|s| s.max(1.0) as f32);
        let writable = node.writable_path("value").map(str::to_string);

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();
        let rt_weak = ctx.runtime.downgrade();

        let state = ctx.with_cache(|cache, window, cx| {
            let key = (surface_id.clone(), node_key.clone());
            if let Some(existing) = cache.sliders.get_mut(&key) {
                if (existing.last_bound - val).abs() > BOUND_VALUE_EPSILON {
                    existing.last_bound = val;
                    existing.entity.update(cx, |st, cx| {
                        st.set_value(val, window, cx);
                    });
                }
                existing.entity.clone()
            } else {
                let step = steps
                    .map_or(DEFAULT_STEP, |s| (max - min) / s)
                    .max(MIN_STEP);
                let entity = cx.new(|_| {
                    SliderState::new()
                        .min(min)
                        .max(max)
                        .step(step)
                        .default_value(val)
                });
                let sid = surface_id.clone();
                let wp = writable.clone();
                let rt_sub = rt_weak.clone();
                let sub = cx.subscribe(&entity, move |_, event, cx| {
                    let v = match event {
                        SliderEvent::Change(v) | SliderEvent::Release(v) => v.start(),
                    };
                    if let Some(path) = &wp
                        && let Some(num) = serde_json::Number::from_f64(f64::from(v))
                        && let Some(entity) = rt_sub.upgrade()
                    {
                        entity.update(cx, |rt, cx| {
                            rt.write_ui_input(&sid, path, Value::Number(num), cx);
                        });
                    }
                });
                cache.sliders.insert(
                    key,
                    CachedSlider {
                        entity: entity.clone(),
                        min,
                        max,
                        last_bound: val,
                        _subscription: sub,
                    },
                );
                entity
            }
        });

        let fg = ctx.theme().foreground;
        let muted = ctx.theme().muted_foreground;
        let mut col = div()
            .id(SharedString::from(format!(
                "a2ui-slider:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_XS)
            .w_full();

        let header = div()
            .flex()
            .flex_row()
            .justify_between()
            .child(
                div()
                    .text_xs()
                    .text_color(fg)
                    .child(label.unwrap_or_default()),
            )
            .child(div().text_xs().text_color(muted).child(format!("{val:.1}")));

        let mut slider = Slider::new(&state).horizontal();
        if let Some(a11y) = effective_accessible_label(node) {
            slider = slider.accessibility_label(a11y);
        }
        col = col.child(header).child(slider);
        col.into_any_element()
    }
}
