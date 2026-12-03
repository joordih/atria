<p align="center">
  <img src="assets/readme-banner.png" alt="atria: agent-made artifacts, painted natively" width="100%">
</p>

<p align="center">
  <strong>Native <a href="https://a2ui.org">A2UI v1.0</a> renderer for <a href="https://www.gpui.rs">GPUI</a>, built for Claude-style artifacts in desktop apps.</strong>
</p>

<p align="center">
  <a href="#license"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-14b8a6"></a>
  <img alt="Rust 1.100+" src="https://img.shields.io/badge/rust-1.100%2B-ff8f6b">
  <img alt="A2UI v1.0" src="https://img.shields.io/badge/A2UI-v1.0-1d1d1f">
  <img alt="Built with GPUI" src="https://img.shields.io/badge/UI-GPUI-3b97f0">
</p>

<p align="center">
  <a href="#crates">Crates</a> ·
  <a href="#catalogs">Catalogs</a> ·
  <a href="#quick-start">Quick start</a> ·
  <a href="#embedding-in-a-gpui-app">Embedding</a> ·
  <a href="#security-model">Security</a> ·
  <a href="#development">Development</a>
</p>

## What it is

An agent describes a document (text, tables, charts, metrics, code, a few inputs and actions) as A2UI JSON through tool calls. atria validates every message against a catalog, keeps versioned snapshots and paints the result with GPUI components: no webview, no HTML and no code execution.

```
agent ──tool call──▶ a2ui-llm ──validate──▶ a2ui-core ──snapshot──▶ ArtifactStore
                                                 │
                                                 ▼
                                    a2ui-gpui: A2uiRuntime + SurfaceView ──▶ native pixels
```

## Status

Early (0.1). The protocol core passes the vendored upstream A2UI conformance suite. The public API may still change between commits; pin a revision.

## Crates

| Crate | What it does | GPUI |
|---|---|---|
| [`a2ui-core`](crates/a2ui-core) | Protocol types, message processing, data model, expressions and functions, catalog validation, limits, a confined `ResourceLoader`, canonical snapshots and hashes | No |
| [`a2ui-llm`](crates/a2ui-llm) | The `create_artifact` / `update_artifact` / `read_artifact` tools, the system prompt generated from catalogs, a validation retry loop and the `ArtifactStore` trait | No |
| [`a2ui-gpui`](crates/a2ui-gpui) | `A2uiRuntime` (a GPUI entity holding every surface), `SurfaceView`, and the Basic and Report catalogs | Yes |
| [`atria-playground`](apps/playground) | Hot-reloading viewer for fixture files, with version history and snapshot round-trip checks | Yes |
| [`atria-eval-claude`](evals/claude) | Tool-use evaluation harness against the Anthropic API, with an offline dry-run mode | No |

`a2ui-core` and `a2ui-llm` depend on neither GPUI nor an async runtime, so a host can validate and store artifacts in any layer and render them only in its UI layer.

## Catalogs

- **Basic** (upstream A2UI v1.0): `Text` with restricted Markdown, `Image`, `Icon`, `Video`, `AudioPlayer`, `Row`, `Column`, `List`, `Card`, `Tabs`, `Modal`, `Divider`, `Button`, `TextField`, `CheckBox`, `ChoicePicker`, `Slider`, `DateTimeInput`.
- **Report** ([`catalogs/report/v1`](catalogs/report/v1/catalog.json)): `Chart`, `Metric`, `Table`, `CodeBlock`, `Callout`, and the editorial components `Page`, `Hero`, `Section` and `Grid`, which make an artifact read as a designed document rather than a dashboard.

Artifacts are set in Geist, which `a2ui-gpui` bundles and registers the first time a `SurfaceView` is created; code blocks use the theme's monospace font.

Hosts can register their own catalogs with `CatalogBuilder` and a `RenderComponent` implementation per component.

## Quick start

Requirements: Rust 1.100 or newer. The GPUI crates are developed and tested on macOS; `a2ui-core` and `a2ui-llm` are platform-independent.

```bash
# open the showcase document (edit the file and it reloads; add --dark for dark mode)
cargo run -p atria-playground -- fixtures/atria_overview.json

# run the offline evaluation (no API key needed)
cargo run -p atria-eval-claude -- --dry-run

# run it against the Anthropic API
ANTHROPIC_API_KEY=... cargo run -p atria-eval-claude
```

Without `ANTHROPIC_API_KEY` the eval runs in dry-run mode. The live run uses `claude-sonnet-5-5` unless `ANTHROPIC_MODEL` says otherwise, and exits non-zero if any prompt fails to converge.

## Embedding in a GPUI app

```rust
use std::sync::Arc;
use a2ui_core::WorkspaceResourceLoader;
use a2ui_gpui::{A2uiRuntime, SurfaceEvent, SurfaceView};

let loader = Arc::new(WorkspaceResourceLoader::new(workspace_root)?);
let runtime = A2uiRuntime::with_default_catalogs(loader)?;
let runtime = cx.new(|_| runtime);

runtime.update(cx, |rt, cx| rt.apply_messages_json(&messages, cx))?;
let view = cx.new(|cx| SurfaceView::new(runtime.clone(), "my_surface", cx));

cx.subscribe(&view, |_, event, _| {
    if let SurfaceEvent::Action(action) = event {
        // send `action.name` and `action.context` back to the agent
    }
})
.detach();
```

The full walkthrough covers tools, storage, versions, actions, theming and security: [docs/embedding.md](docs/embedding.md).

## Security model

- The agent can only produce components and functions that the registered catalogs allow.
- Each message is checked against the A2UI JSON Schemas and against `Limits` (message size, components per surface, depth, resolved nodes) before it is applied.
- Regular expressions from agents are compiled by `SafeRegex`, which rejects patterns prone to catastrophic backtracking.
- Local files and remote URLs go through a `ResourceLoader`. The default `WorkspaceResourceLoader` stays inside one root directory, rejects symlink escapes and only allows remote hosts you list.
- The workspace forbids `unsafe` code and denies `unwrap`/`expect` outside tests.

See [SECURITY.md](SECURITY.md) to report a vulnerability.

## Development

```bash
cargo fmt --all -- --check
cargo clippy --workspace --all-targets --all-features -- -D warnings
cargo test --workspace --all-features
cargo check -p a2ui-gpui --no-default-features
```

CI runs the same checks on macOS. See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

Licensed under either of [Apache License 2.0](LICENSE-APACHE) or [MIT](LICENSE-MIT), at your option.

`conformance/vendor/` contains the A2UI specification, Basic catalog and conformance suite from [a2ui-project/a2ui](https://github.com/a2ui-project/a2ui) (commit in [`VENDOR_COMMIT.txt`](conformance/VENDOR_COMMIT.txt)), distributed under the [Apache License 2.0](conformance/LICENSE).

`crates/a2ui-gpui/assets/fonts/` contains [Geist](https://github.com/vercel/geist-font), which artifacts are rendered in, under the [SIL Open Font License 1.1](crates/a2ui-gpui/assets/fonts/Geist-OFL.txt).

The atria logo and the images in `assets/` are part of the project and may be used to refer to it.
