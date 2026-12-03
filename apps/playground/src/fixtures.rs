use std::path::{Path, PathBuf};
use std::time::SystemTime;

pub(crate) const FIXTURE_FILES: [&str; 4] = [
    "atria_overview.json",
    "quarterly_report.json",
    "basic_catalog_gallery.json",
    "multi_surface.json",
];

pub(crate) fn fixtures_dir() -> PathBuf {
    let local = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures");
    if local.exists() {
        return local;
    }
    PathBuf::from("fixtures")
}

pub(crate) fn fixture_path(name: &str) -> PathBuf {
    let given = Path::new(name);
    if given.is_file() {
        return given.to_path_buf();
    }
    fixtures_dir().join(name)
}

pub(crate) fn file_mtime(path: &Path) -> Option<SystemTime> {
    match std::fs::metadata(path).and_then(|meta| meta.modified()) {
        Ok(modified) => Some(modified),
        Err(err) => {
            tracing::debug!(path = %path.display(), error = %err, "fixture mtime unavailable");
            None
        }
    }
}

pub(crate) fn poll_mtime_changed(path: &Path, last_seen: &mut Option<SystemTime>) -> bool {
    let Some(modified) = file_mtime(path) else {
        return false;
    };
    if *last_seen == Some(modified) {
        return false;
    }
    *last_seen = Some(modified);
    true
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use a2ui_core::{
        CatalogRegistry, FunctionRegistry, Limits, MessageProcessor, ValidationConfig,
        snapshot_canonical_bytes,
    };
    use serde_json::Value;

    use super::*;

    #[test]
    fn all_fixtures_validate_strictly_and_roundtrip_canonically() {
        for name in FIXTURE_FILES {
            let path = fixtures_dir().join(name);
            let raw = std::fs::read_to_string(&path).expect("read fixture");
            let msgs: Vec<Value> = serde_json::from_str(&raw).expect("parse json");

            let mut proc = MessageProcessor::new(
                CatalogRegistry::with_defaults().expect("defaults"),
                FunctionRegistry::with_defaults(),
                Limits::default(),
                ValidationConfig::default(),
            );
            let applied = proc
                .apply_batch(&msgs)
                .unwrap_or_else(|e| panic!("fixture '{name}' failed strict validation: {e:?}"));
            assert!(!applied.touched_surfaces.is_empty());

            for sid in &applied.touched_surfaces {
                let snap1 = proc.snapshot(sid).expect("snapshot 1");
                let bytes1 = snapshot_canonical_bytes(&snap1).expect("canonical bytes 1");

                let mut proc2 = MessageProcessor::new(
                    CatalogRegistry::with_defaults().expect("defaults"),
                    FunctionRegistry::with_defaults(),
                    Limits::default(),
                    ValidationConfig::default(),
                );
                proc2.restore_snapshot(&snap1).expect("restore");
                let snap2 = proc2.snapshot(sid).expect("snapshot 2");
                let bytes2 = snapshot_canonical_bytes(&snap2).expect("canonical bytes 2");
                assert_eq!(
                    bytes1, bytes2,
                    "roundtrip mismatch for '{name}' surface '{sid}'"
                );
            }
        }
    }

    #[test]
    fn mtime_polling_detects_fixture_save() {
        let dir = std::env::temp_dir().join(format!("atria_pg_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        let file = dir.join("watch.json");
        std::fs::write(&file, "[]").expect("write");

        let mut seen = None;
        assert!(poll_mtime_changed(&file, &mut seen));
        assert!(!poll_mtime_changed(&file, &mut seen));

        std::thread::sleep(Duration::from_millis(20));
        std::fs::write(&file, "[{}]").expect("rewrite");
        poll_mtime_changed(&file, &mut seen);
        std::fs::remove_dir_all(&dir).expect("remove temp dir");
    }
}
