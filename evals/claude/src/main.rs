mod dry_run;
mod live;
mod report;

const DRY_RUN_FLAG: &str = "--dry-run";
const API_KEY_ENV_VAR: &str = "ANTHROPIC_API_KEY";

const EVAL_PROMPTS: [&str; 6] = [
    "Create an executive Q3 SaaS ARR & Net Revenue Retention dashboard with KPI sparklines and a sortable enterprise account table.",
    "Build a weekly backend latency telemetry report with a single-series line chart for p95 latency and a SQL query CodeBlock.",
    "Generate a comparative US vs EU request throughput report using a multi-series overlapping area chart and diagnostic callout.",
    "Design an engineering incident postmortem artifact with timeline metrics, impacted services table, and remediation checklist.",
    "Build a cloud spend breakdown by department using a bar chart, cost metrics, and searchable transaction ledger.",
    "Create an automated ML training evaluation summary comparing validation loss curves, epoch metrics, and Python config snippet.",
];

fn env_var(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(value) => Some(value),
        Err(std::env::VarError::NotPresent) => None,
        Err(err @ std::env::VarError::NotUnicode(_)) => {
            eprintln!("Ignoring {name}: {err}");
            None
        }
    }
}

fn live_api_key() -> Option<String> {
    env_var(API_KEY_ENV_VAR).filter(|key| !key.trim().is_empty())
}

#[tokio::main]
async fn main() {
    let force_dry = std::env::args().any(|a| a == DRY_RUN_FLAG);
    let res = match live_api_key() {
        Some(key) if !force_dry => live::run_live_claude_eval(&key).await,
        _ => dry_run::run_dry_eval(),
    };

    match res {
        Ok(stats) => {
            println!("{}", stats.summary());
            if !stats.all_converged() {
                std::process::exit(1);
            }
        }
        Err(err) => {
            eprintln!("Eval failed: {err}");
            std::process::exit(1);
        }
    }
}
