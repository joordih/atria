use serde::{Deserialize, Serialize};

pub const BLUEPRINT_MAX_DEPTH: usize = 50;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Limits {
    pub max_table_rows: usize,
    pub max_series_points: usize,
    pub max_snapshot_bytes: usize,
    pub max_components_per_surface: usize,
    pub max_tree_depth: usize,
    pub max_group_by_groups: usize,
    pub max_code_block_lines: usize,
    pub max_resolved_nodes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_table_rows: 10_000,
            max_series_points: 5_000,
            max_snapshot_bytes: 2 * 1024 * 1024,
            max_components_per_surface: 2_000,
            max_tree_depth: 32,
            max_group_by_groups: 500,
            max_code_block_lines: 5_000,
            max_resolved_nodes: 20_000,
        }
    }
}

impl Limits {
    #[must_use]
    pub fn conformance_defaults() -> Self {
        Self {
            max_tree_depth: BLUEPRINT_MAX_DEPTH,
            max_components_per_surface: 100_000,
            max_snapshot_bytes: 64 * 1024 * 1024,
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ValidationConfig {
    #[serde(default)]
    pub strict_mode: bool,
    #[serde(default)]
    pub allow_unknown_elements: bool,
    #[serde(default)]
    pub allow_missing_root: bool,
    #[serde(default)]
    pub allow_dangling_refs: bool,
    #[serde(default)]
    pub allow_orphans: bool,
    #[serde(default = "default_true")]
    pub check_topology: bool,
    #[serde(default = "default_max_depth")]
    pub max_depth: usize,
}

const fn default_true() -> bool {
    true
}

const fn default_max_depth() -> usize {
    BLUEPRINT_MAX_DEPTH
}

impl Default for ValidationConfig {
    fn default() -> Self {
        Self {
            strict_mode: true,
            allow_unknown_elements: false,
            allow_missing_root: false,
            allow_dangling_refs: false,
            allow_orphans: false,
            check_topology: true,
            max_depth: BLUEPRINT_MAX_DEPTH,
        }
    }
}

impl ValidationConfig {
    #[must_use]
    pub fn processor_omitted_default() -> Self {
        Self {
            strict_mode: true,
            allow_unknown_elements: true,
            allow_missing_root: true,
            allow_dangling_refs: true,
            allow_orphans: true,
            check_topology: false,
            max_depth: BLUEPRINT_MAX_DEPTH,
        }
    }

    #[must_use]
    pub fn from_conformance_json(value: &serde_json::Value) -> Self {
        let obj = value.as_object();
        let get_bool = |k: &str, default: bool| -> bool {
            obj.and_then(|m| m.get(k))
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(default)
        };
        let max_depth = obj
            .and_then(|m| m.get("maxDepth"))
            .and_then(serde_json::Value::as_u64)
            .and_then(|v| usize::try_from(v).ok())
            .unwrap_or(BLUEPRINT_MAX_DEPTH);

        let strict_mode = get_bool("strictMode", true);
        let allow_unknown_elements = get_bool("allowUnknownElements", false);
        let allow_missing_root = get_bool("allowMissingRoot", false);
        let allow_dangling_refs = obj
            .and_then(|m| {
                m.get("allowDanglingReferences")
                    .or_else(|| m.get("allowDanglingRefs"))
            })
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let allow_orphans = obj
            .and_then(|m| {
                m.get("allowOrphanComponents")
                    .or_else(|| m.get("allowOrphans"))
            })
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        let check_topology = get_bool("checkTopology", true);

        Self {
            strict_mode,
            allow_unknown_elements,
            allow_missing_root,
            allow_dangling_refs,
            allow_orphans,
            check_topology,
            max_depth,
        }
    }
}
