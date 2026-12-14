use crate::{
    App, Error, Result,
    auth::User,
    outbound::{Network, Vault},
};
use axum::{
    Json, Router,
    extract::{Form, Path, State},
    http::{StatusCode, header},
    response::{Html, IntoResponse, Response},
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as TOKEN};
use lettre::{
    AsyncSmtpTransport, AsyncTransport, Message, Tokio1Executor,
    transport::smtp::{
        authentication::Credentials,
        client::{Certificate, Tls, TlsParameters},
    },
};
use recado_db::{
    jobs::{Email, Outcome},
    schema::{Job, Site},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::time::Duration;
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

pub struct Delivery {
    pub vault: Vault,
    pub network: Network,
    ca: Option<Certificate>,
    templates: std::collections::HashMap<&'static str, String>,
}
impl Delivery {
    pub fn from_env() -> anyhow::Result<Self> {
        let ca = std::env::var_os("RECADO_SMTP_CA")
            .map(std::fs::read)
            .transpose()?
            .map(|v| Certificate::from_pem(&v))
            .transpose()?;
        let mut templates = std::collections::HashMap::new();
        if let Some(dir) = std::env::var_os("RECADO_TEMPLATE_DIR") {
            for (kind, file) in [
                ("reply", "reply.txt"),
                ("pending", "pending-comment.txt"),
                ("published", "new-comment.txt"),
            ] {
                let path = std::path::Path::new(&dir).join(file);
                if path.try_exists()? {
                    let body = std::fs::read_to_string(path)?;
                    anyhow::ensure!(
                        body.len() <= 65536 && !body.trim().is_empty(),
                        "invalid {file}"
                    );
                    templates.insert(kind, body);
                }
            }
        }
        Ok(Self {
            templates,
            vault: Vault::from_env()?,
            network: Network::from_env()?,
            ca,
        })
    }
}

pub fn start(app: App) {
    let db = app.db.clone();
    tokio::spawn(async move {
        let mut timer = tokio::time::interval(Duration::from_secs(300));
        loop {
            timer.tick().await;
            if db.cleanup().await.is_err() {
                tracing::warn!("maintenance failed")
            }
        }
    });
    tokio::spawn(async move {
        loop {
            match app.db.claim().await {
                Ok(Some(job)) => {
                    let outcome =
                        match tokio::time::timeout(Duration::from_secs(35), dispatch(&app, &job))
                            .await
                        {
                            Ok(Ok(outcome)) => outcome,
                            Ok(Err(_)) => Outcome::Temporary("DATABASE_ERROR"),
                            Err(_) => Outcome::Temporary("TIMEOUT"),
                        };
                    if app.db.finish(&job, outcome).await.is_err() {
                        tracing::warn!("could not finalize delivery")
                    }
                }
                Ok(None) => tokio::time::sleep(Duration::from_millis(500)).await,
                Err(_) => {
                    tracing::warn!("could not claim delivery");
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    });
}

#[derive(Serialize, Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct Smtp {
    host: String,
    port: u16,
    from: String,
    username: Option<String>,
    password: Option<String>,
    starttls: bool,
}
impl Smtp {
    async fn transport(
        &self,
        d: &Delivery,
    ) -> std::result::Result<AsyncSmtpTransport<Tokio1Executor>, &'static str> {
        let addr = d.network.resolve(&self.host, self.port).await?;
        let mut tls = TlsParameters::builder(self.host.clone());
        if let Some(cert) = d.ca.clone() {
            tls = tls.add_root_certificate(cert);
        }
        let params = tls.build().map_err(|_| "TLS_CONFIG")?;
        let mode = if self.starttls {
            Tls::Required(params)
        } else {
            Tls::Wrapper(params)
        };
        // Use only a vetted numeric IP for connecting; SNI and certificate checks use the host.
        let mut builder =
            AsyncSmtpTransport::<Tokio1Executor>::builder_dangerous(addr.ip().to_string())
                .port(addr.port())
                .tls(mode)
                .timeout(Some(Duration::from_secs(10)));
        if let (Some(user), Some(password)) = (&self.username, &self.password) {
            builder = builder.credentials(Credentials::new(user.clone(), password.clone()));
        }
        Ok(builder.build())
    }
}
async fn dispatch(app: &App, job: &Job) -> sqlx::Result<Outcome> {
    if job.channel == "webhook" {
        return crate::hooks::deliver(app, job).await;
    }
    if job.channel != "email" {
        return Ok(Outcome::Permanent("UNSUPPORTED_CHANNEL"));
    }
    let db = app.db.site(job.site_id);
    let Some(encrypted) = db.secret("smtp").await? else {
        return Ok(Outcome::Delivered);
    };
    let Some(config) = app
        .delivery
        .vault
        .open::<Smtp>(job.site_id, "smtp", encrypted)
    else {
        return Ok(Outcome::Permanent("KEY_UNAVAILABLE"));
    };
    let transport = match config.transport(&app.delivery).await {
        Ok(transport) => transport,
        Err("DNS_FAILED") => return Ok(Outcome::Temporary("DNS_FAILED")),
        Err(code) => return Ok(Outcome::Permanent(code)),
    };
    let site = db.get().await?;
    if db.over_mail_quota(&job.target).await? {
        return Ok(Outcome::Temporary("RECIPIENT_LIMIT"));
    }
    let Some(email) = db.email_for(job).await? else {
        return Ok(Outcome::Delivered);
    };
    let Some(message) = message(app, &site, &config, &email) else {
        return Ok(Outcome::Permanent("INVALID_MESSAGE"));
    };
    Ok(match transport.send(message).await {
        Ok(_) => Outcome::Delivered,
        Err(error) if error.is_permanent() => Outcome::Permanent("SMTP_REJECTED"),
        Err(_) => Outcome::Temporary("SMTP_UNAVAILABLE"),
    })
}

fn message(app: &App, site: &Site, smtp: &Smtp, email: &Email) -> Option<Message> {
    let title = match email.kind.as_str() {
        "reply" => "你的评论收到了回复",
        "pending" => "有新的待审核评论",
        _ => "有新的评论",
    };
    let summary = |raw: &str| raw.chars().take(400).collect::<String>();
    let mut body = format!(
        "{} · {}\n\n{}：\n{}",
        site.name,
        title,
        email.name,
        summary(&email.content)
    );
    if let Some(original) = &email.original {
        body.push_str(&format!("\n\n你的原评论：\n{}", summary(original)));
    }
    if let Some(template) = app.delivery.templates.get(email.kind.as_str()) {
        // Single pass: visitor-supplied placeholders must not be expanded again.
        let tokens = regex::Regex::new(r"\{\{(site|title|author|content|original)\}\}").ok()?;
        body = tokens
            .replace_all(template, |c: &regex::Captures<'_>| match &c[1] {
                "site" => site.name.clone(),
                "title" => title.into(),
                "author" => email.name.clone(),
                "content" => summary(&email.content),
                _ => summary(email.original.as_deref().unwrap_or_default()),
            })
            .into_owned();
    }
    if let Some(url) = email.url.as_deref().and_then(recado_core::http_url)
        && site.settings.allows(&url.origin().ascii_serialization())
    {
        body.push_str(&format!("\n\n查看原文：{url}"));
    }
    if let Some(id) = email.parent_id {
        let payload = OptOut {
            comment: id,
            email: email.recipient.clone(),
        };
        let token = TOKEN.encode(app.delivery.vault.seal(site.id, "unsubscribe", &payload)?);
        body.push_str(&format!(
            "\n\n不再接收回复：\n{}/unsubscribe/{}/{token}",
            app.auth.origin, site.id
        ));
    } else {
        body.push_str(&format!(
            "\n\n管理通知偏好：\n{}/sites/{}/settings",
            app.auth.origin, site.id
        ));
    }
    Message::builder()
        .from(smtp.from.parse().ok()?)
        .to(email.recipient.parse().ok()?)
        .subject(format!(
            "[{}] {title}",
            site.name.replace(['\n', '\r'], " ")
        ))
        .body(body)
        .ok()
}

pub fn routes() -> Router<App> {
    Router::new()
        .route(
            "/sites/{site}/smtp",
            get(smtp).put(set_smtp).delete(disable),
        )
        .route("/sites/{site}/failures", get(failures))
        .route("/sites/{site}/failures/{id}/retry", post(retry))
}
async fn smtp(State(app): State<App>, user: User, Path(site): Path<Uuid>) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let enabled = app.delivery.vault.configured();
    let Some(bytes) = app.db.site(site).secret("smtp").await? else {
        return Ok(Json(
            json!({"enabled":enabled,"configured":false,"unreadable":false}),
        ));
    };
    let Some(cfg) = app.delivery.vault.open::<Smtp>(site, "smtp", bytes) else {
        return Ok(Json(
            json!({"enabled":enabled,"configured":true,"unreadable":true}),
        ));
    };
    Ok(Json(
        json!({"enabled":enabled,"configured":true,"unreadable":false,"host":cfg.host,"port":cfg.port,"from":cfg.from,"starttls":cfg.starttls,"username":cfg.username}),
    ))
}
async fn set_smtp(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(cfg): Json<Smtp>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    if !app.delivery.vault.configured() {
        return Err(Error(StatusCode::SERVICE_UNAVAILABLE, "KEY_UNAVAILABLE"));
    }
    if cfg.host.len() > 253
        || !recado_core::valid_email(&cfg.from)
        || cfg.from.parse::<lettre::Address>().is_err()
        || cfg.username.is_some() != cfg.password.is_some()
    {
        return Err(Error::INVALID);
    }
    cfg.transport(&app.delivery)
        .await
        .map_err(|_| Error::INVALID)?;
    let bytes = app
        .delivery
        .vault
        .seal(site, "smtp", &cfg)
        .ok_or(Error::INTERNAL)?;
    app.db
        .site(site)
        .put_secret(user.account.id, "smtp", &bytes)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn disable(State(app): State<App>, user: User, Path(site): Path<Uuid>) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    app.db
        .site(site)
        .remove_secret(user.account.id, "smtp")
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn failures(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let items=app.db.site(site).failures().await?.into_iter().map(|j|json!({"id":j.id,"channel":j.channel,"attempts":j.attempts,"error":j.last_error,"finishedAt":j.finished_at.and_then(|t|t.format(&Rfc3339).ok())})).collect::<Vec<_>>();
    Ok(Json(json!({"items":items})))
}
async fn retry(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    app.db
        .site(site)
        .retry(user.account.id, id)
        .await?
        .then_some(StatusCode::NO_CONTENT)
        .ok_or(Error::NOT_FOUND)
}

#[derive(Serialize, Deserialize)]
struct OptOut {
    comment: Uuid,
    email: String,
}
#[derive(Deserialize)]
struct Choice {
    scope: String,
}
pub fn unsubscribe_routes() -> Router<App> {
    Router::new().route(
        "/unsubscribe/{site}/{token}",
        get(confirm).post(unsubscribe),
    )
}
fn decode(app: &App, site: Uuid, token: &str) -> Result<OptOut> {
    TOKEN
        .decode(token)
        .ok()
        .and_then(|v| app.delivery.vault.open(site, "unsubscribe", v))
        .ok_or(Error(StatusCode::BAD_REQUEST, "INVALID_LINK"))
}
fn page(body: &str) -> Response {
    ([(header::CACHE_CONTROL,"no-store"),(header::REFERRER_POLICY,"no-referrer"),(header::CONTENT_SECURITY_POLICY,"default-src 'none'; form-action 'self'; frame-ancestors 'none'; style-src 'unsafe-inline'")],Html(format!(r#"<!doctype html><html lang="zh-CN"><meta charset="utf-8"><meta name="viewport" content="width=device-width, initial-scale=1"><title>Recado · 邮件退订</title><style>body{{max-width:30rem;margin:12vh auto;padding:24px;font:16px/1.7 sans-serif;color:#172923}}button{{display:block;padding:12px;margin:12px 0;color:white;background:#116446;border:0;border-radius:8px;font:inherit;cursor:pointer}}</style><main>{body}</main></html>"#))).into_response()
}
async fn confirm(
    State(app): State<App>,
    Path((site, token)): Path<(Uuid, String)>,
) -> Result<Response> {
    decode(&app, site, &token)?;
    Ok(page(
        r#"<h1>退订回复邮件</h1><p>选择不再接收的回复范围。其他站点的邮件不受影响。</p><form method="post"><button name="scope" value="site">退订此站点的全部回复</button><button name="scope" value="comment">仅退订这条评论的回复</button></form>"#,
    ))
}
async fn unsubscribe(
    State(app): State<App>,
    Path((site, token)): Path<(Uuid, String)>,
    Form(choice): Form<Choice>,
) -> Result<Response> {
    let data = decode(&app, site, &token)?;
    let id = match choice.scope.as_str() {
        "site" => None,
        "comment" => Some(data.comment),
        _ => return Err(Error::INVALID),
    };
    app.db.site(site).unsubscribe(&data.email, id).await?;
    Ok(page(
        "<h1>已退订</h1><p>已停止发送所选范围的回复邮件，可以关闭此页面。</p>",
    ))
}
