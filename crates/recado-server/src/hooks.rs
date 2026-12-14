use crate::{
    App, Error, Result,
    auth::{User, secret},
};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::{get, put},
};
use recado_db::{
    jobs::Outcome,
    schema::{Job, Webhook},
};
use ring::hmac;
use serde::Deserialize;
use serde_json::{Value, json};
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct Destination {
    url: String,
    events: Vec<String>,
    #[serde(default)]
    sensitive: bool,
    enabled: bool,
}
const EVENTS: [&str; 9] = [
    "comment.created",
    "comment.published",
    "comment.pending",
    "comment.hidden",
    "comment.spam",
    "comment.updated",
    "comment.deleted",
    "comment.restored",
    "comment.purged",
];
impl Destination {
    async fn validate(self, app: &App, site: Uuid, id: Uuid) -> Result<Webhook> {
        if self.events.is_empty()
            || self.events.len() > EVENTS.len()
            || !self.events.iter().all(|e| EVENTS.contains(&e.as_str()))
        {
            return Err(Error::INVALID);
        }
        // Validate policy now, then resolve again and pin the actual request at dispatch.
        let _ = app
            .delivery
            .network
            .https(&self.url)
            .await
            .map_err(|_| Error::INVALID)?;
        Ok(Webhook {
            id,
            site_id: site,
            url: self.url,
            events: self.events,
            sensitive: self.sensitive,
            enabled: self.enabled,
            ciphertext: vec![],
        })
    }
}
pub fn routes() -> Router<App> {
    Router::new()
        .route("/sites/{site}/webhooks", get(list).post(add))
        .route("/sites/{site}/webhooks/{id}", put(update).delete(remove))
}
async fn list(State(app): State<App>, user: User, Path(site): Path<Uuid>) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let items=app.db.site(site).hooks().await?.into_iter().map(|hook|json!({"id":hook.id,"url":hook.url,"events":hook.events,"enabled":hook.enabled,"sensitive":hook.sensitive})).collect::<Vec<_>>();
    Ok(Json(
        json!({"items":items,"enabled":app.delivery.vault.configured()}),
    ))
}
async fn add(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(data): Json<Destination>,
) -> Result<(StatusCode, Json<Value>)> {
    user.owner(&app, site).await?;
    let id = Uuid::now_v7();
    let key = secret();
    let mut hook = data.validate(&app, site, id).await?;
    hook.ciphertext = app
        .delivery
        .vault
        .seal(site, &format!("hook:{id}"), &key)
        .ok_or(Error(StatusCode::SERVICE_UNAVAILABLE, "KEY_UNAVAILABLE"))?;
    app.db.site(site).add_hook(user.account.id, &hook).await?;
    Ok((StatusCode::CREATED, Json(json!({"id":id,"secret":key}))))
}
async fn update(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
    Json(data): Json<Destination>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    let hook = data.validate(&app, site, id).await?;
    app.db
        .site(site)
        .update_hook(user.account.id, &hook)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn remove(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    app.db.site(site).remove_hook(user.account.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn deliver(app: &App, j: &Job) -> sqlx::Result<Outcome> {
    let site = app.db.site(j.site_id);
    let Some(hook) = site.hook_for(j).await? else {
        return Ok(Outcome::Delivered);
    };
    let Some(secret) =
        app.delivery
            .vault
            .open::<String>(j.site_id, &format!("hook:{}", hook.id), hook.ciphertext)
    else {
        return Ok(Outcome::Permanent("KEY_UNAVAILABLE"));
    };
    let request = match app.delivery.network.https(&hook.url).await {
        Ok(req) => req,
        Err("DNS_FAILED") => return Ok(Outcome::Temporary("DNS_FAILED")),
        Err(code) => return Ok(Outcome::Permanent(code)),
    };
    let Some(payload) = site.hook_body(j).await? else {
        return Ok(Outcome::Delivered);
    };
    let body = payload.to_string();
    let timestamp = OffsetDateTime::now_utc().unix_timestamp().to_string();
    let key = hmac::Key::new(hmac::HMAC_SHA256, secret.as_bytes());
    let mut ctx = hmac::Context::with_key(&key);
    ctx.update(timestamp.as_bytes());
    ctx.update(b".");
    ctx.update(body.as_bytes());
    let signature = ctx
        .sign()
        .as_ref()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect::<String>();
    let result = request
        .header("Content-Type", "application/json")
        .header(
            "X-Recado-Event",
            payload["type"].as_str().unwrap_or_default(),
        )
        .header("X-Recado-Delivery", j.event_id.to_string())
        .header("X-Recado-Timestamp", timestamp)
        .header("X-Recado-Signature", format!("sha256={signature}"))
        .body(body)
        .send()
        .await;
    Ok(match result {
        Ok(r) if r.status().is_success() => Outcome::Delivered,
        Ok(r) if r.status().is_server_error() || r.status() == StatusCode::TOO_MANY_REQUESTS => {
            Outcome::Temporary("HTTP_UNAVAILABLE")
        }
        Ok(_) => Outcome::Permanent("HTTP_REJECTED"),
        Err(_) => Outcome::Temporary("HTTP_UNREACHABLE"),
    })
}
