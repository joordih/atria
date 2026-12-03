use std::sync::Arc;

use a2ui_core::catalog::{CatalogRegistry, REPORT_CATALOG_ID};
use a2ui_core::{BASIC_CATALOG_ID, Limits};
use a2ui_llm::{
    ArtifactStore, ArtifactToolDefinitions, CatalogPromptGenerator, InMemoryArtifactStore,
    LlmAttemptDriver, ToolHandler, ValidationRetryRunner,
};
use serde_json::{Value, json};

use crate::EVAL_PROMPTS;
use crate::report::EvalStats;

const CREATE_ARTIFACT_TOOL: &str = "create_artifact";
const MAX_RETRY_ATTEMPTS: usize = 3;
const CHART_KIND_ROTATION: [&str; 3] = ["line", "bar", "area"];
const MULTI_SERIES_THROUGHPUT_PROMPT_INDEX: usize = 2;

struct ScriptedEvalDriver {
    prompt_index: usize,
    title: String,
    inject_first_attempt_error: bool,
}

impl LlmAttemptDriver for ScriptedEvalDriver {
    fn next_tool_call(
        &mut self,
        attempt: usize,
        last_error: Option<&Value>,
    ) -> Result<(String, Value), String> {
        if attempt == 0 && self.inject_first_attempt_error {
            return Ok((
                CREATE_ARTIFACT_TOOL.to_string(),
                json!({
                    "title": self.title,
                    "catalog_id": REPORT_CATALOG_ID,
                    "messages": [{
                        "version": "1.0",
                        "createSurface": {
                            "surfaceId": "ignored_by_host",
                            "catalogId": REPORT_CATALOG_ID,
                            "components": [
                                {
                                    "id": "root",
                                    "component": "Chart",
                                    "kind": "bar",
                                    "title": "US vs EU Throughput",
                                    "series": [
                                        { "name": "US", "data": [{ "x": "W1", "y": 120 }] },
                                        { "name": "EU", "data": [{ "x": "W1", "y": 90 }] }
                                    ]
                                }
                            ]
                        }
                    }]
                }),
            ));
        }

        if attempt > 0
            && let Some(err) = last_error
        {
            let err_str = err.to_string();
            if !err_str.contains("UNSUPPORTED_IN_V1") && !err_str.contains("area") {
                return Err(format!("Unexpected retry feedback: {err_str}"));
            }
        }

        let chart_kind = CHART_KIND_ROTATION[self.prompt_index % CHART_KIND_ROTATION.len()];

        let series = if chart_kind == "area" {
            json!([
                { "name": "US", "data": [{ "x": "W1", "y": 120 }, { "x": "W2", "y": 155 }] },
                { "name": "EU", "data": [{ "x": "W1", "y": 90 }, { "x": "W2", "y": 115 }] }
            ])
        } else {
            json!([
                { "name": "Primary", "data": [{ "x": "Q1", "y": 100 }, { "x": "Q2", "y": 140 }] }
            ])
        };

        Ok((
            CREATE_ARTIFACT_TOOL.to_string(),
            json!({
                "title": self.title,
                "catalog_id": REPORT_CATALOG_ID,
                "messages": [{
                    "version": "1.0",
                    "createSurface": {
                        "surfaceId": "draft",
                        "catalogId": REPORT_CATALOG_ID,
                        "dataModel": {
                            "rows": [
                                { "item": "Core API", "score": 99.4, "status": "Active" },
                                { "item": "Worker Pool", "score": 98.1, "status": "Active" }
                            ]
                        },
                        "components": [
                            {
                                "id": "root",
                                "@catalogId": BASIC_CATALOG_ID,
                                "component": "Column",
                                "children": ["summary_callout", "kpi", "main_chart", "details_tbl", "snippet"]
                            },
                            {
                                "id": "summary_callout",
                                "component": "Callout",
                                "tone": "info",
                                "title": self.title,
                                "body": format!("Generated for prompt #{}: validated strictly against Report v1.", self.prompt_index + 1)
                            },
                            {
                                "id": "kpi",
                                "component": "Metric",
                                "label": "Reliability Index",
                                "value": "99.4%",
                                "delta": "+0.6%",
                                "deltaTone": "positive",
                                "sparkline": [97.8, 98.2, 98.9, 99.4]
                            },
                            {
                                "id": "main_chart",
                                "component": "Chart",
                                "kind": chart_kind,
                                "title": "Trend Overview",
                                "series": series
                            },
                            {
                                "id": "details_tbl",
                                "component": "Table",
                                "title": "Component Breakdown",
                                "searchable": true,
                                "columns": [
                                    { "key": "item", "label": "Component", "kind": "text", "sortable": true },
                                    { "key": "score", "label": "Score", "kind": "number", "sortable": true },
                                    { "key": "status", "label": "Status", "kind": "badge", "sortable": true }
                                ],
                                "rows": { "@path": "/rows" }
                            },
                            {
                                "id": "snippet",
                                "component": "CodeBlock",
                                "language": "sql",
                                "code": "SELECT component, score FROM telemetry ORDER BY score DESC;"
                            }
                        ]
                    }
                }]
            }),
        ))
    }
}

pub(crate) fn run_dry_eval() -> Result<EvalStats, String> {
    let catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    let system_prompt = CatalogPromptGenerator::build_system_prompt(
        &catalogs,
        &[BASIC_CATALOG_ID, REPORT_CATALOG_ID],
    );
    let tools = ArtifactToolDefinitions::claude_tools(&catalogs);
    println!(
        "[dry-run] system prompt {} chars, {} tool definition(s)",
        system_prompt.len(),
        tools.as_array().map_or(0, Vec::len)
    );

    let store = Arc::new(InMemoryArtifactStore::new());
    let handler = ToolHandler::new(
        catalogs,
        Limits::default(),
        Arc::clone(&store) as Arc<dyn ArtifactStore>,
    );
    let runner = ValidationRetryRunner::new(MAX_RETRY_ATTEMPTS);

    let mut stats = EvalStats::new(EVAL_PROMPTS.len());

    for (ix, prompt_text) in EVAL_PROMPTS.iter().enumerate() {
        let mut driver = ScriptedEvalDriver {
            prompt_index: ix,
            title: format!("Eval Report {}", ix + 1),
            inject_first_attempt_error: ix == MULTI_SERIES_THROUGHPUT_PROMPT_INDEX,
        };
        let res = runner.run(&handler, &mut driver)?;
        stats.record(res.outcome.is_ok(), res.attempts);
        println!(
            "[dry-run {}/{}] ok={} attempts={} prompt={}",
            ix + 1,
            EVAL_PROMPTS.len(),
            res.outcome.is_ok(),
            res.attempts,
            prompt_text
        );
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offline_eval_suite_converges_from_bar_multiseries_to_area() {
        let stats = run_dry_eval().expect("dry-run eval");
        assert_eq!(stats.total, 6);
        assert_eq!(stats.converged, 6);
        assert_eq!(stats.first_pass, 5);
        assert_eq!(stats.total_attempts, 7);
    }
}
