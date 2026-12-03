use std::sync::Arc;
use std::time::Duration;

use a2ui_core::catalog::{CatalogRegistry, REPORT_CATALOG_ID};
use a2ui_core::{BASIC_CATALOG_ID, Limits};
use a2ui_llm::{
    ArtifactStore, ArtifactToolDefinitions, CatalogPromptGenerator, InMemoryArtifactStore,
    ToolHandler,
};
use serde_json::{Value, json};

use crate::EVAL_PROMPTS;
use crate::report::EvalStats;

const API_TIMEOUT: Duration = Duration::from_secs(120);
const MESSAGES_ENDPOINT: &str = "https://api.anthropic.com/v1/messages";
const ANTHROPIC_VERSION: &str = "2023-06-01";
const MODEL_ENV_VAR: &str = "ANTHROPIC_MODEL";
const DEFAULT_MODEL: &str = "claude-sonnet-5-5";
const MAX_OUTPUT_TOKENS: u32 = 4096;
const MAX_TURNS_PER_PROMPT: usize = 4;

struct ToolTurn {
    results: Vec<Value>,
    all_ok: bool,
}

fn run_tool_calls(handler: &ToolHandler, content: &[Value]) -> ToolTurn {
    let mut results = Vec::new();
    let mut all_ok = true;
    for block in content {
        if block.get("type").and_then(Value::as_str) != Some("tool_use") {
            continue;
        }
        let id = block.get("id").and_then(Value::as_str).unwrap_or("");
        let name = block.get("name").and_then(Value::as_str).unwrap_or("");
        let input = block.get("input").cloned().unwrap_or(Value::Null);
        let outcome = handler.handle_tool_call(name, input);
        all_ok &= outcome.is_ok();
        results.push(json!({
            "type": "tool_result",
            "tool_use_id": id,
            "content": outcome.to_json().to_string(),
            "is_error": !outcome.is_ok()
        }));
    }
    ToolTurn { results, all_ok }
}

struct LiveSession {
    client: reqwest::Client,
    api_key: String,
    model: String,
    system_prompt: String,
    tools: Value,
}

impl LiveSession {
    async fn request_turn(&self, messages: &[Value]) -> Result<Vec<Value>, String> {
        let body = json!({
            "model": self.model,
            "max_tokens": MAX_OUTPUT_TOKENS,
            "system": self.system_prompt,
            "tools": self.tools,
            "messages": messages
        });
        let resp = self
            .client
            .post(MESSAGES_ENDPOINT)
            .header("x-api-key", &self.api_key)
            .header("anthropic-version", ANTHROPIC_VERSION)
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("HTTP error: {e}"))?;

        let status = resp.status();
        let payload: Value = resp
            .json()
            .await
            .map_err(|e| format!("Decode error: {e}"))?;
        if !status.is_success() {
            return Err(format!("Anthropic API returned {status}: {payload}"));
        }
        payload
            .get("content")
            .and_then(Value::as_array)
            .cloned()
            .ok_or_else(|| format!("Response without content: {payload}"))
    }

    async fn run_prompt(
        &self,
        handler: &ToolHandler,
        prompt_text: &str,
    ) -> Result<(bool, usize), String> {
        let mut messages = vec![json!({ "role": "user", "content": prompt_text })];
        let mut attempts = 0usize;
        for _ in 0..MAX_TURNS_PER_PROMPT {
            attempts += 1;
            let content = self.request_turn(&messages).await?;
            messages.push(json!({ "role": "assistant", "content": content }));

            let turn = run_tool_calls(handler, &content);
            if turn.results.is_empty() {
                return Ok((false, attempts));
            }
            if turn.all_ok {
                return Ok((true, attempts));
            }
            messages.push(json!({ "role": "user", "content": turn.results }));
        }
        Ok((false, attempts))
    }
}

pub(crate) async fn run_live_claude_eval(api_key: &str) -> Result<EvalStats, String> {
    let catalogs = CatalogRegistry::with_defaults().map_err(|e| e.to_string())?;
    let system_prompt = CatalogPromptGenerator::build_system_prompt(
        &catalogs,
        &[BASIC_CATALOG_ID, REPORT_CATALOG_ID],
    );
    let tools = ArtifactToolDefinitions::claude_tools(&catalogs);

    let store = Arc::new(InMemoryArtifactStore::new());
    let handler = ToolHandler::new(
        catalogs,
        Limits::default(),
        Arc::clone(&store) as Arc<dyn ArtifactStore>,
    );
    let client = reqwest::Client::builder()
        .timeout(API_TIMEOUT)
        .build()
        .map_err(|e| format!("HTTP client error: {e}"))?;
    let model = crate::env_var(MODEL_ENV_VAR).unwrap_or_else(|| DEFAULT_MODEL.to_string());
    let session = LiveSession {
        client,
        api_key: api_key.to_string(),
        model,
        system_prompt,
        tools,
    };

    let mut stats = EvalStats::new(EVAL_PROMPTS.len());
    for (ix, prompt_text) in EVAL_PROMPTS.iter().enumerate() {
        let (converged, attempts) = session.run_prompt(&handler, prompt_text).await?;
        stats.record(converged, attempts);
        println!(
            "[live {}/{}] converged={converged} attempts={attempts}",
            ix + 1,
            EVAL_PROMPTS.len(),
        );
    }
    Ok(stats)
}
