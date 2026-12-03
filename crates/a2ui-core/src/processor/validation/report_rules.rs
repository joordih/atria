use serde_json::Value;

use crate::catalog::REPORT_CATALOG_ID;
use crate::error::{A2uiError, ErrorCode, ValidationErrorDetail};
use crate::processor::MessageProcessor;
use crate::protocol::ComponentData;

impl MessageProcessor {
    pub(super) fn validate_report_specific_rules(
        &self,
        comp: &ComponentData,
        cat_id: &str,
        item_path: &str,
        surface_id: &str,
    ) -> Result<(), A2uiError> {
        let is_report = cat_id == REPORT_CATALOG_ID || cat_id == "report";
        if !is_report {
            return Ok(());
        }

        if comp.component == "Chart" {
            let kind = comp.props.get("kind").and_then(Value::as_str).unwrap_or("");
            let series_len = comp
                .props
                .get("series")
                .and_then(Value::as_array)
                .map_or(0, Vec::len);
            if matches!(kind, "line" | "bar") && series_len > 1 {
                return Err(A2uiError::Validation(Box::new(ValidationErrorDetail::new(ErrorCode::UnsupportedInV1, format!(
                        "Chart '{id}' with kind='{kind}' received {series_len} series, expected 1",
                        id = comp.id
                    )).with_path(format!("{item_path}/series")).with_surface_id(surface_id.to_string()).with_component_id(comp.id.clone()).with_component("Chart").with_hint(
                        "multiserie no soportado en v1, usa Area o separa en varios charts"
                            .to_string(),
                    ))));
            }

            if self.enforce_limits
                && let Some(series) = comp.props.get("series").and_then(Value::as_array)
            {
                for (s_ix, s) in series.iter().enumerate() {
                    if let Some(pts) = s.get("data").and_then(Value::as_array)
                        && pts.len() > self.limits.max_series_points
                    {
                        return Err(A2uiError::Validation(Box::new(
                            ValidationErrorDetail::new(
                                ErrorCode::LimitExceeded,
                                format!(
                                    "Chart series {s_ix} has {} points, exceeding limit {}",
                                    pts.len(),
                                    self.limits.max_series_points
                                ),
                            )
                            .with_path(format!("{item_path}/series/{s_ix}/data"))
                            .with_surface_id(surface_id.to_string())
                            .with_component_id(comp.id.clone())
                            .with_component("Chart")
                            .with_hint(
                                "Downsample or aggregate points before charting.".to_string(),
                            ),
                        )));
                    }
                }
            }
        }

        if self.enforce_limits
            && comp.component == "Table"
            && let Some(rows) = comp.props.get("rows").and_then(Value::as_array)
            && rows.len() > self.limits.max_table_rows
        {
            return Err(A2uiError::Validation(Box::new(
                ValidationErrorDetail::new(
                    ErrorCode::LimitExceeded,
                    format!(
                        "Table '{}' has {} inline rows, exceeding limit {}",
                        comp.id,
                        rows.len(),
                        self.limits.max_table_rows
                    ),
                )
                .with_path(format!("{item_path}/rows"))
                .with_surface_id(surface_id.to_string())
                .with_component_id(comp.id.clone())
                .with_component("Table")
                .with_hint("Paginate or slice rows using the `slice` function."),
            )));
        }

        if self.enforce_limits
            && comp.component == "CodeBlock"
            && let Some(code) = comp.props.get("code").and_then(Value::as_str)
        {
            let lines = code.lines().count();
            if lines > self.limits.max_code_block_lines {
                return Err(A2uiError::Validation(Box::new(
                    ValidationErrorDetail::new(
                        ErrorCode::LimitExceeded,
                        format!(
                            "CodeBlock '{}' has {lines} lines, exceeding limit {}",
                            comp.id, self.limits.max_code_block_lines
                        ),
                    )
                    .with_path(format!("{item_path}/code"))
                    .with_surface_id(surface_id.to_string())
                    .with_component_id(comp.id.clone())
                    .with_component("CodeBlock")
                    .with_hint("Show an excerpt or split the code listing."),
                )));
            }
        }

        Ok(())
    }
}
