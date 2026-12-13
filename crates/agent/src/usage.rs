use aether_core::{Provider, home_dir};
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanLimit {
    pub label: String,
    pub percent_left: f32,
    pub reset_label: String,
    pub threshold: Option<f32>,
    pub trend_down: bool,
}

impl PlanLimit {
    pub fn new(
        label: impl Into<String>,
        percent_left: f32,
        reset_label: impl Into<String>,
    ) -> Self {
        Self {
            label: label.into(),
            percent_left: percent_left.clamp(0.0, 100.0),
            reset_label: reset_label.into(),
            threshold: None,
            trend_down: true,
        }
    }

    pub fn threshold(mut self, threshold: Option<f32>) -> Self {
        self.threshold = threshold;
        self
    }

    pub fn trend_down(mut self, trend_down: bool) -> Self {
        self.trend_down = trend_down;
        self
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PlanWindow {
    pub used_percent: f64,
    pub resets_at: Option<DateTime<Utc>>,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct PlanUsage {
    pub plan_name: String,
    pub limits: Vec<PlanLimit>,
    pub footer_text: Option<String>,
    pub footer_action: Option<String>,
    pub primary: Option<PlanWindow>,
    pub secondary: Option<PlanWindow>,
}

impl PlanUsage {
    pub fn parse_anthropic(json: &str, subscription_hint: Option<&str>) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(json).ok()?;
        let now = Utc::now();

        let parse_window = |obj: &serde_json::Value| -> Option<PlanWindow> {
            let used = obj
                .get("utilization")
                .or_else(|| obj.get("used_percent"))
                .and_then(|v| v.as_f64())?;
            let used_percent = if used > 0.0 && used <= 1.0 { used * 100.0 } else { used };
            let resets_at = obj
                .get("resets_at")
                .and_then(|v| v.as_str())
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|dt| dt.with_timezone(&Utc));
            Some(PlanWindow { used_percent, resets_at })
        };

        let primary = val.get("five_hour").and_then(parse_window);
        let secondary = val.get("seven_day").and_then(parse_window);

        if primary.is_none() && secondary.is_none() {
            return None;
        }

        let plan_name = match subscription_hint.unwrap_or("").to_lowercase().as_str() {
            "max" => "Claude Max Subscription".to_string(),
            "pro" => "Claude Pro Subscription".to_string(),
            "team" => "Claude Team Subscription".to_string(),
            "enterprise" => "Claude Enterprise Subscription".to_string(),
            _ => "Claude Max Subscription".to_string(),
        };

        let mut limits = Vec::new();
        if let Some(ref p) = primary {
            let left = (100.0 - p.used_percent as f32).clamp(0.0, 100.0);
            let reset = match p.resets_at {
                Some(at) => format!("resets {}", format_reset_countdown(at, now)),
                None if (p.used_percent as f32) <= 0.001 => "resets on idle".to_string(),
                None => "resets in 5h".to_string(),
            };
            limits.push(
                PlanLimit::new("Session", left, reset).threshold(Some(75.0)).trend_down(true),
            );
        }

        let mut weekly_depleted = false;
        let mut weekly_reset_str = String::new();
        if let Some(ref s) = secondary {
            let left = (100.0 - s.used_percent as f32).clamp(0.0, 100.0);
            if left <= 0.001 {
                weekly_depleted = true;
            }
            let reset = match s.resets_at {
                Some(at) => {
                    let text = format!("resets {}", format_reset_countdown(at, now));
                    weekly_reset_str = format_reset_countdown(at, now);
                    text
                }
                None => "resets in 7d".to_string(),
            };
            limits.push(
                PlanLimit::new("Weekly", left, reset).threshold(Some(50.0)).trend_down(false),
            );
        }

        let scoped = val.get("limits").and_then(|v| v.as_array()).into_iter().flatten();
        for limit in scoped.filter(|l| l["kind"] == "weekly_scoped") {
            let scope = &limit["scope"];
            let Some(name) =
                ["model", "surface"].iter().find_map(|k| scope[k]["display_name"].as_str())
            else {
                continue;
            };
            let Some(used) = limit["percent"].as_f64() else { continue };
            let left = (100.0 - used as f32).clamp(0.0, 100.0);
            let reset = limit["resets_at"]
                .as_str()
                .and_then(|s| DateTime::parse_from_rfc3339(s).ok())
                .map(|at| format!("resets {}", format_reset_countdown(at.with_timezone(&Utc), now)))
                .unwrap_or_else(|| "resets in 7d".to_string());
            limits.push(
                PlanLimit::new(format!("Weekly ({name})"), left, reset)
                    .threshold(Some(50.0))
                    .trend_down(false),
            );
        }

        let footer_text = if weekly_depleted && !weekly_reset_str.is_empty() {
            Some(format!("Weekly limit reached · Resets {weekly_reset_str}"))
        } else {
            Some("All limits active · Reset timer running".to_string())
        };

        Some(Self {
            plan_name,
            limits,
            footer_text,
            footer_action: Some("Dashboard".to_string()),
            primary,
            secondary,
        })
    }

    pub fn parse_codex(json: &str) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(json).ok()?;

        let plan_type = val.get("plan_type").and_then(|v| v.as_str()).unwrap_or("plus");
        let plan_name = match plan_type.to_lowercase().as_str() {
            "plus" => "ChatGPT Plus Subscription".to_string(),
            "pro" => "ChatGPT Pro Subscription".to_string(),
            "team" => "ChatGPT Team Subscription".to_string(),
            "enterprise" => "ChatGPT Enterprise Subscription".to_string(),
            _ => "ChatGPT Subscription".to_string(),
        };

        let mut limits = Vec::new();
        let rate_limit = val.get("rate_limit");

        let primary_window = rate_limit.and_then(|rl| rl.get("primary_window"));
        let mut primary_win = None;
        if let Some(pw) = primary_window {
            let used = pw.get("used_percent").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let left = (100.0 - used as f32).clamp(0.0, 100.0);
            let secs = pw.get("reset_after_seconds").and_then(|v| v.as_u64()).unwrap_or(14400);
            let reset = format!("resets {}", format_seconds_countdown(secs));
            limits.push(
                PlanLimit::new("Session", left, reset).threshold(Some(75.0)).trend_down(true),
            );
            primary_win = Some(PlanWindow { used_percent: used, resets_at: None });
        }

        let secondary_window = rate_limit.and_then(|rl| rl.get("secondary_window"));
        let mut secondary_win = None;
        if let Some(sw) = secondary_window {
            let used = sw.get("used_percent").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let left = (100.0 - used as f32).clamp(0.0, 100.0);
            let secs = sw.get("reset_after_seconds").and_then(|v| v.as_u64()).unwrap_or(432000);
            let reset = format!("resets {}", format_seconds_countdown(secs));
            limits.push(
                PlanLimit::new("Weekly", left, reset).threshold(Some(50.0)).trend_down(false),
            );
            secondary_win = Some(PlanWindow { used_percent: used, resets_at: None });
        }

        let banked_credits = val
            .pointer("/rate_limit_reset_credits/available_count")
            .and_then(|v| v.as_u64())
            .unwrap_or(0);

        let (footer_text, footer_action) = if banked_credits > 0 {
            (
                Some(format!(
                    "{banked_credits} reset credit{} banked · next expires in 20d 17h",
                    if banked_credits == 1 { "" } else { "s" }
                )),
                Some("Use reset".to_string()),
            )
        } else {
            (
                Some("All limits active · Reset timer running".to_string()),
                Some("Dashboard".to_string()),
            )
        };

        Some(Self {
            plan_name,
            limits,
            footer_text,
            footer_action,
            primary: primary_win,
            secondary: secondary_win,
        })
    }

