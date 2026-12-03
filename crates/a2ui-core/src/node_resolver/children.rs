use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::catalog::CatalogRegistry;
use crate::data_model::{DataContext, DataModel};
use crate::functions::FunctionRegistry;
use crate::limits::Limits;
use crate::node_resolver::{NodeResolver, ResolutionDiff, ResolvedNode};
use crate::protocol::ComponentData;

impl NodeResolver {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_child_list(
        &self,
        parent_instance_id: &str,
        slot_name: &str,
        raw_children: &Value,
        components: &BTreeMap<String, ComponentData>,
        surface_catalog_id: Option<&str>,
        data_model: &DataModel,
        parent_ctx: &DataContext,
        template_index: Option<usize>,
        catalogs: &CatalogRegistry,
        functions: &FunctionRegistry,
        limits: &Limits,
        active_stack: &mut BTreeSet<String>,
        new_snapshots: &mut BTreeMap<String, (String, Value)>,
        diff: &mut ResolutionDiff,
        budget: &mut usize,
        depth: usize,
    ) -> Vec<ResolvedNode> {
        if let Some(arr) = raw_children.as_array() {
            let mut out = Vec::with_capacity(arr.len());
            for (ix, item) in arr.iter().enumerate() {
                if let Some(cid) = item.as_str() {
                    let child_inst = format!("{parent_instance_id}/{slot_name}/{ix}");
                    out.push(self.resolve_component(
                        &child_inst,
                        cid,
                        components,
                        surface_catalog_id,
                        data_model,
                        parent_ctx,
                        template_index,
                        catalogs,
                        functions,
                        limits,
                        active_stack,
                        new_snapshots,
                        diff,
                        budget,
                        depth + 1,
                    ));
                }
            }
            return out;
        }

        if let Some(tpl) = raw_children.as_object()
            && let (Some(tpl_path), Some(tpl_cid)) = (
                tpl.get("path").and_then(Value::as_str),
                tpl.get("componentId").and_then(Value::as_str),
            )
        {
            let Ok(abs_list_path) = parent_ctx.resolve_path(tpl_path) else {
                return Vec::new();
            };
            let Ok(Some(Value::Array(items))) = data_model.get(&abs_list_path) else {
                return Vec::new();
            };
            let mut out = Vec::with_capacity(items.len());
            for ix in 0..items.len() {
                let item_path = if abs_list_path == "/" {
                    format!("/{ix}")
                } else {
                    format!("{abs_list_path}/{ix}")
                };
                let item_ctx = DataContext::new(item_path);
                let child_inst = format!("{parent_instance_id}/{slot_name}/{ix}");
                out.push(self.resolve_component(
                    &child_inst,
                    tpl_cid,
                    components,
                    surface_catalog_id,
                    data_model,
                    &item_ctx,
                    Some(ix),
                    catalogs,
                    functions,
                    limits,
                    active_stack,
                    new_snapshots,
                    diff,
                    budget,
                    depth + 1,
                ));
            }
            return out;
        }

        Vec::new()
    }
}
