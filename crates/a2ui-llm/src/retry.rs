use serde_json::Value;

use crate::handler::{ToolHandler, ToolOutcome};

const DEFAULT_MAX_RETRIES: usize = 3;

pub trait LlmAttemptDriver {
    fn next_tool_call(
        &mut self,
        attempt: usize,
        last_error: Option<&Value>,
    ) -> Result<(String, Value), String>;
}

#[derive(Debug, Clone)]
pub struct RetryResult {
    pub attempts: usize,
    pub outcome: ToolOutcome,
}

pub struct ValidationRetryRunner {
    pub max_retries: usize,
}

impl Default for ValidationRetryRunner {
    fn default() -> Self {
        Self {
            max_retries: DEFAULT_MAX_RETRIES,
        }
    }
}

impl ValidationRetryRunner {
    #[must_use]
    pub const fn new(max_retries: usize) -> Self {
        Self { max_retries }
    }

    pub fn run(
        &self,
        handler: &ToolHandler,
        driver: &mut dyn LlmAttemptDriver,
    ) -> Result<RetryResult, String> {
        let mut last_failure: Option<ToolOutcome> = None;
        for attempt in 0..=self.max_retries {
            let last_err_json = last_failure.as_ref().map(ToolOutcome::to_json);
            let (tool_name, input) = driver.next_tool_call(attempt, last_err_json.as_ref())?;
            let outcome = handler.handle_tool_call(&tool_name, input);
            if outcome.is_ok() {
                return Ok(RetryResult {
                    attempts: attempt + 1,
                    outcome,
                });
            }
            last_failure = Some(outcome);
        }

        Ok(RetryResult {
            attempts: self.max_retries + 1,
            outcome: last_failure.unwrap_or(ToolOutcome::Err {
                ok: false,
                errors: Vec::new(),
            }),
        })
    }
}
