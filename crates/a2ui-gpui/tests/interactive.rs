use std::path::Path;
use std::sync::{Arc, Mutex};

use a2ui_core::limits::Limits;
use a2ui_core::{
    ResourceLoader, SecurityError, WorkspaceResourceLoader, snapshot_canonical_bytes, snapshot_hash,
};
use a2ui_gpui::{A2uiRuntime, RuntimeEvent, SurfaceEvent, SurfaceView};
use gpui_kit::test::TestWindowExt;
use gpui_kit::{
    AppContext as _, Entity, Focusable as _, SharedString, TestAppContext, WindowOptions,
};
use serde_json::{Value, json};

fn load_fixture(rel: &str) -> Vec<Value> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures")
        .join(rel);
    let raw = std::fs::read_to_string(&path)
        .unwrap_or_else(|e| panic!("read fixture {}: {e}", path.display()));
    serde_json::from_str(&raw)
        .unwrap_or_else(|e| panic!("parse fixture json {}: {e}", path.display()))
}

#[gpui_kit::test]
fn fixtures_render_and_canonical_snapshot_roundtrips_identically(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    let loader =
        Arc::new(WorkspaceResourceLoader::new(env!("CARGO_MANIFEST_DIR")).expect("loader"));

    for (fixture_file, surface_id) in [
        ("atria_overview.json", "atria_overview"),
        ("quarterly_report.json", "quarterly_report"),
        ("basic_catalog_gallery.json", "basic_gallery"),
        ("multi_surface.json", "surface_summary"),
    ] {
        let msgs = load_fixture(fixture_file);
        let runtime: Entity<A2uiRuntime> =
            cx.new(|_| A2uiRuntime::with_default_catalogs(Arc::clone(&loader) as _).expect("rt"));
        runtime
            .update(cx, |rt, cx| rt.apply_messages_json(&msgs, cx))
            .unwrap_or_else(|e| panic!("fixture '{fixture_file}' failed validation: {e:?}"));

        let (handle, _view) = cx
            .update(|cx| {
                gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| {
                    cx.new(|cx| SurfaceView::new(runtime.clone(), surface_id, cx))
                })
            })
            .expect("open_window");

        cx.update_window(handle, |_, window, cx| {
            window.render_frame(cx);
        })
        .expect("render_frame");

        let tree = cx
            .update(|cx| runtime.update(cx, |rt, _| rt.view_tree_snapshot(surface_id)))
            .expect("view_tree_snapshot");
        assert_eq!(tree.id, "root");

        let snap1 = cx
            .update(|cx| runtime.read(cx).snapshot(surface_id))
            .expect("snapshot1");
        let bytes1 = snapshot_canonical_bytes(&snap1).expect("bytes1");
        let hash1 = snapshot_hash(&snap1).expect("hash1");

        let runtime2: Entity<A2uiRuntime> =
            cx.new(|_| A2uiRuntime::with_default_catalogs(Arc::clone(&loader) as _).expect("rt2"));
        runtime2
            .update(cx, |rt, cx| rt.restore_snapshot(&snap1, cx))
            .expect("restore_snapshot");
        let snap2 = cx
            .update(|cx| runtime2.read(cx).snapshot(surface_id))
            .expect("snapshot2");
        let bytes2 = snapshot_canonical_bytes(&snap2).expect("bytes2");
        let hash2 = snapshot_hash(&snap2).expect("hash2");

        assert_eq!(
            bytes1, bytes2,
            "canonical snapshot mismatch for '{fixture_file}'"
        );
        assert_eq!(
            hash1, hash2,
            "canonical snapshot hash mismatch for '{fixture_file}'"
        );
    }
}

