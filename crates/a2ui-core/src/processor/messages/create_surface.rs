use serde_json::Value;

use crate::data_model::encode_pointer_segment;
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::limits::ValidationConfig;
use crate::processor::{AppliedBatch, MessageProcessor};
use crate::protocol::validate_extensions;
use crate::surface::{SurfaceModel, SurfaceRegistry};

const ALLOWED_CREATE_KEYS: [&str; 7] = [
    "surfaceId",
    "catalogId",
    "sendDataModel",
    "components",
    "dataModel",
    "metadata",
    "theme",
];

impl MessageProcessor {
    pub(super) fn handle_create_surface(
        &self,
        body: &Value,
        msg_idx: usize,
        msg_version: &str,
        cfg: &ValidationConfig,
        surfaces: &mut SurfaceRegistry,
        applied: &mut AppliedBatch,
    ) -> Result<(), A2uiError> {
        let obj = body.as_object().ok_or_else(|| {
            A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "createSurface must be an object",
                )
                .with_path(format!("messages.{msg_idx}.createSurface")),
            ))
        })?;

        let surface_id = obj
            .get("surfaceId")
            .and_then(Value::as_str)
            .ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "createSurface.surfaceId must be a string",
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.surfaceId")),
                ))
            })?
            .to_string();

        if obj.contains_key("theme") && cfg.strict_mode {
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::ValidationFailed,
                    "'theme' is removed in A2UI v1.0 and invalid on createSurface",
                )
                .with_path(format!("messages.{msg_idx}.createSurface.theme"))
                .with_surface_id(surface_id),
            )));
        }

        for k in obj.keys() {
            if !ALLOWED_CREATE_KEYS.contains(&k.as_str()) {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        format!("Unexpected property '{k}' in createSurface"),
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.{k}"))
                    .with_surface_id(surface_id),
                )));
            }
        }

        if surfaces.contains(&surface_id) {
            return Err(A2uiError::Integrity {
                message: format!("Surface '{surface_id}' already exists"),
                surface_id: Some(surface_id),
                path: Some(format!("messages.{msg_idx}.createSurface.surfaceId")),
            });
        }

        let catalog_id = match obj.get("catalogId") {
            None => None,
            Some(v) => {
                let cid = v
                    .as_str()
                    .ok_or_else(|| {
                        A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "createSurface.catalogId must be a string",
                            )
                            .with_path(format!("messages.{msg_idx}.createSurface.catalogId"))
                            .with_surface_id(surface_id.clone()),
                        ))
                    })?
                    .to_string();
                let cat = self.catalogs.get(&cid).ok_or_else(|| A2uiError::Catalog {
                    code: ErrorCode::CatalogNotFound,
                    message: format!("Catalog not found: {cid}"),
                    surface_id: Some(surface_id.clone()),
                })?;
                if cat.protocol_version != msg_version {
                    return Err(A2uiError::Catalog {
                        code: ErrorCode::CatalogNotFound,
                        message: format!(
                            "Catalog '{cid}' has incompatible protocolVersion '{}'",
                            cat.protocol_version
                        ),
                        surface_id: Some(surface_id),
                    });
                }
                Some(cid)
            }
        };

        let send_data_model = match obj.get("sendDataModel") {
            None => false,
            Some(v) => v.as_bool().ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "createSurface.sendDataModel must be a boolean",
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.sendDataModel"))
                    .with_surface_id(surface_id.clone()),
                ))
            })?,
        };

        let metadata = match obj.get("metadata") {
            None => None,
            Some(meta_val) => {
                let meta_obj = meta_val.as_object().ok_or_else(|| {
                    A2uiError::Validation(Box::new(
                        ValidationErrorDetail::new(
                            ErrorCode::ValidationFailed,
                            "createSurface.metadata must be an object",
                        )
                        .with_path(format!("messages.{msg_idx}.createSurface.metadata"))
                        .with_surface_id(surface_id.clone()),
                    ))
                })?;
                for mk in meta_obj.keys() {
                    if mk != "extensions" {
                        return Err(A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                format!("Unexpected key '{mk}' in createSurface.metadata"),
                            )
                            .with_path(format!("messages.{msg_idx}.createSurface.metadata.{mk}"))
                            .with_surface_id(surface_id.clone()),
                        )));
                    }
                }
                if let Some(ext_val) = meta_obj.get("extensions") {
                    let ext_map = ext_val.as_object().ok_or_else(|| {
                        A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::ValidationFailed,
                                "createSurface.metadata.extensions must be an object",
                            )
                            .with_path(format!(
                                "messages.{msg_idx}.createSurface.metadata.extensions"
                            ))
                            .with_surface_id(surface_id.clone()),
                        ))
                    })?;
                    validate_extensions(
                        ext_map,
                        &format!("messages.{msg_idx}.createSurface.metadata.extensions"),
                        Some(&surface_id),
                    )?;
                }
                Some(meta_val.clone())
            }
        };

        let mut surface = SurfaceModel::new(&surface_id, catalog_id, send_data_model, metadata);
        surface.set_protocol_version(msg_version);
        surface.set_available_catalogs(self.catalogs.catalog_ids().into_iter().collect());

        if let Some(dm_val) = obj.get("dataModel") {
            let dm_obj = dm_val.as_object().ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "createSurface.dataModel must be an object",
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.dataModel"))
                    .with_surface_id(surface_id.clone()),
                ))
            })?;
            for (k, v) in dm_obj {
                let ptr = format!("/{}", encode_pointer_segment(k));
                surface.data_model_mut().set(&ptr, v.clone())?;
            }
        }

        if let Some(comps_val) = obj.get("components") {
            let comps_arr = comps_val.as_array().ok_or_else(|| {
                A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "createSurface.components must be an array",
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.components"))
                    .with_surface_id(surface_id.clone()),
                ))
            })?;
            if comps_arr.is_empty() {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::ValidationFailed,
                        "createSurface.components cannot be empty (minItems: 1)",
                    )
                    .with_path(format!("messages.{msg_idx}.createSurface.components"))
                    .with_surface_id(surface_id),
                )));
            }
            self.validate_and_merge_components(
                &mut surface,
                comps_arr,
                &format!("messages.{msg_idx}.createSurface.components"),
                cfg,
            )?;
        }

        surfaces.insert(surface);
        applied.touched_surfaces.push(surface_id);
        Ok(())
    }
}
