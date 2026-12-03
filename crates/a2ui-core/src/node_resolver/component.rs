use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Value};

use crate::catalog::CatalogRegistry;
use crate::data_model::{DataContext, DataModel};
use crate::expressions::{coerce_to_bool, coerce_to_string};
use crate::functions::{EvalContext, FunctionRegistry};
use crate::limits::{BLUEPRINT_MAX_DEPTH, Limits};
use crate::node_resolver::checks::{evaluate_checks, resolve_accessibility};
use crate::node_resolver::props::{PropCoercion, eval_prop_recursive, expected_prop_coercion};
use crate::node_resolver::{
    NodeResolver, NodeStatus, ResolutionDiff, ResolvedAccessibility, ResolvedNode, ResolvedProp,
};
use crate::protocol::ComponentData;

impl NodeResolver {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_component(
        &self,
        instance_id: &str,
        component_id: &str,
        components: &BTreeMap<String, ComponentData>,
        surface_catalog_id: Option<&str>,
        data_model: &DataModel,
        data_context: &DataContext,
        template_index: Option<usize>,
        catalogs: &CatalogRegistry,
        functions: &FunctionRegistry,
        limits: &Limits,
        active_stack: &mut BTreeSet<String>,
        new_snapshots: &mut BTreeMap<String, (String, Value)>,
        diff: &mut ResolutionDiff,
        budget: &mut usize,
        depth: usize,
    ) -> ResolvedNode {
        let exhausted = *budget == 0;
        if exhausted
            || active_stack.contains(component_id)
            || depth > limits.max_tree_depth.max(BLUEPRINT_MAX_DEPTH)
        {
            let cyclic_type = components
                .get(component_id)
                .map_or_default(|c| c.component.clone());
            return ResolvedNode {
                instance_id: instance_id.to_string(),
                component_id: component_id.to_string(),
                component_type: cyclic_type,
                catalog_id: surface_catalog_id.unwrap_or_default().to_string(),
                status: if exhausted {
                    NodeStatus::Truncated
                } else {
                    NodeStatus::Cyclic
                },
                props: BTreeMap::new(),
                children: Vec::new(),
                named_slots: BTreeMap::new(),
                accessibility: ResolvedAccessibility::default(),
                is_valid: true,
                validation_errors: Vec::new(),
                validation_results: Vec::new(),
                data_context: data_context.clone(),
                template_index,
                weight: None,
            };
        }
        *budget -= 1;

        let Some(comp) = components.get(component_id) else {
            return ResolvedNode {
                instance_id: instance_id.to_string(),
                component_id: component_id.to_string(),
                component_type: String::new(),
                catalog_id: surface_catalog_id.unwrap_or_default().to_string(),
                status: NodeStatus::Pending,
                props: BTreeMap::new(),
                children: Vec::new(),
                named_slots: BTreeMap::new(),
                accessibility: ResolvedAccessibility::default(),
                is_valid: true,
                validation_errors: Vec::new(),
                validation_results: Vec::new(),
                data_context: data_context.clone(),
                template_index,
                weight: None,
            };
        };

        let resolved_cat_id = comp
            .catalog_id
            .as_deref()
            .or(surface_catalog_id)
            .unwrap_or(crate::catalog::BASIC_CATALOG_ID);

        let is_known_type = catalogs
            .get(resolved_cat_id)
            .is_some_and(|cat| cat.components.contains_key(&comp.component));

        let status = if is_known_type {
            NodeStatus::Resolved
        } else {
            NodeStatus::UnknownType
        };

        let eval_ctx = EvalContext {
            data_model,
            data_context,
            template_index,
            user_activated: false,
            enclosing_catalog_id: Some(resolved_cat_id),
            surface_default_catalog_id: surface_catalog_id,
            available_catalogs: None,
            in_template_expr: false,
            limits,
            collection_cache: &self.collection_cache,
            opened_urls: &self.opened_urls,
        };

        active_stack.insert(component_id.to_string());

        let mut resolved_props = BTreeMap::new();
        let mut children = Vec::new();
        let mut named_slots = BTreeMap::new();

        for (k, raw_val) in &comp.props {
            if k == "children" {
                children = self.resolve_child_list(
                    instance_id,
                    "children",
                    raw_val,
                    components,
                    surface_catalog_id,
                    data_model,
                    data_context,
                    template_index,
                    catalogs,
                    functions,
                    limits,
                    active_stack,
                    new_snapshots,
                    diff,
                    budget,
                    depth,
                );
                let val_for_prop = if raw_val.is_array() {
                    raw_val.clone()
                } else {
                    Value::Array(
                        children
                            .iter()
                            .map(|c| Value::String(c.component_id.clone()))
                            .collect(),
                    )
                };
                resolved_props.insert(
                    k.clone(),
                    ResolvedProp {
                        value: val_for_prop,
                        writable_path: None,
                    },
                );
                continue;
            }
            if k == "child"
                && let Some(cid) = raw_val.as_str()
            {
                let slot_inst = format!("{instance_id}/child");
                let child_node = self.resolve_component(
                    &slot_inst,
                    cid,
                    components,
                    surface_catalog_id,
                    data_model,
                    data_context,
                    template_index,
                    catalogs,
                    functions,
                    limits,
                    active_stack,
                    new_snapshots,
                    diff,
                    budget,
                    depth + 1,
                );
                named_slots.insert("child".to_string(), child_node.clone());
                children.push(child_node);
                continue;
            }
            if comp.component == "Modal"
                && (k == "trigger" || k == "content")
                && let Some(cid) = raw_val.as_str()
            {
                let slot_inst = format!("{instance_id}/{k}");
                let child_node = self.resolve_component(
                    &slot_inst,
                    cid,
                    components,
                    surface_catalog_id,
                    data_model,
                    data_context,
                    template_index,
                    catalogs,
                    functions,
                    limits,
                    active_stack,
                    new_snapshots,
                    diff,
                    budget,
                    depth + 1,
                );
                named_slots.insert(k.clone(), child_node);
                continue;
            }
            if comp.component == "Tabs"
                && k == "tabs"
                && let Some(tabs_arr) = raw_val.as_array()
            {
                let mut resolved_tabs = Vec::with_capacity(tabs_arr.len());
                for (tab_ix, tab) in tabs_arr.iter().enumerate() {
                    if let Some(tab_obj) = tab.as_object() {
                        let title_val = tab_obj.get("title").map_or(Value::Null, |t| {
                            eval_prop_recursive(t, functions, &eval_ctx)
                        });
                        let mut tab_out = Map::new();
                        tab_out.insert("title".to_string(), title_val);
                        if let Some(cid) = tab_obj.get("child").and_then(Value::as_str) {
                            let slot_inst = format!("{instance_id}/tabs/{tab_ix}/child");
                            let child_node = self.resolve_component(
                                &slot_inst,
                                cid,
                                components,
                                surface_catalog_id,
                                data_model,
                                data_context,
                                template_index,
                                catalogs,
                                functions,
                                limits,
                                active_stack,
                                new_snapshots,
                                diff,
                                budget,
                                depth + 1,
                            );
                            named_slots.insert(format!("tabs/{tab_ix}"), child_node);
                            tab_out.insert("child".to_string(), Value::String(cid.to_string()));
                        }
                        resolved_tabs.push(Value::Object(tab_out));
                    }
                }
                resolved_props.insert(
                    k.clone(),
                    ResolvedProp {
                        value: Value::Array(resolved_tabs),
                        writable_path: None,
                    },
                );
                continue;
            }

            let writable_path = raw_val
                .as_object()
                .and_then(|o| o.get("@path"))
                .and_then(Value::as_str)
                .and_then(|p| data_context.resolve_path(p).ok());

            let mut value = if k == "action" {
                raw_val.clone()
            } else {
                eval_prop_recursive(raw_val, functions, &eval_ctx)
            };
            let comp_spec = catalogs
                .get(resolved_cat_id)
                .and_then(|cat| cat.components.get(&comp.component));
            match expected_prop_coercion(comp_spec, k) {
                PropCoercion::Bool => {
                    value = Value::Bool(coerce_to_bool(&value));
                }
                PropCoercion::String => {
                    if matches!(value, Value::Number(_)) {
                        value = Value::String(coerce_to_string(&value));
                    }
                }
                PropCoercion::None => {}
            }
            resolved_props.insert(
                k.clone(),
                ResolvedProp {
                    value,
                    writable_path,
                },
            );
        }

        active_stack.remove(component_id);

        let (is_valid, validation_errors, validation_results) =
            evaluate_checks(comp, functions, &eval_ctx);

        let accessibility =
            resolve_accessibility(comp, &resolved_props, &children, functions, &eval_ctx);

        let weight = resolved_props
            .get("weight")
            .and_then(|p| p.value.as_f64())
            .map(|w| w as f32);

        let snapshot_val = Value::Object(
            resolved_props
                .iter()
                .map(|(k, p)| (k.clone(), p.value.clone()))
                .collect(),
        );
        match self.previous_snapshots.get(instance_id) {
            None => {
                diff.created.push(instance_id.to_string());
                *diff.emissions.entry(instance_id.to_string()).or_insert(0) += 1;
            }
            Some((prev_type, prev_val)) => {
                if prev_type != &comp.component || prev_val != &snapshot_val {
                    *diff.emissions.entry(instance_id.to_string()).or_insert(0) += 1;
                }
            }
        }
        new_snapshots.insert(
            instance_id.to_string(),
            (comp.component.clone(), snapshot_val),
        );

        ResolvedNode {
            instance_id: instance_id.to_string(),
            component_id: comp.id.clone(),
            component_type: comp.component.clone(),
            catalog_id: resolved_cat_id.to_string(),
            status,
            props: resolved_props,
            children,
            named_slots,
            accessibility,
            is_valid,
            validation_errors,
            validation_results,
            data_context: data_context.clone(),
            template_index,
            weight,
        }
    }
}
