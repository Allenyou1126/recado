//! Shared domain rules. No HTTP or database dependencies.
use serde::{Deserialize, Serialize};
use std::net::IpAddr;

/// Conservative internet-routable addresses. Callers normalize IPv4-mapped IPs as needed.
pub fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => {
            let [first, second, third, _] = a.octets();
            !a.is_private()
                && !a.is_loopback()
                && !a.is_link_local()
                && !a.is_documentation()
                && first != 0
                && first < 224
                && !matches!(
                    (first, second, third),
                    (100, 64..=127, _) | (192, 0, 0) | (192, 88, 99) | (198, 18..=19, _)
                )
        }
        IpAddr::V6(a) => {
            let s = a.segments();
            (0x2000..=0x3fff).contains(&s[0])
                && !matches!(
                    (s[0], s[1]),
                    (0x2001, 0..=0x1ff | 0xdb8) | (0x2002, _) | (0x3fff, 0..=0xfff)
                )
        }
    }
}

pub fn normalized_email(value: &str) -> String {
    value.trim().to_lowercase()
}

#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub enum Moderation {
    Direct,
    All,
    #[default]
    First,
}

#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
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
    pub save_device: bool,
    pub save_location: bool,
    pub public_device: bool,
    pub public_location: bool,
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
            save_device: true,
            save_location: true,
            public_device: false,
            public_location: false,
        }
    }
}

/// Reject address lists, display names and header control characters. The
/// mail transport does the final mailbox parse before any delivery.
pub fn valid_email(value: &str) -> bool {
    let Some((local, domain)) = value.split_once('@') else {
        return false;
    };
    value.len() <= 254
        && !local.is_empty()
        && local.len() <= 64
        && !domain.is_empty()
        && !value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || "<>()[],;:\\\"".contains(c))
        && !local.starts_with('.')
        && !local.ends_with('.')
        && !local.contains("..")
        && domain.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_alphanumeric() || c == '-')
        })
}

pub fn http_url(value: &str) -> Option<url::Url> {
    let url = url::Url::parse(value).ok()?;
    (value.len() <= 2048
        && !value.chars().any(char::is_control)
        && matches!(url.scheme(), "http" | "https")
        && url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none())
    .then_some(url)
}
fn valid_origin(pattern: &str) -> bool {
    let host = pattern.replacen("://*.", "://", 1);
    if host.contains('*') {
        return false;
    }
    http_url(&host).is_some_and(|u| {
        u.origin().ascii_serialization() == host && (pattern == host || u.domain().is_some())
    })
}
impl Settings {
    pub fn allows(&self, origin: &str) -> bool {
        let Some(url) = http_url(origin).filter(|u| u.origin().ascii_serialization() == origin)
        else {
            return false;
        };
        self.allowed_origins.iter().any(|entry| {
            if entry == origin {
                return true;
            }
            let Some((scheme, rest)) = entry.split_once("://*.") else {
                return false;
            };
            let Some(base) = http_url(&format!("{scheme}://{rest}")) else {
                return false;
            };
            url.scheme() == base.scheme()
                && url.port() == base.port()
                && url
                    .domain()
                    .zip(base.domain())
                    .is_some_and(|(host, parent)| {
                        host.strip_suffix(parent)
                            .is_some_and(|prefix| prefix.ends_with('.'))
                    })
        })
    }
    pub fn valid(&self) -> bool {
        self.retention_days > 0
            && self.allowed_origins.len() <= 100
            && self.allowed_origins.iter().all(|v| valid_origin(v))
            && self.owner_label.chars().count() <= 32
            && self.moderator_label.chars().count() <= 32
            && http_url(&self.avatar_base).is_some_and(|u| {
                u.scheme() == "https" && u.query().is_none() && u.fragment().is_none()
            })
    }
}