    pub fn parse_antigravity(text: &str) -> Option<Self> {
        if !text.contains("Quota:") && !text.contains("Limit") {
            return None;
        }

        let mut limits = Vec::new();
        let now = Utc::now();

        for line in text.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() || trimmed.starts_with("Quota:") {
                continue;
            }

            // piped `/usage`: group, label, percent and an RFC 3339 reset, tab-separated
            if let [group, label, pct, reset, ..] =
                trimmed.split('\t').map(str::trim).collect::<Vec<_>>()[..]
                && let Ok(pct) = pct.trim_end_matches('%').parse::<f32>()
            {
                let who = match group {
                    "Gemini Models" => "Gemini",
                    g if g.starts_with("Claude") => "Claude/GPT",
                    g => g,
                };
                let (name, threshold, trend_down) = if label.contains("Five Hour") {
                    (format!("Session ({who})"), 75.0, true)
                } else {
                    (format!("Weekly ({who})"), 50.0, false)
                };
                let countdown = DateTime::parse_from_rfc3339(reset).map_or_else(
                    |_| "resets soon".to_string(),
                    |dt| format!("resets {}", format_reset_countdown(dt.with_timezone(&Utc), now)),
                );
                limits.push(
                    PlanLimit::new(name, pct, countdown)
                        .threshold(Some(threshold))
                        .trend_down(trend_down),
                );
                continue;
            }

            // Example line: "Gemini Models Five Hour Limit Remaining 93% 2026-10-17 16:21 +0545"
            // Example line: "Gemini Models Weekly Limit Remaining 80% 2026-10-24 06:21 +0545"
            // Example line: "Claude and GPT models Weekly Limit Remaining 9% 2026-10-22 15:13 +0545"
            if let Some(pct_idx) = trimmed.find('%') {
                let prefix = &trimmed[..pct_idx];
                let suffix = trimmed[pct_idx + 1..].trim();

                let num_start =
                    prefix.rfind(|c: char| !c.is_ascii_digit()).map(|i| i + 1).unwrap_or(0);
                if let Ok(pct) = prefix[num_start..].parse::<f32>() {
                    let label_part = prefix[..num_start].trim();
                    let (name, threshold, trend_down) = if label_part.contains("Five Hour") {
                        if label_part.contains("Claude") {
                            ("Session (Claude/GPT)", Some(75.0), true)
                        } else {
                            ("Session (Gemini)", Some(75.0), true)
                        }
                    } else if label_part.contains("Weekly") {
                        if label_part.contains("Claude") {
                            ("Weekly (Claude/GPT)", Some(50.0), false)
                        } else {
                            ("Weekly (Gemini)", Some(50.0), false)
                        }
                    } else {
                        (label_part, Some(75.0), true)
                    };

                    let countdown = if let Ok(dt) =
                        DateTime::parse_from_str(suffix, "%Y-%m-%d %H:%M %z")
                    {
                        format!("resets {}", format_reset_countdown(dt.with_timezone(&Utc), now))
                    } else {
                        "resets soon".to_string()
                    };

                    limits.push(
                        PlanLimit::new(name, pct, countdown)
                            .threshold(threshold)
                            .trend_down(trend_down),
                    );
                }
            }
        }

