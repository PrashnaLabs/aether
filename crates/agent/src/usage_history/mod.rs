//! Local usage history across Claude Code, Codex, Pi, OpenCode, Antigravity,
//! and OpenRouter/DeepSeek/Aether chats.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::Duration;

use aether_core::Provider;
use chrono::{Datelike as _, NaiveDate};
use serde::{Deserialize, Serialize};

mod aggregate;
mod discovery;
mod parsers;
mod pricing;

pub use aggregate::{scan, scan_cached};
pub use parsers::{CodexScanState, collect_saved_chat_records};
pub use pricing::load_rate_table;

pub const WINDOW_CHOICES: [UsageWindow; 5] = [
    UsageWindow::TrailingDays(7),
    UsageWindow::TrailingDays(30),
    UsageWindow::TrailingDays(90),
    UsageWindow::ThisMonth,
    UsageWindow::LastMonth,
];

pub const MONTHLY_WINDOW: UsageWindow = UsageWindow::Months(12);

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UsageWindow {
    TrailingDays(u32),
    Months(u32),
    ThisMonth,
    LastMonth,
}

impl UsageWindow {
    pub fn bounds(self, today: NaiveDate) -> (NaiveDate, NaiveDate) {
        match self {
            UsageWindow::TrailingDays(days) => {
                (today - chrono::Days::new(u64::from(days.saturating_sub(1))), today)
            }
            UsageWindow::Months(months) => (
                first_of_month(today)
                    .checked_sub_months(chrono::Months::new(months.saturating_sub(1)))
                    .unwrap_or_else(|| first_of_month(today)),
                today,
            ),
            UsageWindow::ThisMonth => (first_of_month(today), today),
            UsageWindow::LastMonth => {
                let this_first = first_of_month(today);
                (
                    this_first.checked_sub_months(chrono::Months::new(1)).unwrap_or(this_first),
                    this_first.pred_opt().unwrap_or(today),
                )
            }
        }
    }
}

pub fn first_of_month(day: NaiveDate) -> NaiveDate {
    day.with_day(1).unwrap_or(day)
}

pub fn enumerate_days(since_day: NaiveDate, until_day: NaiveDate) -> Vec<NaiveDate> {
    let mut days = Vec::new();
    let mut cursor = since_day;
    while cursor <= until_day {
        days.push(cursor);
        cursor = cursor + chrono::Days::new(1);
    }
    days
}

pub fn enumerate_months(since_day: NaiveDate, until_day: NaiveDate) -> Vec<NaiveDate> {
    let mut months = Vec::new();
    let mut cursor = first_of_month(since_day);
    let last = first_of_month(until_day);
    while cursor <= last {
        months.push(cursor);
        let Some(next) = cursor.checked_add_months(chrono::Months::new(1)) else {
            break;
        };
        cursor = next;
    }
    months
}

