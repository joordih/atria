use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::data_model::segments::{
    delete_at_segments, get_at_segments, paths_related, set_at_segments, strip_pointer_prefix,
};
use crate::error::A2uiError;

mod pointer;
mod segments;

pub use pointer::{
    decode_pointer_segment, encode_pointer_segment, format_pointer, parse_pointer_segments,
    parse_rfc6901_array_index, validate_pointer_syntax,
};

pub const MAX_ARRAY_INDEX: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SubscriptionId(u64);

#[derive(Debug, Clone, PartialEq)]
pub struct DataNotification {
    pub subscription_id: SubscriptionId,
    pub watched_path: String,
    pub value: Option<Value>,
}

#[derive(Debug, Clone)]
struct Watcher {
    id: SubscriptionId,
    path: String,
    segments: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DataContext {
    scope_path: String,
}

impl Default for DataContext {
    fn default() -> Self {
        Self {
            scope_path: "/".to_string(),
        }
    }
}

impl DataContext {
    #[must_use]
    pub fn new(scope_path: impl Into<String>) -> Self {
        let raw = scope_path.into();
        let norm = parse_pointer_segments(&raw)
            .map_or_else(|_| "/".to_string(), |segs| format_pointer(&segs));
        Self { scope_path: norm }
    }

    #[must_use]
    pub fn path(&self) -> &str {
        &self.scope_path
    }

    pub fn resolve_path(&self, rel_or_abs: &str) -> Result<String, A2uiError> {
        if rel_or_abs.is_empty() || rel_or_abs == "." {
            return Ok(self.scope_path.clone());
        }
        if rel_or_abs.starts_with('/') {
            let segs = parse_pointer_segments(rel_or_abs)?;
            return Ok(format_pointer(&segs));
        }
        let mut base = parse_pointer_segments(&self.scope_path)?;
        let rel = parse_pointer_segments(rel_or_abs)?;
        base.extend(rel);
        Ok(format_pointer(&base))
    }

    pub fn nested(&self, path: &str) -> Result<Self, A2uiError> {
        Ok(Self {
            scope_path: self.resolve_path(path)?,
        })
    }
}

#[derive(Debug, Clone)]
pub struct DataModel {
    agent_root: Value,
    ui_overlay: BTreeMap<String, Value>,
    agent_version: u64,
    ui_version: u64,
    next_sub_id: u64,
    watchers: Vec<Watcher>,
}

impl Default for DataModel {
    fn default() -> Self {
        Self::new()
    }
}

impl DataModel {
    #[must_use]
    pub fn new() -> Self {
        Self {
            agent_root: Value::Object(Map::new()),
            ui_overlay: BTreeMap::new(),
            agent_version: 0,
            ui_version: 0,
            next_sub_id: 1,
            watchers: Vec::new(),
        }
    }

    #[must_use]
    pub fn with_initial(initial: Value) -> Self {
        let root = match initial {
            Value::Null => Value::Object(Map::new()),
            other => other,
        };
        Self {
            agent_root: root,
            ui_overlay: BTreeMap::new(),
            agent_version: 0,
            ui_version: 0,
            next_sub_id: 1,
            watchers: Vec::new(),
        }
    }

    #[must_use]
    pub const fn agent_version(&self) -> u64 {
        self.agent_version
    }

    #[must_use]
    pub const fn effective_version(&self) -> u64 {
        self.agent_version.saturating_add(self.ui_version)
    }

    #[must_use]
    pub const fn agent_root(&self) -> &Value {
        &self.agent_root
    }

    #[must_use]
    pub fn has_ui_overlay(&self) -> bool {
        !self.ui_overlay.is_empty()
    }

    pub fn clear_ui_overlay(&mut self) {
        if !self.ui_overlay.is_empty() {
            self.ui_overlay.clear();
            self.ui_version += 1;
        }
    }

    pub fn watch(&mut self, path: &str) -> Result<SubscriptionId, A2uiError> {
        let segments = parse_pointer_segments(path)?;
        let canonical = format_pointer(&segments);
        let id = SubscriptionId(self.next_sub_id);
        self.next_sub_id += 1;
        self.watchers.push(Watcher {
            id,
            path: canonical,
            segments,
        });
        Ok(id)
    }