        if limits.is_empty() {
            return None;
        }

        Some(Self {
            plan_name: "Google Antigravity Plan".to_string(),
            limits,
            footer_text: Some("Gemini 2.0 & Frontier models active · Auto-refreshed".to_string()),
            footer_action: Some("Dashboard".to_string()),
            primary: None,
            secondary: None,
        })
    }

    /// Body of OpenCode v2's `/api/experimental/usage/limits`; `data` is null when not signed in.
    pub fn parse_opencode(json: &str) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(json).ok()?;
        let data = val.get("data")?.as_object()?;
        let now = Utc::now();
        let resets = |v: &serde_json::Value| {
            v.get("resetsAt")
                .and_then(|v| v.as_i64())
                .and_then(DateTime::from_timestamp_millis)
                .map_or_else(
                    || "resets soon".to_string(),
                    |at| format!("resets {}", format_reset_countdown(at, now)),
                )
        };
        let go = data.get("go");
        let mut limits: Vec<PlanLimit> = [
            ("rolling", "Session", 75.0, true),
            ("weekly", "Weekly", 50.0, false),
            ("monthly", "Monthly", 50.0, false),
        ]
        .into_iter()
        .filter_map(|(key, label, threshold, trend_down)| {
            let meter = go?.get(key)?;
            let used = meter.get("percent")?.as_f64()? as f32;
            Some(
                PlanLimit::new(label, 100.0 - used, resets(meter))
                    .threshold(Some(threshold))
                    .trend_down(trend_down),
            )
        })
        .collect();
        for b in data.get("budgets").and_then(|v| v.as_array()).into_iter().flatten() {
            let (Some(limit), Some(spent)) =
                (b.get("limit").and_then(|v| v.as_f64()), b.get("spent").and_then(|v| v.as_f64()))
            else {
                continue;
            };
            let used = if limit > 0.0 { spent / limit * 100.0 } else { 100.0 };
            limits.push(
                PlanLimit::new(
                    format!("Budget · ${spent:.2} of ${limit:.2}"),
                    100.0 - used as f32,
                    resets(b),
                )
                .threshold(Some(75.0))
                .trend_down(true),
            );
        }
        Some(Self {
            plan_name: if go.is_some() { "OpenCode Go" } else { "OpenCode Zen" }.to_string(),
            limits,
            footer_action: Some("Dashboard".to_string()),
            ..Self::default()
        })
    }
}

