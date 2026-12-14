//! Versioned exchange records, separate from storage models. No account, site
//! credential, subscriber token or delivery payload belongs in these documents.
mod export;
mod import;
use crate::Status;
use recado_core::Settings;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, net::IpAddr};
use time::OffsetDateTime;

#[derive(Debug, thiserror::Error)]
pub enum Failure {
    #[error("invalid Recado exchange format or version")]
    Format,
    #[error("invalid site settings or rule")]
    Configuration,
    #[error("invalid unsubscribe record")]
    Unsubscription,
    #[error("site not found or not authorized")]
    Forbidden,
    #[error("database exchange failed")]
    Database(#[from] sqlx::Error),
    #[error("exchange serialization failed")]
    Json(#[from] serde_json::Error),
}
type Result<T> = std::result::Result<T, Failure>;

#[derive(Default, Clone, Copy, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Options {
    pub include_network: bool,
    pub include_spam: bool,
    pub include_deleted: bool,
    pub include_settings: bool,
    pub include_rules: bool,
    pub tolerant: bool,
    pub dry_run: bool,
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Document {
    pub format: String,
    pub version: u32,
    #[serde(with = "time::serde::rfc3339")]
    #[cfg_attr(feature = "schemars", schemars(with = "String"))]
    pub exported_at: OffsetDateTime,
    pub source: Source,
    pub site: SiteInfo,
    pub comments: Vec<Value>,
    pub unsubscriptions: Vec<Unsubscribe>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rules: Option<Vec<RuleData>>,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Source {
    pub name: String,
    pub instance: String,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct SiteInfo {
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub settings: Option<Settings>,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct RuleData {
    pub kind: String,
    pub action: String,
    pub pattern: String,
}
#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Unsubscribe {
    pub email: String,
    pub comment_id: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Author {
    name: String,
    email: Option<String>,
    website: Option<String>,
}
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Record {
    id: String,
    page_id: String,
    url: Option<String>,
    root_id: Option<String>,
    reply_to_id: Option<String>,
    author: Option<Author>,
    content: Option<String>,
    status: Status,
    #[serde(with = "time::serde::rfc3339")]
    created_at: OffsetDateTime,
    #[serde(default, with = "time::serde::rfc3339::option")]
    edited_at: Option<OffsetDateTime>,
    #[serde(default, with = "time::serde::rfc3339::option")]
    deleted_at: Option<OffsetDateTime>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ip: Option<IpAddr>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    user_agent: Option<String>,
    #[serde(default)]
    notify_on_reply: bool,
    #[serde(default)]
    purged: bool,
}
#[derive(Default, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Report {
    pub total: usize,
    pub added: usize,
    pub skipped: usize,
    pub errors: Vec<Issue>,
    pub committed: bool,
    pub pages: BTreeMap<String, usize>,
    pub statuses: BTreeMap<String, usize>,
    pub roots: usize,
    pub replies: usize,
    pub unsubscriptions: usize,
}
#[derive(Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
pub struct Issue {
    pub index: usize,
    pub id: Option<String>,
    pub reason: &'static str,
}
