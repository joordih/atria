# Embedding atria in a GPUI app

This guide shows how to add agent-made artifacts to a GPUI desktop app. The agent creates and edits A2UI documents through tool calls; the host validates them, stores every version and paints them natively.

## 1. Requirements

- **GPUI version.** `a2ui-gpui` is built against `gpui-kit 0.12` (gpui-pre 0.3.15). A binary cannot mix two GPUI versions, because `Entity`, `App` and `Window` would be different types, so the host must use the same version.
- **Rust 1.100 or newer.** The atria crates use edition 2024. A host on edition 2021 can depend on them without changes.
- **Layering.** `a2ui-core` and `a2ui-llm` have no GPUI or async-runtime dependency. Put them in whatever layer owns agents and storage, and keep `a2ui-gpui` in the UI layer.

## 2. Data flow

```
agent
  │ tool_use create_artifact { title, messages: [createSurface …] }
  ▼
host tool endpoint ── ToolHandler::handle_tool_call ── validates against catalogs
  │                              │
  │                              └─ ArtifactStore::put_version (your storage)
  ▼
tool_result { ok: true, artifact_id, version, hash }   or   { ok: false, errors[] }
  │
  ▼
chat UI shows an artifact card "Title · v2"
  │ open
  ▼
A2uiRuntime::restore_snapshot(&version.snapshot) → SurfaceView
  │ user clicks a Button with an action
  ▼
SurfaceEvent::Action(ActionPayload) → message back to the agent
```

## 3. Storage

`a2ui-llm` defines `ArtifactStore`. Every method returns `Result<_, StoreError>`:

- `next_artifact_id`, `get_latest`, `get_version`, `list_versions`, `list_artifact_ids`;
- `put_version(ArtifactVersion)`, which must return `StoreError::VersionConflict { artifact_id, latest }` when the version is not strictly newer than the latest stored one. `ToolHandler` turns that into a `VERSION_CONFLICT` tool error with a hint to re-read, and the agent recovers on its own.

`InMemoryArtifactStore` is enough for tests and prototypes. For persistence, one immutable file per version works well:

```
<data_dir>/artifacts/<artifact_id>/v<N>.json   # serialized ArtifactVersion
```

Create each file with `create_new` and map `AlreadyExists` to `VersionConflict`, so two concurrent writers cannot both win. Map other I/O errors to `StoreError::Unavailable`.

Make artifact ids global rather than per conversation, so an artifact can be reopened from another chat.

## 4. Tools and prompt

```rust
use std::sync::Arc;
use a2ui_core::{BASIC_CATALOG_ID, CatalogRegistry, Limits, REPORT_CATALOG_ID};
use a2ui_llm::{ArtifactToolDefinitions, CatalogPromptGenerator, ToolHandler};

let catalogs = CatalogRegistry::with_defaults()?;
let tools = ArtifactToolDefinitions::claude_tools(&catalogs);
let system = CatalogPromptGenerator::build_system_prompt(
    &catalogs,
    &[BASIC_CATALOG_ID, REPORT_CATALOG_ID],
);
let handler = ToolHandler::new(catalogs, Limits::default(), Arc::new(my_store));

// for each tool_use block from the model:
let outcome = handler.handle_tool_call(&name, input);
let content = outcome.to_json().to_string();
let is_error = !outcome.is_ok();
```

- `tools` is a JSON array in the Anthropic tool format. The tool descriptions list the catalog ids the host accepts.
- `system` explains the catalogs and the composition rules: a `Page` root, a `Hero`, `Section`s and `Grid`s, so the agent writes a document rather than a dashboard. Append it to your own system prompt.
- If the agent runs inside a CLI harness (for example Claude Code), expose the same three tools through an MCP server that calls `handle_tool_call`, and pass the prompt with the harness's system-prompt option.
- `ValidationRetryRunner` drives the fix-and-retry loop when you control the model calls directly. See `evals/claude` for a complete example.

## 5. Rendering

- Create **one** `A2uiRuntime` entity per window with `A2uiRuntime::with_default_catalogs(loader)`, and one `SurfaceView::new(runtime, surface_id, cx)` per pane.
- To open an artifact, call `runtime.restore_snapshot(&version.snapshot, cx)`. Switching versions works the same way; the restore is atomic and refreshes every view of that surface.
- `SurfaceView` caps content width at 960 px and centers it, so a wide pane still reads like a page.
- Local UI state (text typed into a filter, the active tab, focus) lives in the runtime, outside the snapshot. It sends nothing to the agent and survives agent updates.

## 6. Actions back to the agent

Subscribe to the view's `SurfaceEvent`s:

- `SurfaceEvent::Action(ActionPayload { name, surface_id, source_component_id, context, .. })`: format it as a user message for the conversation that owns the artifact, for example:

  ```
  [artifact art_12 v3] action "generate_cohort_breakdown" from btn_cohorts
  context: {"region":"NA"}
  ```
- `SurfaceEvent::Error`: render or binding errors. Log them; send them to the agent only if the user asks.
- `SurfaceEvent::FunctionCall`: catalog functions marked `agentOnly`. The default catalogs define none.

## 7. Theme

- Components paint with the active gpui-kit `Theme`, so artifacts follow the host's light and dark palettes automatically.
- The agent picks a per-document accent with `Page.accent`: indigo, blue, teal, emerald, amber, orange, rose, violet or slate. A2UI v1.0 no longer allows `theme` on `createSurface`.
- Artifacts are set in Geist, bundled with `a2ui-gpui` (`ARTIFACT_FONT_FAMILY`); code blocks use the theme monospace font.

## 8. Security checklist

- Build `WorkspaceResourceLoader::new(root)` with the narrowest root that makes sense, and add remote hosts only with `.with_allowed_domain(host)`. `Image` sources, including `data:` URIs (which are size-capped), go through this loader.
- Review `Limits` before exposing artifacts to untrusted agents: message size, components per surface, tree depth and `max_resolved_nodes`.
- Treat `ActionPayload.context` as untrusted input when you turn it into a prompt.

## 9. Known limitations

- The prompt generator omits component descriptions and the shape of nested objects (for example `Chart.data`). Agents sometimes need one retry to get them right.
- Not in v1: sub-message streaming, multi-series charts, pie and donut charts, thumbnails, full keyboard and screen-reader accessibility.
