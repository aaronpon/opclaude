use chrono::{DateTime, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::PathBuf;
use tauri::command;

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct UsageEntry {
    timestamp: String,
    model: String,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_tokens: u64,
    cache_read_tokens: u64,
    /// Implied Anthropic API cost: the sum of the four parts below, or
    /// Claude Code's own `costUSD` for a model without a list price.
    cost: f64,
    input_cost: f64,
    output_cost: f64,
    cache_write_cost: f64,
    cache_read_cost: f64,
    /// Whether the model has an API list price (see `API_PRICES`).
    priced: bool,
    session_id: String,
    project_path: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct UsageStats {
    total_cost: f64,
    total_tokens: u64,
    total_input_tokens: u64,
    total_output_tokens: u64,
    total_cache_creation_tokens: u64,
    total_cache_read_tokens: u64,
    total_input_cost: f64,
    total_output_cost: f64,
    total_cache_write_cost: f64,
    total_cache_read_cost: f64,
    /// Models whose tokens are counted but have no API price, so no cost.
    unpriced_models: Vec<String>,
    total_sessions: u64,
    by_model: Vec<ModelUsage>,
    by_date: Vec<DailyUsage>,
    by_project: Vec<ProjectUsage>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ModelUsage {
    model: String,
    total_cost: f64,
    total_tokens: u64,
    input_tokens: u64,
    output_tokens: u64,
    cache_creation_tokens: u64,
    cache_read_tokens: u64,
    input_cost: f64,
    output_cost: f64,
    cache_write_cost: f64,
    cache_read_cost: f64,
    priced: bool,
    session_count: u64,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct DailyUsage {
    date: String,
    total_cost: f64,
    total_tokens: u64,
    models_used: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ProjectUsage {
    project_path: String,
    project_name: String,
    total_cost: f64,
    total_tokens: u64,
    session_count: u64,
    last_used: String,
}

/// Anthropic API list prices for one model, in USD per million tokens, from
/// https://platform.claude.com/docs/en/about-claude/pricing (read 2026-12-05).
/// Cache writes cost 1.25x the input price for the 5-minute cache and 2x for
/// the 1-hour cache on every model; cache reads vary by model.
#[derive(Debug, Clone, Copy, PartialEq)]
struct ApiPrice {
    input: f64,
    output: f64,
    cache_read: f64,
    /// Input and output prices with `speed: "fast"`; cache multipliers apply on top.
    fast: Option<(f64, f64)>,
    /// Every price is multiplied by this when the prompt (input, cache writes
    /// and cache reads together) is over 100,000 tokens: Haiku 5.5 only.
    over_100k: f64,
}

const fn price(input: f64, output: f64, cache_read: f64) -> ApiPrice {
    ApiPrice { input, output, cache_read, fast: None, over_100k: 1.0 }
}

/// Model id prefixes, longest first so `claude-opus-5-5` is not read as `claude-opus-5`.
const API_PRICES: &[(&str, ApiPrice)] = &[
    ("claude-fable-5-2", ApiPrice { fast: Some((16.0, 80.0)), ..price(8.0, 40.0, 0.20) }),
    ("claude-mythos-5-2", ApiPrice { fast: Some((16.0, 80.0)), ..price(8.0, 40.0, 0.20) }),
    ("claude-fable-5-1", price(10.0, 50.0, 0.25)),
    ("claude-mythos-5-1", price(10.0, 50.0, 0.25)),
    ("claude-fable-5", price(10.0, 50.0, 1.0)),
    ("claude-mythos-5", price(10.0, 50.0, 1.0)),
    ("claude-opus-5-5", ApiPrice { fast: Some((8.0, 40.0)), ..price(4.0, 20.0, 0.20) }),
    ("claude-opus-5", ApiPrice { fast: Some((10.0, 50.0)), ..price(5.0, 25.0, 0.50) }),
    ("claude-opus-4-8", price(5.0, 25.0, 0.50)),
    ("claude-opus-4-7", price(5.0, 25.0, 0.50)),
    ("claude-opus-4-6", price(5.0, 25.0, 0.50)),
    ("claude-opus-4-5", price(5.0, 25.0, 0.50)),
    ("claude-opus-4-1", price(15.0, 75.0, 1.50)),
    ("claude-opus-4", price(15.0, 75.0, 1.50)),
    ("claude-sonnet-5-5", price(2.0, 10.0, 0.10)),
    ("claude-sonnet-5", price(2.0, 10.0, 0.20)),
    ("claude-sonnet-4-6", price(3.0, 15.0, 0.30)),
    ("claude-sonnet-4-5", price(3.0, 15.0, 0.30)),
    ("claude-sonnet-4", price(3.0, 15.0, 0.30)),
    ("claude-haiku-5-5", ApiPrice { over_100k: 5.0, ..price(0.10, 0.50, 0.01) }),
    ("claude-haiku-4-5", price(1.0, 5.0, 0.10)),
];

/// The price of a model id as Claude Code logs it, such as `claude-opus-5-5`,
/// `claude-haiku-4-5-20251001` or `claude-opus-5-5[1m]`. Models the pricing
/// page does not list (Claude 3 and earlier, `<synthetic>`) have none.
fn api_price(model: &str) -> Option<ApiPrice> {
    let model = model.trim().to_ascii_lowercase();
    let model = model.split('[').next().unwrap_or("");
    API_PRICES.iter().find_map(|(prefix, price)| {
        let rest = model.strip_prefix(prefix)?;
        // Nothing after the id but a snapshot date such as -20251001
        let dated = rest.len() == 9
            && rest.starts_with('-')
            && rest[1..].bytes().all(|b| b.is_ascii_digit());
        (rest.is_empty() || dated).then_some(*price)
    })
}

/// What a request's tokens would have cost on the Anthropic API, by kind.
#[derive(Debug, Default, Clone, Copy, PartialEq)]
struct CostParts {
    input: f64,
    output: f64,
    cache_write: f64,
    cache_read: f64,
}

impl CostParts {
    fn total(&self) -> f64 {
        self.input + self.output + self.cache_write + self.cache_read
    }
}

#[derive(Debug, Deserialize)]
struct JsonlEntry {
    timestamp: String,
    message: Option<MessageData>,
    #[serde(rename = "sessionId")]
    session_id: Option<String>,
    #[serde(rename = "requestId")]
    request_id: Option<String>,
    #[serde(rename = "costUSD")]
    cost_usd: Option<f64>,
}

#[derive(Debug, Deserialize)]
struct MessageData {
    id: Option<String>,
    model: Option<String>,
    usage: Option<UsageData>,
}

#[derive(Debug, Default, Deserialize)]
struct UsageData {
    input_tokens: Option<u64>,
    output_tokens: Option<u64>,
    cache_creation_input_tokens: Option<u64>,
    cache_read_input_tokens: Option<u64>,
    /// The cache writes split by cache lifetime.
    cache_creation: Option<CacheCreation>,
    /// "standard" or "fast".
    speed: Option<String>,
    /// "us" costs 1.1x on Claude 4.6 and later; "global" and "not_available" cost the list price.
    inference_geo: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
struct CacheCreation {
    ephemeral_5m_input_tokens: Option<u64>,
    ephemeral_1h_input_tokens: Option<u64>,
}

/// The implied API cost of one request, or `None` for a model without a price.
fn calculate_cost(model: &str, usage: &UsageData) -> Option<CostParts> {
    let price = api_price(model)?;
    let input_tokens = usage.input_tokens.unwrap_or(0) as f64;
    let output_tokens = usage.output_tokens.unwrap_or(0) as f64;
    let cache_read_tokens = usage.cache_read_input_tokens.unwrap_or(0) as f64;
    let cache_write_total = usage.cache_creation_input_tokens.unwrap_or(0);
    let write_1h = usage
        .cache_creation
        .as_ref()
        .and_then(|c| c.ephemeral_1h_input_tokens)
        .unwrap_or(0)
        .min(cache_write_total);
    // Writes not reported as 1-hour are priced as 5-minute writes
    let write_5m = cache_write_total - write_1h;

    let (mut input_price, mut output_price) = (price.input, price.output);
    let mut cache_read_price = price.cache_read;
    if usage.speed.as_deref() == Some("fast") {
        if let Some((fast_in, fast_out)) = price.fast {
            cache_read_price *= fast_in / input_price;
            input_price = fast_in;
            output_price = fast_out;
        }
    }
    let prompt_tokens = input_tokens + cache_read_tokens + cache_write_total as f64;
    let mut factor = if prompt_tokens > 100_000.0 { price.over_100k } else { 1.0 };
    if usage.inference_geo.as_deref() == Some("us") {
        factor *= 1.1;
    }

    let per_token = factor / 1_000_000.0;
    Some(CostParts {
        input: input_tokens * input_price * per_token,
        output: output_tokens * output_price * per_token,
        cache_write: (write_5m as f64 * 1.25 + write_1h as f64 * 2.0) * input_price * per_token,
        cache_read: cache_read_tokens * cache_read_price * per_token,
    })
}

fn parse_jsonl_file(
    path: &PathBuf,
    encoded_project_name: &str,
    processed_hashes: &mut HashSet<String>,
) -> Vec<UsageEntry> {
    let mut entries = Vec::new();
    let mut actual_project_path: Option<String> = None;

    if let Ok(content) = fs::read_to_string(path) {
        // Extract session ID from the file path
        let session_id = path
            .parent()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("unknown")
            .to_string();

        for line in content.lines() {
            if line.trim().is_empty() {
                continue;
            }

            if let Ok(json_value) = serde_json::from_str::<serde_json::Value>(line) {
                // Extract the actual project path from cwd if we haven't already
                if actual_project_path.is_none() {
                    if let Some(cwd) = json_value.get("cwd").and_then(|v| v.as_str()) {
                        actual_project_path = Some(cwd.to_string());
                    }
                }

                // Try to parse as JsonlEntry for usage data
                if let Ok(entry) = serde_json::from_value::<JsonlEntry>(json_value) {
                    if let Some(message) = &entry.message {
                        // Deduplication based on message ID and request ID
                        if let (Some(msg_id), Some(req_id)) = (&message.id, &entry.request_id) {
                            let unique_hash = format!("{}:{}", msg_id, req_id);
                            if processed_hashes.contains(&unique_hash) {
                                continue; // Skip duplicate entry
                            }
                            processed_hashes.insert(unique_hash);
                        }

                        if let Some(usage) = &message.usage {
                            // Skip entries without meaningful token usage
                            if usage.input_tokens.unwrap_or(0) == 0
                                && usage.output_tokens.unwrap_or(0) == 0
                                && usage.cache_creation_input_tokens.unwrap_or(0) == 0
                                && usage.cache_read_input_tokens.unwrap_or(0) == 0
                            {
                                continue;
                            }

                            let parts = message
                                .model
                                .as_deref()
                                .and_then(|model| calculate_cost(model, usage));
                            let priced = parts.is_some();
                            let parts = parts.unwrap_or_default();
                            let cost = if priced { parts.total() } else { entry.cost_usd.unwrap_or(0.0) };

                            // Use actual project path if found, otherwise use encoded name
                            let project_path = actual_project_path
                                .clone()
                                .unwrap_or_else(|| encoded_project_name.to_string());

                            entries.push(UsageEntry {
                                timestamp: entry.timestamp,
                                model: message
                                    .model
                                    .clone()
                                    .unwrap_or_else(|| "unknown".to_string()),
                                input_tokens: usage.input_tokens.unwrap_or(0),
                                output_tokens: usage.output_tokens.unwrap_or(0),
                                cache_creation_tokens: usage
                                    .cache_creation_input_tokens
                                    .unwrap_or(0),
                                cache_read_tokens: usage.cache_read_input_tokens.unwrap_or(0),
                                cost,
                                input_cost: parts.input,
                                output_cost: parts.output,
                                cache_write_cost: parts.cache_write,
                                cache_read_cost: parts.cache_read,
                                priced,
                                session_id: entry.session_id.unwrap_or_else(|| session_id.clone()),
                                project_path,
                            });
                        }
                    }
                }
            }
        }
    }

    entries
}

fn get_earliest_timestamp(path: &PathBuf) -> Option<String> {
    if let Ok(content) = fs::read_to_string(path) {
        let mut earliest_timestamp: Option<String> = None;
        for line in content.lines() {
            if let Ok(json_value) = serde_json::from_str::<serde_json::Value>(line) {
                if let Some(timestamp_str) = json_value.get("timestamp").and_then(|v| v.as_str()) {
                    if let Some(current_earliest) = &earliest_timestamp {
                        if timestamp_str < current_earliest.as_str() {
                            earliest_timestamp = Some(timestamp_str.to_string());
                        }
                    } else {
                        earliest_timestamp = Some(timestamp_str.to_string());
                    }
                }
            }
        }
        return earliest_timestamp;
    }
    None
}

fn get_all_usage_entries(claude_path: &PathBuf) -> Vec<UsageEntry> {
    let mut all_entries = Vec::new();
    let mut processed_hashes = HashSet::new();
    let projects_dir = claude_path.join("projects");

    let mut files_to_process: Vec<(PathBuf, String)> = Vec::new();

    if let Ok(projects) = fs::read_dir(&projects_dir) {
        for project in projects.flatten() {
            if project.file_type().map(|t| t.is_dir()).unwrap_or(false) {
                let project_name = project.file_name().to_string_lossy().to_string();
                let project_path = project.path();

                walkdir::WalkDir::new(&project_path)
                    .into_iter()
                    .filter_map(Result::ok)
                    .filter(|e| e.path().extension().and_then(|s| s.to_str()) == Some("jsonl"))
                    .for_each(|entry| {
                        files_to_process.push((entry.path().to_path_buf(), project_name.clone()));
                    });
            }
        }
    }

    // Sort files by their earliest timestamp to ensure chronological processing
    // and deterministic deduplication.
    files_to_process.sort_by_cached_key(|(path, _)| get_earliest_timestamp(path));

    for (path, project_name) in files_to_process {
        let entries = parse_jsonl_file(&path, &project_name, &mut processed_hashes);
        all_entries.extend(entries);
    }

    // Sort by timestamp
    all_entries.sort_by(|a, b| a.timestamp.cmp(&b.timestamp));

    all_entries
}

#[command]
pub fn get_usage_stats(days: Option<u32>) -> Result<UsageStats, String> {
    let claude_path = dirs::home_dir()
        .ok_or("Failed to get home directory")?
        .join(".claude");

    let all_entries = get_all_usage_entries(&claude_path);

    if all_entries.is_empty() {
        return Ok(UsageStats {
            total_cost: 0.0,
            total_tokens: 0,
            total_input_tokens: 0,
            total_output_tokens: 0,
            total_cache_creation_tokens: 0,
            total_cache_read_tokens: 0,
            total_input_cost: 0.0,
            total_output_cost: 0.0,
            total_cache_write_cost: 0.0,
            total_cache_read_cost: 0.0,
            unpriced_models: vec![],
            total_sessions: 0,
            by_model: vec![],
            by_date: vec![],
            by_project: vec![],
        });
    }

    // Filter by days if specified
    let filtered_entries = if let Some(days) = days {
        let cutoff = Local::now().naive_local().date() - chrono::Duration::days(days as i64);
        all_entries
            .into_iter()
            .filter(|e| {
                if let Ok(dt) = DateTime::parse_from_rfc3339(&e.timestamp) {
                    dt.naive_local().date() >= cutoff
                } else {
                    false
                }
            })
            .collect()
    } else {
        all_entries
    };

    // Calculate aggregated stats
    let mut total_cost = 0.0;
    let mut total_input_tokens = 0u64;
    let mut total_output_tokens = 0u64;
    let mut total_cache_creation_tokens = 0u64;
    let mut total_cache_read_tokens = 0u64;
    let mut total_parts = CostParts::default();

    let mut model_stats: HashMap<String, ModelUsage> = HashMap::new();
    let mut daily_stats: HashMap<String, DailyUsage> = HashMap::new();
    let mut project_stats: HashMap<String, ProjectUsage> = HashMap::new();

    for entry in &filtered_entries {
        // Update totals
        total_cost += entry.cost;
        total_input_tokens += entry.input_tokens;
        total_output_tokens += entry.output_tokens;
        total_cache_creation_tokens += entry.cache_creation_tokens;
        total_cache_read_tokens += entry.cache_read_tokens;
        total_parts.input += entry.input_cost;
        total_parts.output += entry.output_cost;
        total_parts.cache_write += entry.cache_write_cost;
        total_parts.cache_read += entry.cache_read_cost;

        // Update model stats
        let model_stat = model_stats
            .entry(entry.model.clone())
            .or_insert(ModelUsage {
                model: entry.model.clone(),
                total_cost: 0.0,
                total_tokens: 0,
                input_tokens: 0,
                output_tokens: 0,
                cache_creation_tokens: 0,
                cache_read_tokens: 0,
                input_cost: 0.0,
                output_cost: 0.0,
                cache_write_cost: 0.0,
                cache_read_cost: 0.0,
                priced: entry.priced,
                session_count: 0,
            });
        model_stat.total_cost += entry.cost;
        model_stat.input_tokens += entry.input_tokens;
        model_stat.output_tokens += entry.output_tokens;
        model_stat.cache_creation_tokens += entry.cache_creation_tokens;
        model_stat.cache_read_tokens += entry.cache_read_tokens;
        model_stat.input_cost += entry.input_cost;
        model_stat.output_cost += entry.output_cost;
        model_stat.cache_write_cost += entry.cache_write_cost;
        model_stat.cache_read_cost += entry.cache_read_cost;
        model_stat.total_tokens = model_stat.input_tokens + model_stat.output_tokens;
        model_stat.session_count += 1;

        // Update daily stats
        let date = entry
            .timestamp
            .split('T')
            .next()
            .unwrap_or(&entry.timestamp)
            .to_string();
        let daily_stat = daily_stats.entry(date.clone()).or_insert(DailyUsage {
            date,
            total_cost: 0.0,
            total_tokens: 0,
            models_used: vec![],
        });
        daily_stat.total_cost += entry.cost;
        daily_stat.total_tokens += entry.input_tokens
            + entry.output_tokens
            + entry.cache_creation_tokens
            + entry.cache_read_tokens;
        if !daily_stat.models_used.contains(&entry.model) {
            daily_stat.models_used.push(entry.model.clone());
        }

        // Update project stats
        let project_stat =
            project_stats
                .entry(entry.project_path.clone())
                .or_insert(ProjectUsage {
                    project_path: entry.project_path.clone(),
                    project_name: entry
                        .project_path
                        .split('/')
                        .last()
                        .unwrap_or(&entry.project_path)
                        .to_string(),
                    total_cost: 0.0,
                    total_tokens: 0,
                    session_count: 0,
                    last_used: entry.timestamp.clone(),
                });
        project_stat.total_cost += entry.cost;
        project_stat.total_tokens += entry.input_tokens
            + entry.output_tokens
            + entry.cache_creation_tokens
            + entry.cache_read_tokens;
        project_stat.session_count += 1;
        if entry.timestamp > project_stat.last_used {
            project_stat.last_used = entry.timestamp.clone();
        }
    }

    let total_tokens = total_input_tokens
        + total_output_tokens
        + total_cache_creation_tokens
        + total_cache_read_tokens;
    let total_sessions = filtered_entries.len() as u64;

    // Convert hashmaps to sorted vectors
    let mut by_model: Vec<ModelUsage> = model_stats.into_values().collect();
    let mut unpriced_models: Vec<String> =
        by_model.iter().filter(|m| !m.priced).map(|m| m.model.clone()).collect();
    unpriced_models.sort();
    by_model.sort_by(|a, b| b.total_cost.partial_cmp(&a.total_cost).unwrap());

    let mut by_date: Vec<DailyUsage> = daily_stats.into_values().collect();
    by_date.sort_by(|a, b| b.date.cmp(&a.date));

    let mut by_project: Vec<ProjectUsage> = project_stats.into_values().collect();
    by_project.sort_by(|a, b| b.total_cost.partial_cmp(&a.total_cost).unwrap());

    Ok(UsageStats {
        total_cost,
        total_tokens,
        total_input_tokens,
        total_output_tokens,
        total_cache_creation_tokens,
        total_cache_read_tokens,
        total_input_cost: total_parts.input,
        total_output_cost: total_parts.output,
        total_cache_write_cost: total_parts.cache_write,
        total_cache_read_cost: total_parts.cache_read,
        unpriced_models,
        total_sessions,
        by_model,
        by_date,
        by_project,
    })
}

#[command]
pub fn get_usage_by_date_range(start_date: String, end_date: String) -> Result<UsageStats, String> {
    let claude_path = dirs::home_dir()
        .ok_or("Failed to get home directory")?
        .join(".claude");

    let all_entries = get_all_usage_entries(&claude_path);

    // Parse dates
    let start = NaiveDate::parse_from_str(&start_date, "%Y-%m-%d").or_else(|_| {
        // Try parsing ISO datetime format
        DateTime::parse_from_rfc3339(&start_date)
            .map(|dt| dt.naive_local().date())
            .map_err(|e| format!("Invalid start date: {}", e))
    })?;
    let end = NaiveDate::parse_from_str(&end_date, "%Y-%m-%d").or_else(|_| {
        // Try parsing ISO datetime format
        DateTime::parse_from_rfc3339(&end_date)
            .map(|dt| dt.naive_local().date())
            .map_err(|e| format!("Invalid end date: {}", e))
    })?;

    // Filter entries by date range
    let filtered_entries: Vec<_> = all_entries
        .into_iter()
        .filter(|e| {
            if let Ok(dt) = DateTime::parse_from_rfc3339(&e.timestamp) {
                let date = dt.naive_local().date();
                date >= start && date <= end
            } else {
                false
            }
        })
        .collect();

    if filtered_entries.is_empty() {
        return Ok(UsageStats {
            total_cost: 0.0,
            total_tokens: 0,
            total_input_tokens: 0,
            total_output_tokens: 0,
            total_cache_creation_tokens: 0,
            total_cache_read_tokens: 0,
            total_input_cost: 0.0,
            total_output_cost: 0.0,
            total_cache_write_cost: 0.0,
            total_cache_read_cost: 0.0,
            unpriced_models: vec![],
            total_sessions: 0,
            by_model: vec![],
            by_date: vec![],
            by_project: vec![],
        });
    }

    // Calculate aggregated stats (same logic as get_usage_stats)
    let mut total_cost = 0.0;
    let mut total_input_tokens = 0u64;
    let mut total_output_tokens = 0u64;
    let mut total_cache_creation_tokens = 0u64;
    let mut total_cache_read_tokens = 0u64;
    let mut total_parts = CostParts::default();

    let mut model_stats: HashMap<String, ModelUsage> = HashMap::new();
    let mut daily_stats: HashMap<String, DailyUsage> = HashMap::new();
    let mut project_stats: HashMap<String, ProjectUsage> = HashMap::new();

    for entry in &filtered_entries {
        // Update totals
        total_cost += entry.cost;
        total_input_tokens += entry.input_tokens;
        total_output_tokens += entry.output_tokens;
        total_cache_creation_tokens += entry.cache_creation_tokens;
        total_cache_read_tokens += entry.cache_read_tokens;
        total_parts.input += entry.input_cost;
        total_parts.output += entry.output_cost;
        total_parts.cache_write += entry.cache_write_cost;
        total_parts.cache_read += entry.cache_read_cost;

        // Update model stats
        let model_stat = model_stats
            .entry(entry.model.clone())
            .or_insert(ModelUsage {
                model: entry.model.clone(),
                total_cost: 0.0,
                total_tokens: 0,
                input_tokens: 0,
                output_tokens: 0,
                cache_creation_tokens: 0,
                cache_read_tokens: 0,
                input_cost: 0.0,
                output_cost: 0.0,
                cache_write_cost: 0.0,
                cache_read_cost: 0.0,
                priced: entry.priced,
                session_count: 0,
            });
        model_stat.total_cost += entry.cost;
        model_stat.input_tokens += entry.input_tokens;
        model_stat.output_tokens += entry.output_tokens;
        model_stat.cache_creation_tokens += entry.cache_creation_tokens;
        model_stat.cache_read_tokens += entry.cache_read_tokens;
        model_stat.input_cost += entry.input_cost;
        model_stat.output_cost += entry.output_cost;
        model_stat.cache_write_cost += entry.cache_write_cost;
        model_stat.cache_read_cost += entry.cache_read_cost;
        model_stat.total_tokens = model_stat.input_tokens + model_stat.output_tokens;
        model_stat.session_count += 1;

        // Update daily stats
        let date = entry
            .timestamp
            .split('T')
            .next()
            .unwrap_or(&entry.timestamp)
            .to_string();
        let daily_stat = daily_stats.entry(date.clone()).or_insert(DailyUsage {
            date,
            total_cost: 0.0,
            total_tokens: 0,
            models_used: vec![],
        });
        daily_stat.total_cost += entry.cost;
        daily_stat.total_tokens += entry.input_tokens
            + entry.output_tokens
            + entry.cache_creation_tokens
            + entry.cache_read_tokens;
        if !daily_stat.models_used.contains(&entry.model) {
            daily_stat.models_used.push(entry.model.clone());
        }

        // Update project stats
        let project_stat =
            project_stats
                .entry(entry.project_path.clone())
                .or_insert(ProjectUsage {
                    project_path: entry.project_path.clone(),
                    project_name: entry
                        .project_path
                        .split('/')
                        .last()
                        .unwrap_or(&entry.project_path)
                        .to_string(),
                    total_cost: 0.0,
                    total_tokens: 0,
                    session_count: 0,
                    last_used: entry.timestamp.clone(),
                });
        project_stat.total_cost += entry.cost;
        project_stat.total_tokens += entry.input_tokens
            + entry.output_tokens
            + entry.cache_creation_tokens
            + entry.cache_read_tokens;
        project_stat.session_count += 1;
        if entry.timestamp > project_stat.last_used {
            project_stat.last_used = entry.timestamp.clone();
        }
    }

    let total_tokens = total_input_tokens
        + total_output_tokens
        + total_cache_creation_tokens
        + total_cache_read_tokens;
    let total_sessions = filtered_entries.len() as u64;

    // Convert hashmaps to sorted vectors
    let mut by_model: Vec<ModelUsage> = model_stats.into_values().collect();
    let mut unpriced_models: Vec<String> =
        by_model.iter().filter(|m| !m.priced).map(|m| m.model.clone()).collect();
    unpriced_models.sort();
    by_model.sort_by(|a, b| b.total_cost.partial_cmp(&a.total_cost).unwrap());

    let mut by_date: Vec<DailyUsage> = daily_stats.into_values().collect();
    by_date.sort_by(|a, b| b.date.cmp(&a.date));

    let mut by_project: Vec<ProjectUsage> = project_stats.into_values().collect();
    by_project.sort_by(|a, b| b.total_cost.partial_cmp(&a.total_cost).unwrap());

    Ok(UsageStats {
        total_cost,
        total_tokens,
        total_input_tokens,
        total_output_tokens,
        total_cache_creation_tokens,
        total_cache_read_tokens,
        total_input_cost: total_parts.input,
        total_output_cost: total_parts.output,
        total_cache_write_cost: total_parts.cache_write,
        total_cache_read_cost: total_parts.cache_read,
        unpriced_models,
        total_sessions,
        by_model,
        by_date,
        by_project,
    })
}

#[command]
pub fn get_usage_details(
    project_path: Option<String>,
    date: Option<String>,
) -> Result<Vec<UsageEntry>, String> {
    let claude_path = dirs::home_dir()
        .ok_or("Failed to get home directory")?
        .join(".claude");

    let mut all_entries = get_all_usage_entries(&claude_path);

    // Filter by project if specified
    if let Some(project) = project_path {
        all_entries.retain(|e| e.project_path == project);
    }

    // Filter by date if specified
    if let Some(date) = date {
        all_entries.retain(|e| e.timestamp.starts_with(&date));
    }

    Ok(all_entries)
}

#[command]
pub fn get_session_stats(
    since: Option<String>,
    until: Option<String>,
    order: Option<String>,
) -> Result<Vec<ProjectUsage>, String> {
    let claude_path = dirs::home_dir()
        .ok_or("Failed to get home directory")?
        .join(".claude");

    let all_entries = get_all_usage_entries(&claude_path);

    let since_date = since.and_then(|s| NaiveDate::parse_from_str(&s, "%Y%m%d").ok());
    let until_date = until.and_then(|s| NaiveDate::parse_from_str(&s, "%Y%m%d").ok());

    let filtered_entries: Vec<_> = all_entries
        .into_iter()
        .filter(|e| {
            if let Ok(dt) = DateTime::parse_from_rfc3339(&e.timestamp) {
                let date = dt.date_naive();
                let is_after_since = since_date.map_or(true, |s| date >= s);
                let is_before_until = until_date.map_or(true, |u| date <= u);
                is_after_since && is_before_until
            } else {
                false
            }
        })
        .collect();

    let mut session_stats: HashMap<String, ProjectUsage> = HashMap::new();
    for entry in &filtered_entries {
        let session_key = format!("{}/{}", entry.project_path, entry.session_id);
        let project_stat = session_stats
            .entry(session_key)
            .or_insert_with(|| ProjectUsage {
                project_path: entry.project_path.clone(),
                project_name: entry.session_id.clone(), // Using session_id as project_name for session view
                total_cost: 0.0,
                total_tokens: 0,
                session_count: 0, // In this context, this will count entries per session
                last_used: " ".to_string(),
            });

        project_stat.total_cost += entry.cost;
        project_stat.total_tokens += entry.input_tokens
            + entry.output_tokens
            + entry.cache_creation_tokens
            + entry.cache_read_tokens;
        project_stat.session_count += 1;
        if entry.timestamp > project_stat.last_used {
            project_stat.last_used = entry.timestamp.clone();
        }
    }

    let mut by_session: Vec<ProjectUsage> = session_stats.into_values().collect();

    // Sort by last_used date
    if let Some(order_str) = order {
        if order_str == "asc" {
            by_session.sort_by(|a, b| a.last_used.cmp(&b.last_used));
        } else {
            by_session.sort_by(|a, b| b.last_used.cmp(&a.last_used));
        }
    } else {
        // Default to descending
        by_session.sort_by(|a, b| b.last_used.cmp(&a.last_used));
    }

    Ok(by_session)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn usage(input: u64, output: u64, write_5m: u64, write_1h: u64, read: u64) -> UsageData {
        UsageData {
            input_tokens: Some(input),
            output_tokens: Some(output),
            cache_creation_input_tokens: Some(write_5m + write_1h),
            cache_read_input_tokens: Some(read),
            cache_creation: Some(CacheCreation {
                ephemeral_5m_input_tokens: Some(write_5m),
                ephemeral_1h_input_tokens: Some(write_1h),
            }),
            ..Default::default()
        }
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn model_ids_find_their_price() {
        assert_eq!(api_price("claude-opus-5-5").unwrap().input, 4.0);
        assert_eq!(api_price("claude-opus-5-5[1m]").unwrap().input, 4.0);
        assert_eq!(api_price("claude-opus-5").unwrap().input, 5.0);
        assert_eq!(api_price("claude-haiku-4-5-20251001").unwrap().input, 1.0);
        assert_eq!(api_price("claude-opus-4-1-20250805").unwrap().input, 15.0);
        assert_eq!(api_price("claude-opus-4-20250514").unwrap().input, 15.0);
        assert_eq!(api_price("claude-sonnet-5-5").unwrap().cache_read, 0.10);
        // An unknown version is not priced as its neighbour
        assert_eq!(api_price("claude-opus-5-7"), None);
        assert_eq!(api_price("claude-3-5-sonnet-20241022"), None);
        assert_eq!(api_price("<synthetic>"), None);
    }

    #[test]
    fn cache_writes_are_priced_by_lifetime() {
        // Opus 5.5: $4 in, $20 out, 5m write $5, 1h write $8, read $0.20 per million
        let cost = calculate_cost("claude-opus-5-5", &usage(1_000_000, 1_000_000, 1_000_000, 1_000_000, 1_000_000)).unwrap();
        assert!(close(cost.input, 4.0));
        assert!(close(cost.output, 20.0));
        assert!(close(cost.cache_write, 13.0));
        assert!(close(cost.cache_read, 0.20));
        assert!(close(cost.total(), 37.20));
    }

    #[test]
    fn writes_without_a_split_count_as_five_minute_writes() {
        let usage = UsageData { cache_creation_input_tokens: Some(1_000_000), ..Default::default() };
        assert!(close(calculate_cost("claude-sonnet-4-6", &usage).unwrap().cache_write, 3.75));
    }

    #[test]
    fn haiku_5_5_costs_more_over_100k_prompt_tokens() {
        let small = calculate_cost("claude-haiku-5-5", &usage(50_000, 1_000, 0, 0, 50_000)).unwrap();
        assert!(close(small.input, 0.005));
        assert!(close(small.cache_read, 0.0005));
        // Cache reads count towards the prompt length
        let large = calculate_cost("claude-haiku-5-5", &usage(50_000, 1_000, 0, 0, 50_001)).unwrap();
        assert!(close(large.input, 0.025));
        assert!(close(large.output, 0.0025));
    }

    #[test]
    fn fast_mode_and_us_inference_change_the_price() {
        let mut fast = usage(1_000_000, 1_000_000, 0, 0, 1_000_000);
        fast.speed = Some("fast".to_string());
        let cost = calculate_cost("claude-opus-5-5", &fast).unwrap();
        assert!(close(cost.input, 8.0));
        assert!(close(cost.output, 40.0));
        assert!(close(cost.cache_read, 0.40));

        let mut us = usage(1_000_000, 0, 0, 0, 0);
        us.inference_geo = Some("us".to_string());
        assert!(close(calculate_cost("claude-opus-5-5", &us).unwrap().input, 4.4));
        us.inference_geo = Some("not_available".to_string());
        assert!(close(calculate_cost("claude-opus-5-5", &us).unwrap().input, 4.0));
    }

    #[test]
    fn unpriced_models_have_no_cost() {
        assert_eq!(calculate_cost("claude-3-opus-20240229", &usage(1, 1, 0, 0, 0)), None);
    }
}
