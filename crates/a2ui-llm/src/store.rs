use std::collections::BTreeMap;
use std::sync::{PoisonError, RwLock, RwLockReadGuard, RwLockWriteGuard};

use a2ui_core::CreateSurfaceMessage;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ArtifactVersion {
    pub artifact_id: String,
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    pub version: u64,
    pub hash: String,
    pub snapshot: CreateSurfaceMessage,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum StoreError {
    #[error("artifact '{artifact_id}' already has version {latest}")]
    VersionConflict { artifact_id: String, latest: u64 },
    #[error("artifact store unavailable: {0}")]
    Unavailable(String),
}

pub trait ArtifactStore: Send + Sync {
    fn next_artifact_id(&self) -> Result<String, StoreError>;

    fn get_latest(&self, artifact_id: &str) -> Result<Option<ArtifactVersion>, StoreError>;

    fn get_version(
        &self,
        artifact_id: &str,
        version: u64,
    ) -> Result<Option<ArtifactVersion>, StoreError>;

    fn list_versions(&self, artifact_id: &str) -> Result<Vec<ArtifactVersion>, StoreError>;

    fn list_artifact_ids(&self) -> Result<Vec<String>, StoreError>;

    fn put_version(&self, entry: ArtifactVersion) -> Result<(), StoreError>;
}

#[derive(Debug, Default)]
pub struct InMemoryArtifactStore {
    inner: RwLock<StoreState>,
}

#[derive(Debug, Default)]
struct StoreState {
    next_seq: u64,
    artifacts: BTreeMap<String, Vec<ArtifactVersion>>,
}

impl InMemoryArtifactStore {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    fn read(&self) -> RwLockReadGuard<'_, StoreState> {
        self.inner.read().unwrap_or_else(PoisonError::into_inner)
    }

    fn write(&self) -> RwLockWriteGuard<'_, StoreState> {
        self.inner.write().unwrap_or_else(PoisonError::into_inner)
    }
}

impl ArtifactStore for InMemoryArtifactStore {
    fn next_artifact_id(&self) -> Result<String, StoreError> {
        let mut state = self.write();
        state.next_seq += 1;
        Ok(format!("art_{}", state.next_seq))
    }

    fn get_latest(&self, artifact_id: &str) -> Result<Option<ArtifactVersion>, StoreError> {
        Ok(self
            .read()
            .artifacts
            .get(artifact_id)
            .and_then(|versions| versions.last().cloned()))
    }

    fn get_version(
        &self,
        artifact_id: &str,
        version: u64,
    ) -> Result<Option<ArtifactVersion>, StoreError> {
        Ok(self
            .read()
            .artifacts
            .get(artifact_id)
            .and_then(|versions| versions.iter().find(|v| v.version == version).cloned()))
    }

    fn list_versions(&self, artifact_id: &str) -> Result<Vec<ArtifactVersion>, StoreError> {
        Ok(self
            .read()
            .artifacts
            .get(artifact_id)
            .cloned()
            .unwrap_or_default())
    }

    fn list_artifact_ids(&self) -> Result<Vec<String>, StoreError> {
        Ok(self.read().artifacts.keys().cloned().collect())
    }

    fn put_version(&self, entry: ArtifactVersion) -> Result<(), StoreError> {
        let mut state = self.write();
        let versions = state
            .artifacts
            .entry(entry.artifact_id.clone())
            .or_default();
        if let Some(last) = versions.last()
            && entry.version <= last.version
        {
            return Err(StoreError::VersionConflict {
                artifact_id: entry.artifact_id,
                latest: last.version,
            });
        }
        versions.push(entry);
        Ok(())
    }
}
