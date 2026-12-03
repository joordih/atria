use a2ui_core::ResolvedNode;
use gpui_kit::component::date_picker::{DatePicker, DatePickerEvent, DatePickerState};
use gpui_kit::component::time_field::{TimeField, TimeFieldEvent, TimeFieldState};
use gpui_kit::{
    AnyElement, AppContext as _, InteractiveElement as _, IntoElement as _, ParentElement as _,
    SharedString, Styled as _, div,
};
use jiff::civil::{Date, Time};
use serde_json::Value;

use crate::a11y::is_node_hidden;
use crate::catalog_api::{RenderComponent, RenderContext};
use crate::state_cache::{CachedDatePicker, CachedTimeField};
use crate::tokens::{GAP_MD, GAP_XS};

const ISO_DATE_LEN: usize = 10;
const ISO_HOUR_MINUTE_LEN: usize = 5;
const DATE_TIME_SEPARATOR: char = 'T';
const DATE_PLACEHOLDER: &str = "YYYY-MM-DD";
const UNIX_EPOCH_DATE: &str = "1970-01-01";

fn parse_bound_date(bound: &str) -> Option<Date> {
    bound
        .get(..ISO_DATE_LEN)
        .and_then(|prefix| prefix.parse::<Date>().ok())
        .or_else(|| bound.parse::<Date>().ok())
}

fn parse_bound_time(bound: &str) -> Option<Time> {
    bound
        .split(DATE_TIME_SEPARATOR)
        .nth(1)
        .and_then(|t| t.get(..ISO_HOUR_MINUTE_LEN))
        .and_then(|hour_minute| hour_minute.parse::<Time>().ok())
        .or_else(|| bound.parse::<Time>().ok())
}

pub struct DateTimeInputComponent;

impl RenderComponent for DateTimeInputComponent {
    fn render(&self, node: &ResolvedNode, ctx: &mut RenderContext<'_, '_>) -> AnyElement {
        if is_node_hidden(node) {
            return div().into_any_element();
        }
        let enable_date = node.prop_bool("enableDate").unwrap_or(true);
        let enable_time = node.prop_bool("enableTime").unwrap_or(false);
        let bound = node.prop_str("value").unwrap_or_default();
        let writable = node.writable_path("value").map(str::to_string);
        let label = node.prop_str("label");

        let node_key = RenderContext::node_key(node);
        let surface_id = ctx.surface_id.clone();
        let rt_weak = ctx.runtime.downgrade();

        let parsed_date = parse_bound_date(&bound);
        let parsed_time = parse_bound_time(&bound);

        let mut row = div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(GAP_MD)
            .items_center();

        if enable_date || !enable_time {
            let dp_state = ctx.with_cache(|cache, window, cx| {
                let key = (surface_id.clone(), format!("{node_key}::date"));
                if let Some(existing) = cache.date_pickers.get(&key) {
                    existing.entity.clone()
                } else {
                    let entity = cx.new(|cx| {
                        let mut st = DatePickerState::new(window, cx);
                        if let Some(d) = parsed_date {
                            st.set_date(d, window, cx);
                        }
                        st
                    });
                    let sid = surface_id.clone();
                    let wp = writable.clone();
                    let rt_sub = rt_weak.clone();
                    let sub = cx.subscribe(&entity, move |_, event, cx| {
                        if let DatePickerEvent::Change(dt) = event
                            && let Some(path) = &wp
                            && let Some(start) = dt.start()
                        {
                            let iso = if enable_time {
                                start.to_string()
                            } else {
                                start.date().to_string()
                            };
                            if let Some(entity) = rt_sub.upgrade() {
                                entity.update(cx, |rt, cx| {
                                    rt.write_ui_input(&sid, path, Value::String(iso), cx);
                                });
                            }
                        }
                    });
                    cache.date_pickers.insert(
                        key,
                        CachedDatePicker {
                            entity: entity.clone(),
                            last_bound: bound.clone(),
                            _subscription: sub,
                        },
                    );
                    entity
                }
            });
            row = row.child(DatePicker::new(&dp_state).placeholder(DATE_PLACEHOLDER));
        }

        if enable_time {
            let tf_state = ctx.with_cache(|cache, window, cx| {
                let key = (surface_id.clone(), format!("{node_key}::time"));
                if let Some(existing) = cache.time_fields.get(&key) {
                    existing.entity.clone()
                } else {
                    let entity = cx.new(|cx| {
                        let mut st = TimeFieldState::new(window, cx);
                        if let Some(t) = parsed_time {
                            st.set_time(t, window, cx);
                        }
                        st
                    });
                    let sid = surface_id.clone();
                    let wp = writable.clone();
                    let rt_sub = rt_weak.clone();
                    let sub = cx.subscribe(&entity, move |_, event, cx| {
                        let TimeFieldEvent::Change(t) = event;
                        if let Some(path) = &wp {
                            let val_str = if enable_date {
                                let date_part = parsed_date
                                    .map_or_else(|| UNIX_EPOCH_DATE.to_string(), |d| d.to_string());
                                format!("{date_part}T{t}")
                            } else {
                                t.to_string()
                            };
                            if let Some(entity) = rt_sub.upgrade() {
                                entity.update(cx, |rt, cx| {
                                    rt.write_ui_input(&sid, path, Value::String(val_str), cx);
                                });
                            }
                        }
                    });
                    cache.time_fields.insert(
                        key,
                        CachedTimeField {
                            entity: entity.clone(),
                            last_bound: bound.clone(),
                            _subscription: sub,
                        },
                    );
                    entity
                }
            });
            row = row.child(TimeField::new(&tf_state));
        }

        let fg = ctx.theme().foreground;
        let mut col = div()
            .id(SharedString::from(format!(
                "a2ui-datetime:{}",
                node.instance_id
            )))
            .flex()
            .flex_col()
            .gap(GAP_XS);
        if let Some(lbl) = label {
            col = col.child(div().text_xs().text_color(fg).child(lbl));
        }
        col.child(row).into_any_element()
    }
}
