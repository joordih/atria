pub mod catalog;
pub mod data_model;
pub mod error;
pub mod expressions;
pub mod functions;
pub mod limits;
pub mod node_resolver;
pub mod processor;
pub mod protocol;
pub mod regex_guard;
pub mod rpc;
pub mod security;
pub mod snapshot;
pub mod surface;

pub use catalog::{
    AllowedCallers, BASIC_CATALOG_ALT_ID, BASIC_CATALOG_ID, Catalog, CatalogComponentSpec,
    CatalogFunctionSpec, CatalogRegistry, REPORT_CATALOG_ID,
};
pub use data_model::{DataContext, DataModel, DataNotification, SubscriptionId};
pub use error::{
    A2uiError, ErrorCategory, ErrorCode, RpcErrorCode, StructuredError, UnknownErrorCode,
    ValidationErrorDetail,
};
pub use expressions::{
    ExpressionPart, coerce_to_bool, coerce_to_number, coerce_to_string, parse_expression_template,
};
pub use functions::{
    CollectionCache, EvalContext, FunctionMeta, FunctionRegistry, ValidationResult,
};
pub use limits::{Limits, ValidationConfig};
pub use node_resolver::{
    NodeResolver, NodeStatus, ResolutionDiff, ResolvedAccessibility, ResolvedNode, ResolvedProp,
};
pub use processor::{AppliedBatch, DispatchActionOptions, MessageProcessor};
pub use protocol::{
    AccessibilityAttributes, ActionPayload, AgentToRendererMessage, CallAgentFunctionPayload,
    CallFunctionPayload, CallRendererFunctionPayload, CheckRule, ComponentData,
    CreateSurfaceMessage, CreateSurfacePayload, DeleteSurfacePayload, ErrorPayload,
    FunctionErrorDetail, FunctionResponsePayload, LiveMode, PROTOCOL_VERSION, RendererCapabilities,
    RendererDataModel, RendererToAgentMessage, UpdateComponentsPayload, UpdateDataModelPayload,
    is_valid_identifier,
};
pub use regex_guard::SafeRegex;
pub use rpc::{OutboundOutcome, RpcState};
pub use security::{
    LoadedResource, MediaUrlKind, ResourceLoader, SecurityError, WorkspaceResourceLoader,
    validate_media_url, validate_svg_path,
};
pub use snapshot::{
    canonical_json, canonical_sha256, normalize_json_value, snapshot_canonical_bytes,
    snapshot_hash, snapshot_surface,
};
pub use surface::{SurfaceModel, SurfaceRegistry};
