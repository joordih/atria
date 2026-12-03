use std::path::{Path, PathBuf};
use std::sync::Arc;

use a2ui_core::{
    LoadedResource, MediaUrlKind, ResourceLoader, SecurityError, WorkspaceResourceLoader,
};

struct RejectAllLoader;

impl ResourceLoader for RejectAllLoader {
    fn check_policy(&self, uri: &str) -> Result<MediaUrlKind, SecurityError> {
        Err(SecurityError::DomainNotAllowed {
            host: uri.to_string(),
        })
    }

    fn load(&self, uri: &str) -> Result<LoadedResource, SecurityError> {
        Err(SecurityError::DomainNotAllowed {
            host: uri.to_string(),
        })
    }
}

fn repository_root() -> PathBuf {
    let manifest_relative = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    match manifest_relative.canonicalize() {
        Ok(root) => root,
        Err(err) => {
            tracing::warn!(error = %err, "repository root unavailable, confining media to the working directory");
            PathBuf::from(".")
        }
    }
}

pub(crate) fn workspace_loader() -> Arc<dyn ResourceLoader> {
    match WorkspaceResourceLoader::new(repository_root()) {
        Ok(loader) => Arc::new(loader),
        Err(err) => {
            tracing::warn!(error = %err, "workspace resource loader unavailable, rejecting all media");
            Arc::new(RejectAllLoader)
        }
    }
}
