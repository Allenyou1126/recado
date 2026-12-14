//! Shared domain rules. No HTTP or database dependencies.
use serde::{Deserialize, Serialize};

pub fn normalized_email(value: &str) -> String {
    value.trim().to_lowercase()
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Moderation {
    Direct,
    All,
    #[default]
    First,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields, rename_all = "camelCase")]
pub struct Settings {
    pub allowed_origins: Vec<String>,
    pub require_email: bool,
    pub moderation: Moderation,
    pub owner_label: String,
    pub moderator_label: String,
    pub avatar_base: String,
    pub retention_days: u16,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            allowed_origins: vec![],
            require_email: true,
            moderation: Moderation::First,
            owner_label: "博主".into(),
            moderator_label: "审核员".into(),
            avatar_base: "https://www.gravatar.com/avatar/".into(),
            retention_days: 30,
        }
    }
}