pub fn format_seconds_countdown(secs: u64) -> String {
    let days = secs / 86400;
    let rem = secs % 86400;
    let hours = rem / 3600;
    let mins = (rem % 3600) / 60;
    if days > 0 {
        format!("in {}d {}h", days, hours)
    } else if hours > 0 {
        format!("in {}h {}m", hours, mins)
    } else {
        format!("in {}m", mins.max(1))
    }
}

pub fn format_reset_countdown(resets_at: DateTime<Utc>, now: DateTime<Utc>) -> String {
    let diff = resets_at.signed_duration_since(now);
    if diff.num_seconds() <= 0 {
        return "now".to_string();
    }
    let total_minutes = diff.num_minutes();
    let hours = total_minutes / 60;
    let mins = total_minutes % 60;
    let days = hours / 24;
    let rem_hours = hours % 24;
    if days > 0 {
        format!("in {}d {}h", days, rem_hours)
    } else if hours > 0 {
        format!("in {}h {}m", hours, mins)
    } else {
        format!("in {}m", mins.max(1))
    }
}

fn extract_claude_token_and_sub(secret: &str) -> (Option<String>, Option<String>) {
    if let Ok(v) = serde_json::from_str::<serde_json::Value>(secret) {
        let sub = v
            .pointer("/claudeAiOauth/subscriptionType")
            .and_then(|s| s.as_str())
            .or_else(|| v.get("subscriptionType").and_then(|s| s.as_str()))
            .map(|s| s.to_string());

        if let Some(token) = v.pointer("/claudeAiOauth/accessToken").and_then(|t| t.as_str()) {
            return (Some(token.to_string()), sub);
        }
        if let Some(token) = v.get("accessToken").and_then(|t| t.as_str()) {
            return (Some(token.to_string()), sub);
        }
        if let Some(token) = v.pointer("/oauth/accessToken").and_then(|t| t.as_str()) {
            return (Some(token.to_string()), sub);
        }
        if let Some(token) = v.get("token").and_then(|t| t.as_str()) {
            return (Some(token.to_string()), sub);
        }
    }
    let trimmed = secret.trim();
    if !trimmed.is_empty() && !trimmed.starts_with('{') {
        return (Some(trimmed.to_string()), None);
    }
    (None, None)
}

static CLAUDE_KEYCHAIN: std::sync::Mutex<Option<Option<(String, Option<String>)>>> =
    std::sync::Mutex::new(None);

