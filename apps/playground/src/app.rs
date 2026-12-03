use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use a2ui_core::{snapshot_canonical_bytes, snapshot_hash};
use a2ui_gpui::{A2uiRuntime, RuntimeEvent, SurfaceEvent, SurfaceView};
use a2ui_llm::{ArtifactStore, ArtifactVersion, InMemoryArtifactStore, StoreError};
use gpui_kit::component::{Theme, ThemeMode};
use gpui_kit::{AppContext as _, Context, Entity, Window};
use serde_json::Value;

use crate::fixtures::{FIXTURE_FILES, file_mtime, fixture_path, poll_mtime_changed};
use crate::workspace::workspace_loader;

const INITIAL_SURFACE_ID: &str = "quarterly_report";
const INITIAL_ROUNDTRIP_STATUS: &str = "Ready";
const EVENT_LOG_CAPACITY: usize = 40;
const HOT_RELOAD_POLL_INTERVAL: Duration = Duration::from_millis(300);
const ROUNDTRIP_HASH_PREFIX_LEN: usize = 12;

pub(crate) struct PlaygroundApp {
    pub(crate) runtime: Entity<A2uiRuntime>,
    pub(crate) surface_view: Entity<SurfaceView>,
    pub(crate) store: Arc<InMemoryArtifactStore>,
    pub(crate) artifact_ids_by_surface: BTreeMap<String, String>,
    pub(crate) active_fixture: String,
    pub(crate) active_surface: String,
    last_mtime: Option<SystemTime>,
    pub(crate) event_log: Vec<String>,
    pub(crate) roundtrip_status: String,
    pub(crate) dark_mode: bool,
}

fn fallback_runtime(loader: Arc<dyn a2ui_core::ResourceLoader>) -> A2uiRuntime {
    A2uiRuntime::new(
        a2ui_core::catalog::CatalogRegistry::new(),
        a2ui_core::functions::FunctionRegistry::new(),
        a2ui_core::Limits::default(),
        a2ui_core::ValidationConfig::default(),
        loader,
    )
}

fn describe_surface_event(event: &SurfaceEvent) -> String {
    match event {
        SurfaceEvent::Action(act) => format!(
            "Action: {} (from {}, ctx={:?})",
            act.name, act.source_component_id, act.context
        ),
        SurfaceEvent::Error(err) => format!("Error [{}]: {}", err.code, err.message),
        SurfaceEvent::FunctionCall(fc) => format!(
            "FunctionCall: {} ({})",
            fc.call_function.call, fc.function_call_id
        ),
    }
}

impl PlaygroundApp {
    pub(crate) fn new(
        window: &mut Window,
        initial_file: Option<String>,
        dark_mode: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        if dark_mode {
            Theme::change(ThemeMode::Dark, Some(window), cx);
        }
        let initial = initial_file.unwrap_or_else(|| FIXTURE_FILES[0].to_string());
        let loader = workspace_loader();

        let runtime = cx.new(|_| {
            A2uiRuntime::with_default_catalogs(Arc::clone(&loader)).unwrap_or_else(|err| {
                tracing::error!("failed to initialize A2uiRuntime: {err}");
                fallback_runtime(Arc::clone(&loader))
            })
        });

        let store = Arc::new(InMemoryArtifactStore::new());
        let surface_view = cx.new(|cx| SurfaceView::new(runtime.clone(), INITIAL_SURFACE_ID, cx));

        cx.subscribe(&surface_view, |this, _, event, cx| {
            this.push_log(describe_surface_event(event));
            cx.notify();
        })
        .detach();

        cx.subscribe(&runtime, |this, _, event, cx| {
            if let RuntimeEvent::OutboundMessages(msgs) = event
                && !msgs.is_empty()
            {
                this.push_log(format!("Outbound batch: {} message(s)", msgs.len()));
                cx.notify();
            }
        })
        .detach();

        let mut app = Self {
            runtime,
            surface_view,
            store,
            artifact_ids_by_surface: BTreeMap::new(),
            active_fixture: initial.clone(),
            active_surface: INITIAL_SURFACE_ID.to_string(),
            last_mtime: None,
            event_log: Vec::new(),
            roundtrip_status: INITIAL_ROUNDTRIP_STATUS.to_string(),
            dark_mode,
        };

        app.load_fixture(&initial, cx);
        Self::watch_active_fixture(cx);
        app
    }

