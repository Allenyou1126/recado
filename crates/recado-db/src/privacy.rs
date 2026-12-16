//! Owner-only, site-scoped maintenance. Previews contain counts, never visitor data.
use crate::{
    Scoped,
    client_info::{Device, Location},
    schema::Site,
};
use ring::{hmac, rand::SystemRandom};
use serde::{Deserialize, Serialize};
use sqlx::{FromRow, types::Json};
use std::sync::LazyLock;
use uuid::Uuid;

#[derive(Clone, Copy, Serialize, Deserialize, PartialEq)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub enum PrivacyAction {
    Backfill,
    Clear,
}

#[derive(Deserialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PrivacyRequest {
    pub action: PrivacyAction,
    pub device: bool,
    pub location: bool,
    pub token: Option<String>,
    pub confirmation: Option<String>,
}

#[derive(Default, Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PrivacyReport {
    pub affected: usize,
    pub devices: usize,
    pub locations: usize,
    pub missing_agent: usize,
    pub missing_ip: usize,
    pub unknown_device: usize,
    pub unknown_geo: usize,
    pub unknown_isp: usize,
    pub geo_available: bool,
    pub isp_available: bool,
    pub collecting: bool,
    pub committed: bool,
    pub token: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum PrivacyError {
    #[error("not owner")]
    Forbidden,
    #[error("invalid selection or confirmation")]
    Invalid,
    #[error("preview no longer matches")]
    Stale,
    #[error(transparent)]
    Database(#[from] sqlx::Error),
}

#[derive(FromRow)]
struct Row {
    id: Uuid,
    ip: Option<ipnet::IpNet>,
    user_agent: Option<String>,
    device: Option<Json<Device>>,
    location: Option<Json<Location>>,
}

// A restart (including a database-file refresh) always invalidates outstanding previews.
static PREVIEW_KEY: LazyLock<hmac::Key> = LazyLock::new(|| {
    hmac::Key::generate(hmac::HMAC_SHA256, &SystemRandom::new()).expect("system randomness")
});

impl Scoped<'_> {
    pub async fn privacy(
        &self,
        actor: Uuid,
        req: PrivacyRequest,
    ) -> Result<PrivacyReport, PrivacyError> {
        if !req.device && !req.location {
            return Err(PrivacyError::Invalid);
        }
        let mut tx = self.db.begin().await?;
        let apply = req.token.is_some();
        let site_query = if apply {
            sqlx::query("SET LOCAL lock_timeout = '2s'")
                .execute(&mut *tx)
                .await?;
            // Compatible with the KEY SHARE acquired by jobs' FK during moderation.
            "SELECT * FROM sites WHERE id=$1 AND owner_id=$2 FOR NO KEY UPDATE"
        } else {
            sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
                .execute(&mut *tx)
                .await?;
            "SELECT * FROM sites WHERE id=$1 AND owner_id=$2"
        };
        let site: Site = sqlx::query_as(site_query)
            .bind(self.id)
            .bind(actor)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(PrivacyError::Forbidden)?;
        let clear = req.action == PrivacyAction::Clear;
        if apply && clear && req.confirmation.as_deref() != Some(&site.name) {
            return Err(PrivacyError::Invalid);
        }
        let policy = &site.settings.0;
        let device = req.device && (clear || policy.save_device);
        let location = req.location && (clear || policy.save_location);
        let lookups = &self.db.lookups;
        let mut report = PrivacyReport {
            geo_available: lookups.geo_available(),
            isp_available: lookups.isp_available(),
            collecting: (req.device && policy.save_device)
                || (req.location && policy.save_location),
            ..Default::default()
        };
        let mut fingerprint = hmac::Context::with_key(&PREVIEW_KEY);
        fingerprint.update(
            &serde_json::to_vec(&(
                self.id,
                actor,
                site.name,
                policy,
                req.action,
                req.device,
                req.location,
            ))
            .expect("serializable settings"),
        );
        // Bind the complete target set before any UPDATE. The site lock prevents
        // insertions; the row locks prevent edits after we check each revision.
        let mut cursor: Option<Uuid> = None;
        let versions = if apply {
            "SELECT id,xmin::text FROM comments WHERE site_id=$1 AND NOT purged AND ($2::uuid IS NULL OR id>$2) ORDER BY id LIMIT 512 FOR NO KEY UPDATE"
        } else {
            "SELECT id,xmin::text FROM comments WHERE site_id=$1 AND NOT purged AND ($2::uuid IS NULL OR id>$2) ORDER BY id LIMIT 512"
        };
        loop {
            let batch: Vec<(Uuid, String)> = sqlx::query_as(versions)
                .bind(self.id)
                .bind(cursor)
                .fetch_all(&mut *tx)
                .await?;
            if batch.is_empty() {
                break;
            }
            for (id, revision) in batch {
                cursor = Some(id);
                fingerprint.update(id.as_bytes());
                fingerprint.update(revision.as_bytes());
                fingerprint.update(&[0]);
            }
        }
        let token = fingerprint
            .sign()
            .as_ref()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        if let Some(given) = req.token {
            if given != token {
                return Err(PrivacyError::Stale);
            }
        } else {
            report.token = Some(token);
        }
        cursor = None;
        loop {
            let rows: Vec<Row> = sqlx::query_as("SELECT id,ip,user_agent,device,location FROM comments
                WHERE site_id=$1 AND NOT purged AND ($2::uuid IS NULL OR id>$2) ORDER BY id LIMIT 256")
                .bind(self.id).bind(cursor).fetch_all(&mut *tx).await?;
            if rows.is_empty() {
                break;
            }
            let mut changes = Vec::new();
            for row in rows {
                cursor = Some(row.id);
                let mut new_device = None;
                let mut new_location = None;
                if !clear {
                    if device && row.device.is_none() {
                        if let Some(ua) = row.user_agent.as_deref() {
                            new_device = Device::parse(ua);
                            report.unknown_device += usize::from(new_device.is_none());
                        } else {
                            report.missing_agent += 1;
                        }
                    }
                    if location {
                        if let Some(ip) = row.ip {
                            let old = row.location.map(|v| v.0).unwrap_or_default();
                            let mut updated = old.clone();
                            let found = lookups.lookup(ip.addr()).unwrap_or_default();
                            updated.country = updated.country.or(found.country);
                            updated.region = updated.region.or(found.region);
                            updated.city = updated.city.or(found.city);
                            updated.isp = updated.isp.or(found.isp);
                            if report.geo_available
                                && updated.country.is_none()
                                && updated.region.is_none()
                                && updated.city.is_none()
                            {
                                report.unknown_geo += 1;
                            }
                            if report.isp_available && updated.isp.is_none() {
                                report.unknown_isp += 1;
                            }
                            if old != updated {
                                new_location = Some(updated);
                            }
                        } else {
                            report.missing_ip += 1;
                        }
                    }
                }
                let change_device = if clear {
                    device && row.user_agent.is_some()
                } else {
                    new_device.is_some()
                };
                let change_location = if clear {
                    location && row.ip.is_some()
                } else {
                    new_location.is_some()
                };
                if !change_device && !change_location {
                    continue;
                }
                report.affected += 1;
                report.devices += usize::from(change_device);
                report.locations += usize::from(change_location);
                if apply {
                    changes.push(serde_json::json!({"id":row.id,"device":new_device,"location":new_location}));
                }
            }
            if !changes.is_empty() {
                sqlx::query(
                    "UPDATE comments c SET
                    user_agent=CASE WHEN $3 THEN NULL ELSE c.user_agent END,
                    ip=CASE WHEN $4 THEN NULL ELSE c.ip END,
                    device=CASE WHEN $3 THEN NULL ELSE coalesce(p.device,c.device) END,
                    location=CASE WHEN $4 THEN NULL ELSE coalesce(p.location,c.location) END
                    FROM jsonb_to_recordset($2::jsonb) AS p(id uuid,device jsonb,location jsonb)
                    WHERE c.site_id=$1 AND c.id=p.id",
                )
                .bind(self.id)
                .bind(Json(changes))
                .bind(clear && device)
                .bind(clear && location)
                .execute(&mut *tx)
                .await?;
            }
        }
        if apply {
            tx.commit().await?;
            report.committed = true;
        } else {
            tx.rollback().await?;
        }
        Ok(report)
    }
}