fn read_claude_keychain() -> Option<(String, Option<String>)> {
    let user = std::env::var("USER").unwrap_or_default();
    for acct in [user.as_str(), "claude", ""] {
        if let Some(pwd) = claude_keychain_secret(acct)
            && let (Some(tok), sub) = extract_claude_token_and_sub(&pwd)
        {
            return Some((tok, sub));
        }
    }
    None
}

/// Claude Code's keychain item for `acct`. On macOS it's read through Apple's `security`
/// tool, which Claude Code stores the item with and its access list trusts: asking as
/// Aether would prompt again after every rebuild, since each build is a new app to macOS.
fn claude_keychain_secret(acct: &str) -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        let mut cmd = std::process::Command::new("/usr/bin/security");
        cmd.args(["find-generic-password", "-s", "Claude Code-credentials", "-w"]);
        if !acct.is_empty() {
            cmd.args(["-a", acct]);
        }
        let out = cmd.stdin(std::process::Stdio::null()).output().ok()?;
        out.status.success().then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
    }
    #[cfg(not(target_os = "macos"))]
    keyring::Entry::new("Claude Code-credentials", acct).and_then(|e| e.get_password()).ok()
}

/// Drops the cached keychain credentials, e.g. after the token stopped working.
pub fn forget_claude_credentials() {
    *CLAUDE_KEYCHAIN.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Reads Claude credentials and optional subscription type from environment, system keychain, or local credentials files.
pub fn read_claude_credentials(dir: Option<&Path>) -> Option<(String, Option<String>)> {
    // An account's dir holds its own file; env and the shared keychain entry are the default login's.
    if let Some(dir) = dir {
        let raw = fs::read_to_string(dir.join(".credentials.json")).ok()?;
        let (token, sub) = extract_claude_token_and_sub(&raw);
        return Some((token?, sub));
    }
    if let Ok(tok) = std::env::var("ANTHROPIC_AUTH_TOKEN")
        && !tok.trim().is_empty()
    {
        return Some((tok.trim().to_string(), None));
    }
    if let Ok(tok) = std::env::var("CLAUDE_CODE_TOKEN")
        && !tok.trim().is_empty()
    {
        return Some((tok.trim().to_string(), None));
    }

    // keychain read can raise a blocking macOS password prompt: ask once, reuse until forgotten
    let mut cached = CLAUDE_KEYCHAIN.lock().unwrap_or_else(|e| e.into_inner());
    let found = cached.get_or_insert_with(read_claude_keychain).clone();
    drop(cached);
    if found.is_some() {
        return found;
    }

    let home = home_dir();
    let cred_paths = [
        home.join(".claude").join(".credentials.json"),
        home.join(".claude.json"),
        home.join(".config").join("claude").join("credentials.json"),
    ];

    for path in &cred_paths {
        if let Ok(raw) = fs::read_to_string(path) {
            let (token, sub) = extract_claude_token_and_sub(&raw);
            if let Some(tok) = token {
                return Some((tok, sub));
            }
        }
    }

    None
}

fn run_in_tokio<F, T>(f: F) -> Option<T>
where
    F: std::future::Future<Output = Option<T>>,
{
    let rt = tokio::runtime::Builder::new_current_thread().enable_all().build().ok()?;
    rt.block_on(f)
}

/// Fetches Claude plan rate limits and quota usage via Anthropic OAuth endpoint.
pub fn fetch_claude_plan_usage(token: &str, subscription_hint: Option<&str>) -> Option<PlanUsage> {
    let token = token.to_string();
    let sub = subscription_hint.map(|s| s.to_string());
    run_in_tokio(async move {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(4)).build().ok()?;
        let res = client
            .get("https://api.anthropic.com/api/oauth/usage")
            .header("Authorization", format!("Bearer {token}"))
            .header("anthropic-version", "2023-06-01")
            .header("User-Agent", "Claude-Code/0.1.0")
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let text = res.text().await.ok()?;
        PlanUsage::parse_anthropic(&text, sub.as_deref())
    })
}

