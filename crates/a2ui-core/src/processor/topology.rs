use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;

use crate::catalog::{BASIC_CATALOG_ID, Catalog};
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::limits::ValidationConfig;
use crate::processor::MessageProcessor;
use crate::protocol::{ComponentData, ROOT_COMPONENT_ID};
use crate::surface::SurfaceModel;

impl MessageProcessor {
    pub(super) fn check_surface_composition(
        &self,
        surface: &SurfaceModel,
        path_prefix: &str,
        comp_paths: &BTreeMap<String, String>,
    ) -> Result<(), A2uiError> {
        let surface_id = surface.surface_id();
        let resolve_cat = |comp: &ComponentData| {
            let cid = comp
                .catalog_id
                .as_deref()
                .or(surface.catalog_id())
                .unwrap_or(BASIC_CATALOG_ID);
            self.catalogs.get(cid).map(std::sync::Arc::as_ref)
        };

        if let Some(root) = surface.components().get(ROOT_COMPONENT_ID) {
            let root_cat = resolve_cat(root);
            if let Some(cat) = root_cat
                && let Some(spec) = cat.components.get(&root.component)
                && let Some(allowed) = &spec.allowed_parents
                && !allowed.iter().any(|p| p == "Surface")
            {
                let allowed_fmt: Vec<String> = allowed.iter().map(|s| format!("'{s}'")).collect();
                let root_path = comp_paths
                    .get(ROOT_COMPONENT_ID)
                    .cloned()
                    .unwrap_or_else(|| path_prefix.to_string());
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::UnallowedParent, format!(
                        "Component 'root' ({}) cannot be placed under parent 'Surface' (Surface). Allowed parents: [{}].",
                        root.component,
                        allowed_fmt.join(", ")
                    )).with_path(root_path).with_surface_id(surface_id.to_string()).with_component_id(root.id.clone()).with_component(root.component.clone()))));
            }
        }

        let mut reachable = BTreeSet::new();
        if surface.components().contains_key(ROOT_COMPONENT_ID) {
            let mut stack = vec![ROOT_COMPONENT_ID.to_string()];
            while let Some(cid) = stack.pop() {
                if !reachable.insert(cid.clone()) {
                    continue;
                }
                if let Some(comp) = surface.components().get(&cid) {
                    let cat = resolve_cat(comp);
                    for edge in direct_child_edges(comp, cat) {
                        stack.push(edge.child_id);
                    }
                }
            }
        }

        for cid in &reachable {
            let Some(comp) = surface.components().get(cid) else {
                continue;
            };
            let parent_cat = resolve_cat(comp);
            let parent_path = comp_paths
                .get(cid)
                .cloned()
                .unwrap_or_else(|| path_prefix.to_string());
            for edge in direct_child_edges(comp, parent_cat) {
                if let Some(child) = surface.components().get(&edge.child_id) {
                    let child_cat = resolve_cat(child);
                    if let Some(cat) = parent_cat.or(child_cat) {
                        let child_comp_path = comp_paths
                            .get(&edge.child_id)
                            .cloned()
                            .unwrap_or_else(|| path_prefix.to_string());
                        let child_ref_path = format!("{parent_path}/{}", edge.pointer_suffix);
                        cat.check_composition(
                            &comp.id,
                            &comp.component,
                            parent_cat,
                            &child.id,
                            &child.component,
                            child_cat,
                            surface_id,
                            &child_comp_path,
                            &child_ref_path,
                        )?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn check_surface_topology(
        &self,
        surface: &SurfaceModel,
        cfg: &ValidationConfig,
        path_prefix: &str,
        comp_paths: &BTreeMap<String, String>,
    ) -> Result<(), A2uiError> {
        let surface_id = surface.surface_id();
        if !surface.components().contains_key(ROOT_COMPONENT_ID) {
            if !cfg.allow_missing_root {
                return Err(A2uiError::Integrity {
                    message: format!(
                        "Missing root component: surface '{surface_id}' is missing required 'root' component"
                    ),
                    surface_id: Some(surface_id.to_string()),
                    path: Some(path_prefix.to_string()),
                });
            }
            return Ok(());
        }

        let max_depth = if self.enforce_limits {
            cfg.max_depth.min(self.limits.max_tree_depth)
        } else {
            cfg.max_depth
        };

        let mut visited = BTreeMap::new();
        let mut stack = Vec::new();
        self.dfs_topology(
            surface,
            ROOT_COMPONENT_ID,
            None,
            None,
            0,
            max_depth,
            cfg,
            path_prefix,
            comp_paths,
            &mut visited,
            &mut stack,
        )?;

        if !cfg.allow_orphans {
            for id in surface.components().keys() {
                if !visited.contains_key(id) {
                    return Err(A2uiError::Integrity {
                        message: format!(
                            "Component '{id}' is not reachable from 'root' on surface '{surface_id}'"
                        ),
                        surface_id: Some(surface_id.to_string()),
                        path: comp_paths
                            .get(id)
                            .cloned()
                            .or_else(|| Some(path_prefix.to_string())),
                    });
                }
            }
        }

        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn dfs_topology(
        &self,
        surface: &SurfaceModel,
        node_id: &str,
        parent_id: Option<&str>,
        field_desc: Option<&str>,
        depth: usize,
        max_depth: usize,
        cfg: &ValidationConfig,
        path_prefix: &str,
        comp_paths: &BTreeMap<String, String>,
        visited: &mut BTreeMap<String, usize>,
        stack: &mut Vec<String>,
    ) -> Result<usize, A2uiError> {
        let surface_id = surface.surface_id();
        if let Some(pos) = stack.iter().position(|x| x == node_id) {
            let label = if pos + 1 == stack.len() {
                "Self-reference detected"
            } else {
                "Circular reference detected"
            };
            return Err(A2uiError::Recursion {
                message: format!("{label} involving '{node_id}' on surface '{surface_id}'"),
                surface_id: Some(surface_id.to_string()),
                path: comp_paths
                    .get(node_id)
                    .cloned()
                    .or_else(|| Some(path_prefix.to_string())),
            });
        }
        if depth > max_depth {
            return Err(A2uiError::Recursion {
                message: format!(
                    "Global recursion limit exceeded: depth {depth} > max ({max_depth}) at '{node_id}'"
                ),
                surface_id: Some(surface_id.to_string()),
                path: comp_paths
                    .get(node_id)
                    .cloned()
                    .or_else(|| Some(path_prefix.to_string())),
            });
        }

        if let Some(&height) = visited.get(node_id) {
            if depth + height > max_depth {
                return Err(A2uiError::Recursion {
                    message: format!(
                        "Global recursion limit exceeded: depth {} > max ({max_depth}) below '{node_id}'",
                        depth + height
                    ),
                    surface_id: Some(surface_id.to_string()),
                    path: comp_paths
                        .get(node_id)
                        .cloned()
                        .or_else(|| Some(path_prefix.to_string())),
                });
            }
            return Ok(height);
        }

        let Some(comp) = surface.components().get(node_id) else {
            if !cfg.allow_dangling_refs {
                let msg = if let (Some(pid), Some(fld)) = (parent_id, field_desc) {
                    format!(
                        "Dangling reference: component '{pid}' references non-existent component '{node_id}' in field '{fld}' on surface '{surface_id}'"
                    )
                } else {
                    format!("Dangling component reference '{node_id}' on surface '{surface_id}'")
                };
                return Err(A2uiError::Integrity {
                    message: msg,
                    surface_id: Some(surface_id.to_string()),
                    path: Some(path_prefix.to_string()),
                });
            }
            return Ok(0);
        };

        stack.push(node_id.to_string());
        let cid = comp
            .catalog_id
            .as_deref()
            .or(surface.catalog_id())
            .unwrap_or(BASIC_CATALOG_ID);
        let cat = self.catalogs.get(cid).map(std::sync::Arc::as_ref);
        let mut height = 0;
        for edge in direct_child_edges(comp, cat) {
            let child_height = self.dfs_topology(
                surface,
                &edge.child_id,
                Some(&comp.id),
                Some(&edge.field_desc),
                depth + 1,
                max_depth,
                cfg,
                path_prefix,
                comp_paths,
                visited,
                stack,
            )?;
            height = height.max(child_height + 1);
        }
        stack.pop();
        visited.insert(node_id.to_string(), height);
        Ok(height)
    }
}

struct ChildEdge {
    child_id: String,
    pointer_suffix: String,
    field_desc: String,
}

fn direct_child_edges(comp: &ComponentData, cat: Option<&Catalog>) -> Vec<ChildEdge> {
    let mut edges = Vec::new();
    let extra_fields = cat
        .and_then(|c| c.components.get(&comp.component))
        .map_or_default(crate::catalog::CatalogComponentSpec::child_id_props);

    let mut seen_props = BTreeSet::new();
    for k in ["child", "children", "trigger", "content", "tabs"] {
        seen_props.insert(k.to_string());
    }
    for k in &extra_fields {
        seen_props.insert(k.clone());
    }

    for k in &seen_props {
        let Some(v) = comp.props.get(k) else {
            continue;
        };
        if k == "tabs"
            && let Some(tabs) = v.as_array()
        {
            for (ix, tab) in tabs.iter().enumerate() {
                if let Some(cid) = tab.get("child").and_then(Value::as_str) {
                    edges.push(ChildEdge {
                        child_id: cid.to_string(),
                        pointer_suffix: format!("tabs/{ix}/child"),
                        field_desc: format!("tabs[{ix}].child"),
                    });
                }
            }
            continue;
        }
        if let Some(cid) = v.as_str() {
            edges.push(ChildEdge {
                child_id: cid.to_string(),
                pointer_suffix: k.clone(),
                field_desc: k.clone(),
            });
        } else if let Some(arr) = v.as_array() {
            for (ix, item) in arr.iter().enumerate() {
                if let Some(s) = item.as_str() {
                    edges.push(ChildEdge {
                        child_id: s.to_string(),
                        pointer_suffix: format!("{k}/{ix}"),
                        field_desc: format!("{k}[{ix}]"),
                    });
                }
            }
        } else if let Some(tpl) = v.as_object()
            && let Some(cid) = tpl.get("componentId").and_then(Value::as_str)
        {
            edges.push(ChildEdge {
                child_id: cid.to_string(),
                pointer_suffix: format!("{k}/componentId"),
                field_desc: format!("{k}.componentId"),
            });
        }
    }
    edges
}

pub(super) fn direct_child_ids(comp: &ComponentData) -> Vec<String> {
    direct_child_edges(comp, None)
        .into_iter()
        .map(|e| e.child_id)
        .collect()
}