#[gpui_kit::test]
fn local_ui_state_emits_zero_agent_traffic_and_focus_survives_agent_updates(
    cx: &mut TestAppContext,
) {
    cx.update(|cx| {
        gpui_kit::init(cx);
        cx.set_reduce_motion(true);
    });

    let loader =
        Arc::new(WorkspaceResourceLoader::new(env!("CARGO_MANIFEST_DIR")).expect("loader"));
    let outbound_events = Arc::new(Mutex::new(Vec::<String>::new()));
    let outbound_for_rt = Arc::clone(&outbound_events);

    let runtime: Entity<A2uiRuntime> = cx.new(|cx| {
        let rt = A2uiRuntime::with_default_catalogs(loader).expect("rt");
        cx.subscribe_self(move |_, ev, _| {
            if let RuntimeEvent::OutboundMessages(msgs) = ev {
                outbound_for_rt
                    .lock()
                    .expect("lock")
                    .extend(msgs.iter().map(|m| format!("{m:?}")));
            }
        })
        .detach();
        rt
    });

    let msgs = load_fixture("quarterly_report.json");
    runtime
        .update(cx, |rt, cx| rt.apply_messages_json(&msgs, cx))
        .expect("apply quarterly_report");

    let initial_snap = cx
        .update(|cx| {
            snapshot_canonical_bytes(&runtime.read(cx).snapshot("quarterly_report").expect("snap"))
        })
        .expect("initial bytes");

    let (handle, view) = cx
        .update(|cx| {
            let opts = WindowOptions {
                window_bounds: Some(gpui_kit::WindowBounds::Windowed(gpui_kit::Bounds::new(
                    gpui_kit::point(gpui_kit::px(0.), gpui_kit::px(0.)),
                    gpui_kit::size(gpui_kit::px(1280.), gpui_kit::px(1800.)),
                ))),
                ..Default::default()
            };
            gpui_kit::open_window(opts, cx, |_, cx| {
                cx.new(|cx| SurfaceView::new(runtime.clone(), "quarterly_report", cx))
            })
        })
        .expect("open_window");

    let surface_actions = Arc::new(Mutex::new(Vec::<String>::new()));
    let surface_actions_sub = Arc::clone(&surface_actions);
    cx.update(|cx| {
        cx.subscribe(&view, move |_, ev, _| {
            if let SurfaceEvent::Action(act) = ev {
                surface_actions_sub
                    .lock()
                    .expect("lock")
                    .push(act.name.clone());
            }
        })
        .detach();
    });

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("first render_frame");

    let input_el_id = SharedString::from("a2ui-input:root/children/4/children/0");
    cx.update_window(handle, |_, window, cx| {
        window.click(input_el_id.clone(), cx);
        window.input("NA", cx);
        window.render_frame(cx);
    })
    .expect("type into filter input");

    assert!(
        outbound_events.lock().expect("lock").is_empty(),
        "local UI filtering must emit 0 outbound agent messages"
    );
    assert!(
        surface_actions.lock().expect("lock").is_empty(),
        "local UI filtering must emit 0 SurfaceEvent::Action events"
    );
    let after_ui_snap = cx
        .update(|cx| {
            snapshot_canonical_bytes(&runtime.read(cx).snapshot("quarterly_report").expect("snap"))
        })
        .expect("after bytes");
    assert_eq!(
        initial_snap, after_ui_snap,
        "UI edits must not alter committed snapshot"
    );

    let was_focused = cx
        .update_window(handle, |_, window, cx| {
            let rt = runtime.read(cx);
            let cached = rt
                .cache()
                .inputs
                .get(&(
                    "quarterly_report".to_string(),
                    "root/children/4/children/0".to_string(),
                ))
                .expect("cached input");
            cached.entity.read(cx).focus_handle(cx).is_focused(window)
        })
        .expect("check focus before agent update");
    assert!(was_focused, "input should be focused before agent update");

    runtime
        .update(cx, |rt, cx| {
            rt.apply_messages_json(
                &[json!({
                    "version": "1.0",
                    "updateDataModel": {
                        "surfaceId": "quarterly_report",
                        "path": "/kpis/latency",
                        "value": 38
                    }
                })],
                cx,
            )
        })
        .expect("agent updateDataModel");

    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
    })
    .expect("re-render after agent update");

    let (still_focused, current_text) = cx
        .update_window(handle, |_, window, cx| {
            let rt = runtime.read(cx);
            let cached = rt
                .cache()
                .inputs
                .get(&(
                    "quarterly_report".to_string(),
                    "root/children/4/children/0".to_string(),
                ))
                .expect("cached input");
            (
                cached.entity.read(cx).focus_handle(cx).is_focused(window),
                cached.entity.read(cx).value().to_string(),
            )
        })
        .expect("check focus after agent update");
    assert!(still_focused, "keyboard focus must survive agent update");
    assert_eq!(current_text, "NA");

    let btn_el_id = SharedString::from("a2ui-btn:root/children/7/children/0");
    cx.update_window(handle, |_, window, cx| {
        window.click(btn_el_id, cx);
        window.render_frame(cx);
    })
    .expect("click action button");

    let fired = surface_actions.lock().expect("lock").clone();
    assert_eq!(fired, vec!["generate_cohort_breakdown".to_string()]);
}

#[gpui_kit::test]
fn limits_and_workspace_resource_loader_confinement(cx: &mut TestAppContext) {
    cx.update(|cx| {
        gpui_kit::init(cx);
    });

    let dir = tempfile::tempdir().expect("tempdir");
    let root_dir = dir.path().join("workspace");
    let outside_dir = dir.path().join("outside");
    std::fs::create_dir_all(&root_dir).expect("mkdir root");
    std::fs::create_dir_all(&outside_dir).expect("mkdir outside");
    std::fs::write(root_dir.join("ok.txt"), b"safe").expect("write ok");
    std::fs::write(outside_dir.join("secret.txt"), b"secret").expect("write secret");

    #[cfg(unix)]
    std::os::unix::fs::symlink(
        outside_dir.join("secret.txt"),
        root_dir.join("escape_link.txt"),
    )
    .expect("symlink");

    let loader = WorkspaceResourceLoader::new(&root_dir)
        .expect("loader")
        .with_allowed_domain("cdn.trusted.example");

    assert!(loader.load("ok.txt").is_ok());
    assert!(matches!(
        loader.load("../outside/secret.txt"),
        Err(SecurityError::PathEscapesWorkspace { .. })
    ));
    #[cfg(unix)]
    assert!(matches!(
        loader.load("escape_link.txt"),
        Err(SecurityError::PathEscapesWorkspace { .. })
    ));
    assert!(matches!(
        loader.check_policy("https://evil.example/exfil.png"),
        Err(SecurityError::DomainNotAllowed { .. })
    ));
    assert!(
        loader
            .check_policy("https://cdn.trusted.example/chart.png")
            .is_ok()
    );

    let rt: Entity<A2uiRuntime> = cx.new(|_| {
        let mut r = A2uiRuntime::with_default_catalogs(Arc::new(loader)).expect("rt");
        r.set_limits(Limits {
            max_components_per_surface: 2,
            ..Limits::default()
        });
        r
    });
    let err = rt.update(cx, |r, cx| {
        r.apply_messages_json(
            &[json!({
                "version": "1.0",
                "createSurface": {
                    "surfaceId": "too_many",
                    "catalogId": a2ui_core::BASIC_CATALOG_ID,
                    "components": [
                        { "id": "root", "component": "Column", "children": ["a", "b"] },
                        { "id": "a", "component": "Text", "text": "1" },
                        { "id": "b", "component": "Text", "text": "2" }
                    ]
                }
            })],
            cx,
        )
    });
    assert!(
        err.is_err(),
        "exceeding max_components_per_surface must error"
    );
}
