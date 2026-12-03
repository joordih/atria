use std::collections::BTreeMap;

use crate::error::{ErrorCode, StructuredError};
use crate::processor::MessageProcessor;
use crate::protocol::{
    ErrorPayload, PROTOCOL_VERSION, RendererCapabilities, RendererCapabilitiesV1,
    RendererDataModel, RendererToAgentMessage,
};

impl MessageProcessor {
    #[must_use]
    pub fn get_renderer_capabilities(&self, include_inline_catalogs: bool) -> RendererCapabilities {
        let supported_catalog_ids = self.catalogs.catalog_ids();
        let inline_catalogs =
            include_inline_catalogs.then(|| self.catalogs.iter().map(|c| c.to_json()).collect());
        RendererCapabilities {
            v1_0: RendererCapabilitiesV1 {
                supported_catalog_ids,
                inline_catalogs,
            },
        }
    }

    #[must_use]
    pub fn get_renderer_data_model(&self) -> RendererDataModel {
        let mut surfaces = BTreeMap::new();
        for (sid, surface) in self.surfaces.surfaces() {
            if surface.send_data_model() && surface.protocol_version() == PROTOCOL_VERSION {
                surfaces.insert(sid.clone(), surface.data_model().agent_root().clone());
            }
        }
        RendererDataModel {
            version: PROTOCOL_VERSION.to_string(),
            surfaces,
        }
    }

    #[must_use]
    pub fn get_renderer_data_model_for_version(&self, version: &str) -> Option<RendererDataModel> {
        let mut surfaces = BTreeMap::new();
        for (sid, surface) in self.surfaces.surfaces() {
            if surface.send_data_model() && surface.protocol_version() == version {
                surfaces.insert(sid.clone(), surface.data_model().agent_root().clone());
            }
        }
        if surfaces.is_empty() {
            None
        } else {
            Some(RendererDataModel {
                version: version.to_string(),
                surfaces,
            })
        }
    }

    pub(super) fn emit_renderer_error(&mut self, err: &StructuredError) {
        let is_validation = matches!(
            err.code.parse(),
            Ok(ErrorCode::ValidationFailed
                | ErrorCode::UnallowedParent
                | ErrorCode::UnallowedChild)
        );
        let rel_path = err.path.as_deref().map(normalize_renderer_error_path);
        if is_validation && (err.surface_id.is_some() || rel_path.is_some()) && err.hint.is_none() {
            self.outbound_messages
                .push(RendererToAgentMessage::error(ErrorPayload {
                    code: err.code.clone(),
                    message: err.message.clone(),
                    surface_id: err.surface_id.clone(),
                    function_call_id: None,
                    path: rel_path,
                    extra: BTreeMap::new(),
                }));
        } else if err.surface_id.is_some() || err.function_call_id.is_some() || err.hint.is_some() {
            let fcid = err.function_call_id.clone().or_else(|| {
                (err.code == ErrorCode::InvalidFunctionCall.as_str())
                    .then(|| err.hint.clone())
                    .flatten()
            });
            let (surface_id, function_call_id) = if fcid.is_some() {
                (None, fcid)
            } else {
                (err.surface_id.clone(), None)
            };
            self.outbound_messages
                .push(RendererToAgentMessage::error(ErrorPayload {
                    code: err.code.clone(),
                    message: err.message.clone(),
                    surface_id,
                    function_call_id,
                    path: None,
                    extra: BTreeMap::new(),
                }));
        }
    }
}

pub(super) fn normalize_renderer_error_path(raw: &str) -> String {
    if raw.starts_with('/') {
        return raw.to_string();
    }
    if let Some(rest) = raw.strip_prefix("messages.")
        && let Some((_, after_idx)) = rest.split_once('.')
    {
        for action in [
            "updateComponents.",
            "createSurface.",
            "updateDataModel.",
            "deleteSurface.",
            "callRendererFunction.",
        ] {
            if let Some(sub) = after_idx.strip_prefix(action) {
                return if sub.starts_with('/') {
                    sub.to_string()
                } else {
                    format!("/{sub}")
                };
            }
        }
        return if after_idx.starts_with('/') {
            after_idx.to_string()
        } else {
            format!("/{after_idx}")
        };
    }
    format!("/{raw}")
}