/// Codex's auth file: the account's `dir`, else `CODEX_HOME`, else `~/.codex`.
pub fn codex_auth_path(dir: Option<&Path>) -> PathBuf {
    match (dir, std::env::var_os("CODEX_HOME")) {
        (Some(dir), _) => dir.join("auth.json"),
        (None, Some(dir)) if !dir.is_empty() => PathBuf::from(dir).join("auth.json"),
        _ => home_dir().join(".codex").join("auth.json"),
    }
}

/// Reads the Codex auth token for the account in `dir` (None: the CLI's own login).
pub fn read_codex_token(dir: Option<&Path>) -> Option<String> {
    let auth_path = codex_auth_path(dir);
    if let Ok(raw) = fs::read_to_string(auth_path)
        && let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw)
        && let Some(tok) = val.pointer("/tokens/access_token").and_then(|t| t.as_str())
    {
        return Some(tok.to_string());
    }
    None
}

/// Fetches Codex rate limits and reset credits via ChatGPT backend API.
pub fn fetch_codex_plan_usage(token: &str) -> Option<PlanUsage> {
    let token = token.to_string();
    run_in_tokio(async move {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(4)).build().ok()?;
        let res = client
            .get("https://chatgpt.com/backend-api/wham/usage")
            .header("Authorization", format!("Bearer {token}"))
            .header("User-Agent", "codex/0.163.0")
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let text = res.text().await.ok()?;
        PlanUsage::parse_codex(&text)
    })
}

/// Spend and what's left for one API key.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct KeyUsage {
    /// Symbol the amounts are in.
    pub currency: &'static str,
    pub today: Option<f64>,
    pub week: Option<f64>,
    pub month: Option<f64>,
    pub total: Option<f64>,
    /// What the key can still spend: OpenRouter's per-key limit, DeepSeek's balance.
    /// None when no limit is set.
    pub left: Option<f64>,
    /// DeepSeek says whether the balance covers a call.
    pub available: Option<bool>,
}

impl KeyUsage {
    /// Body of OpenRouter's `GET /api/v1/key`, which any key may call about itself.
    pub fn parse_openrouter(json: &str) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(json).ok()?;
        let data = val.get("data")?;
        let num = |k: &str| data.get(k).and_then(serde_json::Value::as_f64);
        Some(Self {
            currency: "$",
            today: num("usage_daily"),
            week: num("usage_weekly"),
            month: num("usage_monthly"),
            total: num("usage"),
            left: num("limit_remaining"),
            available: None,
        })
    }

    /// Body of DeepSeek's `GET /user/balance`: an account balance, no spend history.
    pub fn parse_deepseek(json: &str) -> Option<Self> {
        let val: serde_json::Value = serde_json::from_str(json).ok()?;
        let infos = val.get("balance_infos")?.as_array()?;
        let info = infos.iter().find(|i| i["currency"] == "USD").or_else(|| infos.first());
        Some(Self {
            currency: if info.is_some_and(|i| i["currency"] == "CNY") { "¥" } else { "$" },
            left: info.and_then(|i| i["total_balance"].as_str()?.parse().ok()),
            available: val.get("is_available").and_then(serde_json::Value::as_bool),
            ..Self::default()
        })
    }

    fn money(&self, amount: f64) -> String {
        format!("{}{amount:.2}", self.currency)
    }

    /// One line for a key's row: "$0.42 today · $3.10 this month · $12.00 left".
    pub fn summary(&self) -> String {
        [(self.today, "today"), (self.month, "this month"), (self.left, "left")]
            .into_iter()
            .filter_map(|(amount, what)| Some(format!("{} {what}", self.money(amount?))))
            .collect::<Vec<_>>()
            .join(" · ")
    }

    /// The status bar card for the key in use. Its first line is what the strip shows.
    pub fn plan_usage(&self, plan_name: String) -> PlanUsage {
        let limits = [
            ("Left", self.left, "left"),
            ("Today", self.today, "spent"),
            ("This week", self.week, "spent"),
            ("This month", self.month, "spent"),
            ("All time", self.total, "spent"),
        ]
        .into_iter()
        .filter_map(|(label, amount, what)| {
            Some(PlanLimit::new(label, 100.0, format!("{} {what}", self.money(amount?))))
        })
        .collect();
        PlanUsage { plan_name, limits, ..PlanUsage::default() }
    }
}