    pub fn unwatch(&mut self, id: SubscriptionId) {
        self.watchers.retain(|w| w.id != id);
    }

    pub fn dispose(&mut self) {
        self.watchers.clear();
    }

    #[must_use]
    pub fn active_watcher_count(&self) -> usize {
        self.watchers.len()
    }

    pub fn get(&self, path: &str) -> Result<Option<Value>, A2uiError> {
        let segments = parse_pointer_segments(path)?;
        if self.ui_overlay.is_empty() {
            return Ok(get_at_segments(&self.agent_root, &segments).cloned());
        }
        let canonical = format_pointer(&segments);
        if let Some(exact) = self.ui_overlay.get(&canonical) {
            return Ok(Some(exact.clone()));
        }
        for (ov_path, ov_val) in self.ui_overlay.iter().rev() {
            if let Some(rel) = strip_pointer_prefix(&canonical, ov_path) {
                let rel_segs = parse_pointer_segments(rel)?;
                return Ok(get_at_segments(ov_val, &rel_segs).cloned());
            }
        }
        let mut base = get_at_segments(&self.agent_root, &segments).cloned();
        for (ov_path, ov_val) in &self.ui_overlay {
            if let Some(rel) = strip_pointer_prefix(ov_path, &canonical) {
                let rel_segs = parse_pointer_segments(rel)?;
                let target = base.get_or_insert_with(|| Value::Object(Map::new()));
                match set_at_segments(target, &rel_segs, ov_val.clone()) {
                    Ok(()) | Err(A2uiError::Data { .. }) => {}
                    Err(other) => return Err(other),
                }
            }
        }
        Ok(base)
    }

    pub fn get_agent(&self, path: &str) -> Result<Option<Value>, A2uiError> {
        let segments = parse_pointer_segments(path)?;
        Ok(get_at_segments(&self.agent_root, &segments).cloned())
    }

    pub fn set(&mut self, path: &str, value: Value) -> Result<Vec<DataNotification>, A2uiError> {
        let segments = parse_pointer_segments(path)?;
        let before = self.snapshot_watcher_values()?;

        if value.is_null() {
            if segments.is_empty() {
                self.agent_root = Value::Object(Map::new());
            } else {
                let changed = delete_at_segments(&mut self.agent_root, &segments)?;
                if !changed {
                    return Ok(Vec::new());
                }
            }
        } else if segments.is_empty() {
            self.agent_root = value;
        } else {
            set_at_segments(&mut self.agent_root, &segments, value)?;
        }

        self.agent_version += 1;
        self.collect_notifications(&segments, &before)
    }

    pub fn delete(&mut self, path: &str) -> Result<Vec<DataNotification>, A2uiError> {
        self.set(path, Value::Null)
    }

    pub fn set_ui(&mut self, path: &str, value: Value) -> Result<Vec<DataNotification>, A2uiError> {
        let segments = parse_pointer_segments(path)?;
        let canonical = format_pointer(&segments);
        let before = self.snapshot_watcher_values()?;

        if value.is_null() {
            self.ui_overlay.remove(&canonical);
        } else {
            self.ui_overlay.insert(canonical, value);
        }
        self.ui_version += 1;
        self.collect_notifications(&segments, &before)
    }

    fn snapshot_watcher_values(&self) -> Result<Vec<Option<Value>>, A2uiError> {
        self.watchers.iter().map(|w| self.get(&w.path)).collect()
    }

    fn collect_notifications(
        &self,
        changed_segments: &[String],
        before: &[Option<Value>],
    ) -> Result<Vec<DataNotification>, A2uiError> {
        let mut out = Vec::new();
        for (idx, watcher) in self.watchers.iter().enumerate() {
            if !paths_related(&watcher.segments, changed_segments) {
                continue;
            }
            let after_val = self.get(&watcher.path)?;
            let prev_val = before.get(idx).and_then(|v| v.as_ref());
            if after_val.as_ref() != prev_val {
                out.push(DataNotification {
                    subscription_id: watcher.id,
                    watched_path: watcher.path.clone(),
                    value: after_val,
                });
            }
        }
        Ok(out)
    }
}