pub fn days_in_month(first_day: NaiveDate) -> u32 {
    first_day
        .checked_add_months(chrono::Months::new(1))
        .and_then(|next| next.pred_opt())
        .map(|last| last.day())
        .unwrap_or(31)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum UsageProvider {
    Claude,
    Codex,
    Pi,
    OpenCode,
    Antigravity,
    OpenRouter,
    DeepSeek,
    Local,
    Acp,
    LocalAgent,
}

impl UsageProvider {
    pub const COUNT: usize = 10;
    pub const ALL: [UsageProvider; Self::COUNT] = [
        UsageProvider::Claude,
        UsageProvider::Codex,
        UsageProvider::Pi,
        UsageProvider::OpenCode,
        UsageProvider::Antigravity,
        UsageProvider::OpenRouter,
        UsageProvider::DeepSeek,
        UsageProvider::Local,
        UsageProvider::Acp,
        UsageProvider::LocalAgent,
    ];

    pub fn label(self) -> &'static str {
        match self {
            UsageProvider::Claude => "Claude Code",
            UsageProvider::Codex => "Codex",
            UsageProvider::Pi => "Pi",
            UsageProvider::OpenCode => "OpenCode",
            UsageProvider::Antigravity => "Antigravity",
            UsageProvider::OpenRouter => "OpenRouter",
            UsageProvider::DeepSeek => "DeepSeek",
            UsageProvider::Local => "Local models",
            UsageProvider::Acp => "ACP agent",
            UsageProvider::LocalAgent => "Local agent",
        }
    }

    pub fn index(self) -> usize {
        match self {
            UsageProvider::Claude => 0,
            UsageProvider::Codex => 1,
            UsageProvider::Pi => 2,
            UsageProvider::OpenCode => 3,
            UsageProvider::Antigravity => 4,
            UsageProvider::OpenRouter => 5,
            UsageProvider::DeepSeek => 6,
            UsageProvider::Local => 7,
            UsageProvider::Acp => 8,
            UsageProvider::LocalAgent => 9,
        }
    }

    pub fn from_aether(provider: Provider) -> Self {
        match provider {
            Provider::Claude => UsageProvider::Claude,
            Provider::Codex => UsageProvider::Codex,
            Provider::Pi => UsageProvider::Pi,
            Provider::OpenCode => UsageProvider::OpenCode,
            Provider::Antigravity => UsageProvider::Antigravity,
            Provider::OpenRouter => UsageProvider::OpenRouter,
            Provider::DeepSeek => UsageProvider::DeepSeek,
            Provider::Local => UsageProvider::Local,
            Provider::Acp => UsageProvider::Acp,
            Provider::LocalAgent => UsageProvider::LocalAgent,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenTotals {
    pub uncached_input: u64,
    pub cached_input: u64,
    pub cache_creation: u64,
    pub output: u64,
    pub reasoning: u64,
}

impl TokenTotals {
    pub fn total(&self) -> u64 {
        self.uncached_input + self.cached_input + self.cache_creation + self.output
    }

    pub fn add(&mut self, other: &TokenTotals) {
        self.uncached_input += other.uncached_input;
        self.cached_input += other.cached_input;
        self.cache_creation += other.cache_creation;
        self.output += other.output;
        self.reasoning += other.reasoning;
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum PricingStatus {
    Fresh,
    Cached,
    Unavailable,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderSlice {
    pub provider: UsageProvider,
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub cost_share: f64,
    pub token_share: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelSlice {
    pub provider: UsageProvider,
    pub model: String,
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub cost_share: f64,
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderDay {
    pub cost_usd: f64,
    pub total_tokens: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DaySlice {
    pub day: NaiveDate,
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub by_provider: [ProviderDay; UsageProvider::COUNT],
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CostQuality {
    pub provider_reported_share: f64,
    pub model_priced_share: f64,
    pub unpriced_share: f64,
    pub cache_savings_usd: f64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonthSlice {
    pub first_day: NaiveDate,
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub by_provider: [ProviderDay; UsageProvider::COUNT],
    pub sessions: u64,
    pub active_days: u32,
    pub top_models: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectSlice {
    pub path: String,
    pub cost_usd: f64,
    pub total_tokens: u64,
    pub by_provider: [ProviderDay; UsageProvider::COUNT],
    pub sessions: u64,
    pub cost_share: f64,
    pub last_day: Option<NaiveDate>,
    pub top_models: Vec<(String, f64)>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UsageHistory {
    pub window: UsageWindow,
    pub since_day: NaiveDate,
    pub until_day: NaiveDate,
    pub totals: TokenTotals,
    pub total_tokens: u64,
    pub cost_usd: f64,
    pub records: u64,
    pub sessions: u64,
    pub providers: Vec<ProviderSlice>,
    pub models: Vec<ModelSlice>,
    pub daily: Vec<DaySlice>,
    pub months: Vec<MonthSlice>,
    pub projects: Vec<ProjectSlice>,
    pub quality: CostQuality,
    pub pricing: PricingStatus,
    pub scanned_files: usize,
    pub skipped_files: usize,
    pub errors: Vec<String>,
    pub scan_duration: Duration,
}

impl UsageHistory {
    pub fn day(&self, day: NaiveDate) -> Option<&DaySlice> {
        self.daily
            .binary_search_by_key(&day, |slice| slice.day)
            .ok()
            .map(|index| &self.daily[index])
    }

    pub fn month(&self, first_day: NaiveDate) -> Option<&MonthSlice> {
        self.months
            .binary_search_by_key(&first_day, |slice| slice.first_day)
            .ok()
            .map(|index| &self.months[index])
    }
}

#[derive(Clone, Debug)]
pub struct UsageRecord {
    pub provider: UsageProvider,
    pub timestamp_ms: i64,
    pub model: String,
    pub session_id: String,
    pub project: String,
    pub totals: TokenTotals,
    pub reported_cost_usd: Option<f64>,
    pub dedupe_key: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ModelRate {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_creation: f64,
}

#[derive(Clone)]
pub struct RateTable {
    rates: HashMap<String, ModelRate>,
    pub status: PricingStatus,
}

impl RateTable {
    pub fn unavailable() -> Self {
        Self { rates: HashMap::new(), status: PricingStatus::Unavailable }
    }
}

pub struct FileCacheEntry {
    pub size: u64,
    pub mtime_ms: i64,
    pub provider: UsageProvider,
    pub records: Vec<UsageRecord>,
}

pub type ScanCache = HashMap<PathBuf, FileCacheEntry>;

#[cfg(test)]
pub(super) fn rate_table(entries: &[(&str, ModelRate)]) -> RateTable {
    RateTable {
        rates: entries.iter().map(|(name, rate)| ((*name).to_owned(), *rate)).collect(),
        status: PricingStatus::Fresh,
    }
}

#[cfg(test)]
pub(super) const FLAT_RATE: ModelRate =
    ModelRate { input: 1e-6, output: 2e-6, cache_read: 1e-7, cache_creation: 1.25e-6 };

#[cfg(test)]
#[path = "../../tests/unit/usage_history/mod.rs"]
mod tests;
