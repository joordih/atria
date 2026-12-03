pub mod a11y;
pub mod catalog_api;
pub mod catalogs;
pub mod fonts;
pub mod markdown;
pub mod runtime;
pub mod state_cache;
pub mod surface_view;
mod tokens;

pub use a11y::{
    AccessibilityNodeInfo, AccessibilityTreeSnapshot, effective_accessible_label, is_node_hidden,
    maybe_live_region,
};
pub use catalog_api::{
    CatalogBuilder, RegisteredCatalog, RenderComponent, RenderContext, RendererCatalogRegistry,
};
pub use catalogs::basic::build_basic_catalog;
pub use catalogs::report::build_report_catalog;
pub use fonts::{ARTIFACT_FONT_FAMILY, register_artifact_fonts};
pub use markdown::{InlineSpan, MarkdownBlock, ParsedMarkdown, parse_restricted_markdown};
pub use runtime::{A2uiRuntime, ActionTrigger, RuntimeEvent, ViewTreeNode};
pub use state_cache::WidgetStateCache;
pub use surface_view::{SurfaceEvent, SurfaceView};
