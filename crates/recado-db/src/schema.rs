//! Hand-maintained mapping of migrations/0001_initial.sql. All non-optional
//! columns are required. IDs use uuidv7() and creation times default to now().
//! Except for global identity tables, sites.id is the cascading tenant FK.
use recado_core::Settings;
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, types::Json};
use time::OffsetDateTime as Instant;
use uuid::Uuid;

#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[sqlx(type_name = "site_role", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Role {
    Owner,
    Moderator,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::Type)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[sqlx(type_name = "comment_status", rename_all = "lowercase")]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pending,
    Published,
    Hidden,
    Spam,
}
#[derive(Debug, Copy, Clone, PartialEq, Eq, sqlx::Type)]
#[sqlx(type_name = "job_state", rename_all = "lowercase")]
pub enum JobState {
    Pending,
    Running,
    Succeeded,
    Failed,
}

/// Unique (issuer, subject), not email.
#[derive(FromRow)]
pub struct User {
    pub id: Uuid,
    pub issuer: String,
    pub subject: String,
    pub name: String,
    pub created_at: Instant,
}
/// Unique normalized; email 3..254 bytes. Deleted with its user.
#[derive(FromRow)]
pub struct UserEmail {
    pub id: Uuid,
    pub user_id: Uuid,
    pub email: String,
    pub normalized: String,
}
/// PK token_hash; indexed by expiry. Logout deletes the row.
#[derive(FromRow)]
pub struct Session {
    pub token_hash: Vec<u8>,
    pub user_id: Uuid,
    pub can_create: bool,
    pub csrf: String,
    pub expires_at: Instant,
}
/// Owner id + generated 'owner' role reference the membership at COMMIT.
/// Name 1..100; settings JSONB defaults to {}.
#[derive(FromRow)]
pub struct Site {
    pub id: Uuid,
    pub name: String,
    pub owner_id: Uuid,
    pub owner_role: Role,
    pub settings: Json<Settings>,
    pub created_at: Instant,
}
/// PK (site_id,user_id), indexed user_id; one owner per site. Defaults moderator,
/// notifications off. Label <=32; email_id belongs to user, cleared on unbind.
#[derive(FromRow)]
pub struct SiteMember {
    pub site_id: Uuid,
    pub user_id: Uuid,
    pub role: Role,
    pub label: Option<String>,
    pub notify: bool,
    pub email_id: Option<Uuid>,
}
/// Unique token_hash; consumed by deletion.
#[derive(FromRow)]
pub struct Invite {
    pub id: Uuid,
    pub site_id: Uuid,
    pub token_hash: Vec<u8>,
    pub expires_at: Instant,
}
/// Both refs present or both absent. They share site/page/thread; no self-reference.
/// Generated thread_id = root_id ?? id. Indexes: roots by page, replies by root,
/// status (all time + ID ordered), normalized email, unpurged deleted_at.
/// Pending by default, notifications on. Purge clears all identifying content.
#[derive(FromRow)]
pub struct Comment {
    pub id: Uuid,
    pub site_id: Uuid,
    pub page_id: String,
    pub url: Option<String>,
    pub root_id: Option<Uuid>,
    pub reply_to_id: Option<Uuid>,
    pub thread_id: Uuid,
    pub author_name: Option<String>,
    pub email: Option<String>,
    pub normalized_email: Option<String>,
    pub website: Option<String>,
    pub ip: Option<ipnet::IpNet>,
    pub user_agent: Option<String>,
    pub device: Option<sqlx::types::Json<crate::client_info::Device>>,
    pub location: Option<sqlx::types::Json<crate::client_info::Location>>,
    pub content: Option<String>,
    pub status: Status,
    pub notify_on_reply: bool,
    pub created_at: Instant,
    pub published_at: Option<Instant>,
    pub edited_at: Option<Instant>,
    pub deleted_at: Option<Instant>,
    pub purged: bool,
}
/// Unique site/kind/pattern. ip, email, keyword or regex; reject or review.
#[derive(FromRow)]
pub struct Rule {
    pub id: Uuid,
    pub site_id: Uuid,
    pub kind: String,
    pub pattern: String,
    pub action: String,
}
/// PK site/kind.
#[derive(FromRow)]
pub struct SiteSecret {
    pub site_id: Uuid,
    pub kind: String,
    pub ciphertext: Vec<u8>,
}
/// Enabled, non-sensitive by default.
#[derive(FromRow)]
pub struct Webhook {
    pub id: Uuid,
    pub site_id: Uuid,
    pub url: String,
    pub ciphertext: Vec<u8>,
    pub events: Vec<String>,
    pub sensitive: bool,
    pub enabled: bool,
}
/// Unique with nulls not distinct. NULL is site-wide; otherwise follows comment deletion.
#[derive(FromRow)]
pub struct Unsubscription {
    pub site_id: Uuid,
    pub normalized_email: String,
    pub comment_id: Option<Uuid>,
}
/// Unique site/event/channel/target. email or webhook; pending, 0 attempts,
/// due now; partial index by due_at,id also covers expired running leases.
#[derive(FromRow)]
pub struct Job {
    pub id: Uuid,
    pub site_id: Uuid,
    pub event_id: Uuid,
    pub channel: String,
    pub target: String,
    pub payload: serde_json::Value,
    pub state: JobState,
    pub attempts: i32,
    pub due_at: Instant,
    pub lease_id: Option<Uuid>,
    pub finished_at: Option<Instant>,
    pub last_error: Option<String>,
}
/// PK site/source/instance/original_id. Keep the mapping after comment purge.
#[derive(FromRow)]
pub struct ImportId {
    pub site_id: Uuid,
    pub source: String,
    pub instance: String,
    pub original_id: String,
    pub comment_id: Option<Uuid>,
}