    fn watch_active_fixture(cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(HOT_RELOAD_POLL_INTERVAL)
                    .await;
                let app_still_open = this.update(cx, |this, cx| {
                    let path = fixture_path(&this.active_fixture);
                    if poll_mtime_changed(&path, &mut this.last_mtime) {
                        let name = this.active_fixture.clone();
                        this.load_fixture(&name, cx);
                        this.push_log(format!("Hot-reloaded {name}"));
                        cx.notify();
                    }
                });
                if app_still_open.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    pub(crate) fn push_log(&mut self, msg: String) {
        self.event_log.insert(0, msg);
        self.event_log.truncate(EVENT_LOG_CAPACITY);
    }

    pub(crate) fn load_fixture(&mut self, file_name: &str, cx: &mut Context<Self>) {
        self.active_fixture = file_name.to_string();
        let path = fixture_path(file_name);
        if let Some(modified) = file_mtime(&path) {
            self.last_mtime = Some(modified);
        }

        let raw = match std::fs::read_to_string(&path) {
            Ok(s) => s,
            Err(e) => {
                self.push_log(format!("Read error {}: {e}", path.display()));
                return;
            }
        };
        let msgs: Vec<Value> = match serde_json::from_str(&raw) {
            Ok(v) => v,
            Err(e) => {
                self.push_log(format!("JSON parse error {file_name}: {e}"));
                return;
            }
        };

        let res = self
            .runtime
            .update(cx, |rt, cx| rt.apply_messages_json(&msgs, cx));
        match res {
            Ok(applied) => {
                for sid in &applied.touched_surfaces {
                    self.record_snapshot_version(sid, cx);
                }
                if let Some(first) = applied.touched_surfaces.first() {
                    let active_surface_gone = !self
                        .runtime
                        .read(cx)
                        .surface_ids()
                        .contains(&self.active_surface);
                    if active_surface_gone
                        || !applied.touched_surfaces.contains(&self.active_surface)
                    {
                        self.select_surface(first, cx);
                    }
                }
                self.push_log(format!(
                    "Loaded {file_name}: {} surface(s)",
                    applied.touched_surfaces.len()
                ));
            }
            Err(errors) => {
                for err in errors {
                    self.push_log(format!("Validation [{}]: {}", err.code, err.message));
                }
            }
        }
    }

    pub(crate) fn select_surface(&mut self, surface_id: &str, cx: &mut Context<Self>) {
        self.active_surface = surface_id.to_string();
        self.surface_view.update(cx, |sv, cx| {
            sv.set_surface_id(surface_id, cx);
        });
    }

    fn record_snapshot_version(&mut self, surface_id: &str, cx: &mut Context<Self>) {
        if let Err(err) = self.store_snapshot_version(surface_id, cx) {
            self.push_log(format!("Version not recorded for {surface_id}: {err}"));
        }
    }

    fn store_snapshot_version(
        &mut self,
        surface_id: &str,
        cx: &mut Context<Self>,
    ) -> Result<(), StoreError> {
        let snap = match self.runtime.read(cx).snapshot(surface_id) {
            Ok(snap) => snap,
            Err(err) => {
                self.push_log(format!("Snapshot unavailable for {surface_id}: {err}"));
                return Ok(());
            }
        };
        let hash = match snapshot_hash(&snap) {
            Ok(hash) => hash,
            Err(err) => {
                self.push_log(format!("Snapshot hash failed for {surface_id}: {err}"));
                return Ok(());
            }
        };
        let art_id = if let Some(id) = self.artifact_ids_by_surface.get(surface_id) {
            id.clone()
        } else {
            let id = self.store.next_artifact_id()?;
            self.artifact_ids_by_surface
                .insert(surface_id.to_string(), id.clone());
            id
        };

        let next_ver = match self.store.get_latest(&art_id)? {
            Some(latest) if latest.hash == hash => return Ok(()),
            Some(latest) => latest.version + 1,
            None => 1,
        };

        self.store.put_version(ArtifactVersion {
            artifact_id: art_id,
            title: surface_id.to_string(),
            description: Some(self.active_fixture.clone()),
            version: next_ver,
            hash,
            snapshot: snap,
        })
    }

    pub(crate) fn verify_snapshot_roundtrip(&mut self, cx: &mut Context<Self>) {
        match self.compare_snapshot_roundtrip(cx) {
            Ok(status) => {
                self.roundtrip_status = status;
                self.push_log(self.roundtrip_status.clone());
            }
            Err(status) => self.roundtrip_status = status,
        }
    }

    fn compare_snapshot_roundtrip(&mut self, cx: &mut Context<Self>) -> Result<String, String> {
        let sid = self.active_surface.clone();
        let snap1 = self
            .runtime
            .read(cx)
            .snapshot(&sid)
            .map_err(|err| format!("Snapshot missing for {sid}: {err}"))?;
        let bytes1 = snapshot_canonical_bytes(&snap1)
            .map_err(|err| format!("Canonical serialization failed: {err}"))?;
        self.runtime
            .update(cx, |rt, cx| rt.restore_snapshot(&snap1, cx))
            .map_err(|errs| format!("Restore error: {errs:?}"))?;
        let snap2 = self
            .runtime
            .read(cx)
            .snapshot(&sid)
            .map_err(|err| format!("Second snapshot missing: {err}"))?;
        let bytes2 = snapshot_canonical_bytes(&snap2)
            .map_err(|err| format!("Second canonical serialization failed: {err}"))?;
        if bytes1 != bytes2 {
            return Ok("Round-trip MISMATCH".to_string());
        }
        let hash = snapshot_hash(&snap2).map_err(|err| format!("Round-trip hash failed: {err}"))?;
        let short_hash: String = hash.chars().take(ROUNDTRIP_HASH_PREFIX_LEN).collect();
        Ok(format!(
            "Round-trip byte-identical ({} bytes, #{short_hash})",
            bytes1.len()
        ))
    }
}