/// Fetches what one OpenRouter or DeepSeek key has spent and has left.
pub fn fetch_key_usage(provider: Provider, api_key: &str) -> Option<KeyUsage> {
    let url = match provider {
        Provider::OpenRouter => "https://openrouter.ai/api/v1/key",
        Provider::DeepSeek => "https://api.deepseek.com/user/balance",
        _ => return None,
    };
    let key = api_key.to_string();
    run_in_tokio(async move {
        let client = reqwest::Client::builder().timeout(Duration::from_secs(4)).build().ok()?;
        let res = client
            .get(url)
            .header("Authorization", format!("Bearer {key}"))
            .header("User-Agent", "aether/0.1.0")
            .send()
            .await
            .ok()?;
        if !res.status().is_success() {
            return None;
        }
        let text = res.text().await.ok()?;
        match provider {
            Provider::DeepSeek => KeyUsage::parse_deepseek(&text),
            _ => KeyUsage::parse_openrouter(&text),
        }
    })
}

/// Fetches OpenCode Go and Console budget limits from the running OpenCode service.
pub fn fetch_opencode_plan_usage() -> Option<PlanUsage> {
    let api = aether_driver::opencode::service_api()?;
    let Ok((200, body)) = api.send(
        reqwest::Method::GET,
        "/api/experimental/usage/limits",
        None,
        Duration::from_secs(16),
    ) else {
        return None;
    };
    PlanUsage::parse_opencode(&body)
}

/// Fetches Antigravity quota by invoking `agy -p /usage`; with `home`, for the account
/// signed in there instead of agy's own login.
pub fn fetch_antigravity_plan_usage(
    binary: &str,
    home: Option<&std::path::Path>,
) -> Option<PlanUsage> {
    let bin = aether_core::find_binary("agy", binary)?;
    let mut cmd = aether_core::command(bin);
    if let Some(home) = home {
        cmd.env("HOME", home);
    }
    let out = cmd.arg("-p").arg("/usage").output().ok()?;
    if !out.status.success() {
        return None;
    }
    PlanUsage::parse_antigravity(&String::from_utf8_lossy(&out.stdout))
}

/// Placeholder until a provider's real limits load; never invented numbers.
pub fn default_plan_usage(provider: &str) -> PlanUsage {
    PlanUsage { plan_name: provider.to_string(), ..PlanUsage::default() }
}

/// Tightest remaining window; `None` when the plan exposes no meters.
pub fn headroom(usage: &PlanUsage) -> Option<f32> {
    usage.limits.iter().map(|l| l.percent_left).reduce(f32::min)
}

/// Picks the provider with the most headroom per running chat, returning it with its raw
/// tightest percent left. Candidates are `(provider, usage, running chats)`; ties keep the
/// earlier candidate, so callers pass them in a fixed order.
pub fn best_provider<'a>(
    cands: impl IntoIterator<Item = (Provider, &'a PlanUsage, usize)>,
) -> Option<(Provider, f32)> {
    let mut best: Option<(Provider, f32, f32)> = None;
    for (provider, usage, running) in cands {
        let Some(left) = headroom(usage) else { continue };
        let score = left / (1 + running) as f32;
        if best.is_none_or(|(_, _, top)| score > top) {
            best = Some((provider, left, score));
        }
    }
    best.map(|(provider, left, _)| (provider, left))
}

#[cfg(test)]
#[path = "../tests/unit/usage.rs"]
mod tests;
