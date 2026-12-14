use crate::{App, Error, Result, auth::User};
use axum::{
    Json, Router,
    extract::{Path, State},
    http::StatusCode,
    routing::get,
};
use recado_db::{Status, comments::Draft};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Protection {
    turnstile_secret: Option<String>,
    akismet_key: Option<String>,
    blog: Option<String>,
}
const UNAVAILABLE: Error = Error(StatusCode::SERVICE_UNAVAILABLE, "VERIFICATION_UNAVAILABLE");
const REJECTED: Error = Error(StatusCode::FORBIDDEN, "CHALLENGE_FAILED");
const PURPOSE: &str = "anti-spam";

pub fn routes() -> Router<App> {
    Router::new().route(
        "/sites/{site}/anti-spam",
        get(current).put(configure).delete(disable),
    )
}
async fn load(app: &App, site: Uuid) -> Result<Option<Protection>> {
    app.db
        .site(site)
        .secret(PURPOSE)
        .await?
        .map(|v| app.delivery.vault.open(site, PURPOSE, v).ok_or(UNAVAILABLE))
        .transpose()
}
async fn current(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let secret = app.db.site(site).secret(PURPOSE).await?;
    let configured = secret.is_some();
    let config =
        secret.and_then(|bytes| app.delivery.vault.open::<Protection>(site, PURPOSE, bytes));
    Ok(Json(
        json!({"enabled":app.delivery.vault.configured(),"unreadable":configured&&config.is_none(),"turnstile":config.as_ref().is_some_and(|c|c.turnstile_secret.is_some()),"akismet":config.as_ref().is_some_and(|c|c.akismet_key.is_some()),"blog":config.and_then(|c|c.blog)}),
    ))
}
async fn configure(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(c): Json<Protection>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    if c.turnstile_secret.is_none() && c.akismet_key.is_none()
        || [&c.turnstile_secret, &c.akismet_key]
            .into_iter()
            .flatten()
            .any(|s| s.trim().is_empty() || s.len() > 2048)
        || c.akismet_key.is_some() && c.blog.as_deref().and_then(recado_core::http_url).is_none()
    {
        return Err(Error::INVALID);
    }
    let ciphertext = app
        .delivery
        .vault
        .seal(site, PURPOSE, &c)
        .ok_or(Error(StatusCode::SERVICE_UNAVAILABLE, "KEY_UNAVAILABLE"))?;
    app.db
        .site(site)
        .put_secret(user.account.id, PURPOSE, &ciphertext)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn disable(State(app): State<App>, user: User, Path(site): Path<Uuid>) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    app.db
        .site(site)
        .remove_secret(user.account.id, PURPOSE)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// Only the operator can override the vendor endpoints. Site secrets can never
// select the destination. Keep upstream errors and responses out of logs.
async fn check(app: &App, env: &str, default: &str, form: &[(&str, &str)]) -> Option<Vec<u8>> {
    let url = std::env::var(env).unwrap_or_else(|_| default.into());
    let mut response = app
        .delivery
        .network
        .https(&url)
        .await
        .ok()?
        .form(form)
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let mut bytes = vec![];
    while let Some(chunk) = response.chunk().await.ok()? {
        if bytes.len() + chunk.len() > 16384 {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    Some(bytes)
}

pub async fn screen(
    app: &App,
    site: Uuid,
    draft: &Draft,
    token: Option<&str>,
) -> Result<Option<Status>> {
    let Some(cfg) = load(app, site).await? else {
        return Ok(None);
    };
    let ip = draft.ip.to_string();
    if let Some(key) = cfg.turnstile_secret {
        let token = token
            .filter(|s| !s.is_empty() && s.len() <= 2048)
            .ok_or(REJECTED)?;
        let bytes = check(
            app,
            "RECADO_TURNSTILE_ENDPOINT",
            "https://challenges.cloudflare.com/turnstile/v0/siteverify",
            &[("secret", &key), ("response", token), ("remoteip", &ip)],
        )
        .await
        .ok_or(UNAVAILABLE)?;
        let data: Value = serde_json::from_slice(&bytes).map_err(|_| UNAVAILABLE)?;
        match data["success"].as_bool() {
            Some(true) => (),
            Some(false) => return Err(REJECTED),
            None => return Err(UNAVAILABLE),
        }
    }
    if let (Some(key), Some(blog)) = (cfg.akismet_key, cfg.blog) {
        let response = check(
            app,
            "RECADO_AKISMET_ENDPOINT",
            "https://rest.akismet.com/1.1/comment-check",
            &[
                ("api_key", &key),
                ("blog", &blog),
                ("user_ip", &ip),
                (
                    "user_agent",
                    draft.user_agent.as_deref().unwrap_or_default(),
                ),
                (
                    "comment_type",
                    if draft.reply_to_id.is_some() {
                        "reply"
                    } else {
                        "comment"
                    },
                ),
                ("comment_author", &draft.name),
                ("comment_content", &draft.content),
            ],
        )
        .await;
        return Ok(match response.as_deref().map(<[u8]>::trim_ascii) {
            Some(b"true") => Some(Status::Spam),
            Some(b"false") => None,
            _ => Some(Status::Pending),
        });
    }
    Ok(None)
}
