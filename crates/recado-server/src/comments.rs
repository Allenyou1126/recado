pub(crate) mod manage;
pub(crate) mod submit;
use crate::{
    App, Error, Result,
    traffic::{self, Visitor},
};
use axum::{
    Extension, Json, Router,
    extract::{DefaultBodyLimit, Path, Query, State},
    middleware,
    routing::{get, post},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as B64};
pub use manage::admin_routes;
use recado_core::Settings;
use recado_db::{
    Role,
    comments::{Discussion, Feed, Page},
    schema::Comment,
};
use recado_markdown::Format;
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use time::{OffsetDateTime, format_description::well_known::Rfc3339};
use uuid::Uuid;

pub fn public_routes(app: App) -> Router<App> {
    Router::new()
        .route("/sites/{site}/comments", get(list).post(submit::create))
        .route("/sites/{site}/comments/latest", get(latest))
        .route("/sites/{site}/comments/count", post(count))
        .route("/sites/{site}/comments/{id}", get(detail))
        .route("/sites/{site}/comments/{id}/replies", get(replies))
        .layer(DefaultBodyLimit::max(128 * 1024))
        .route_layer(middleware::from_fn_with_state(app, traffic::check))
}

fn date(t: OffsetDateTime) -> String {
    t.format(&Rfc3339)
        .expect("database timestamp must fit RFC3339")
}
fn valid_key(key: &str) -> bool {
    !key.trim().is_empty() && key.len() <= 512 && !key.contains('\0')
}
#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "lowercase")]
enum Sort {
    Newest,
    Oldest,
}
#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Options {
    page_id: Option<String>,
    format: Format,
    limit: Option<u16>,
    cursor: Option<String>,
    sort: Option<Sort>,
    reply_limit: Option<u16>,
    reply_sort: Option<Sort>,
    include_replies: Option<bool>,
}
fn page(limit: u16, oldest: bool, cursor: Option<&str>) -> Result<Page> {
    if !(1..=100).contains(&limit) {
        return Err(Error::INVALID);
    }
    let after = if let Some(cursor) = cursor {
        let raw = B64.decode(cursor).map_err(|_| Error::INVALID)?;
        if raw.len() != 24 {
            return Err(Error::INVALID);
        }
        let us = i64::from_be_bytes(raw[0..8].try_into().unwrap());
        let time = OffsetDateTime::from_unix_timestamp_nanos(i128::from(us) * 1000)
            .map_err(|_| Error::INVALID)?;
        Some((time, Uuid::from_slice(&raw[8..]).unwrap()))
    } else {
        None
    };
    Ok(Page {
        limit: limit.into(),
        oldest,
        after,
    })
}
impl Options {
    fn page(&self, default: Sort) -> Result<Page> {
        page(
            self.limit.unwrap_or(20),
            self.sort.unwrap_or(default) == Sort::Oldest,
            self.cursor.as_deref(),
        )
    }
}
fn next_cursor<T>(
    rows: &mut Vec<T>,
    page: &Page,
    comment: impl Fn(&T) -> &Comment,
) -> Option<String> {
    if rows.len() <= page.limit as usize {
        return None;
    }
    rows.truncate(page.limit as usize);
    let c = comment(rows.last()?);
    let us = (c.created_at.unix_timestamp_nanos() / 1000) as i64;
    Some(B64.encode([us.to_be_bytes().as_slice(), c.id.as_bytes()].concat()))
}

/// This is deliberately an allowlist. Never serialize an entire database row.
fn public(app: &App, settings: &Settings, row: Discussion, format: Format) -> Result<Value> {
    let c = row.comment;
    if c.deleted_at.is_some() {
        return Ok(json!({"id":c.id,"pageId":c.page_id,"deleted":true}));
    }
    let avatar = c.normalized_email.as_ref().map(|e| {
        format!(
            "{}/{:x}",
            settings.avatar_base.trim_end_matches('/'),
            Sha256::digest(e.as_bytes())
        )
    });
    let label = row.member_label.as_deref().or(match row.member_role {
        Some(Role::Owner) => Some(&settings.owner_label),
        Some(Role::Moderator) => Some(&settings.moderator_label),
        None => None,
    });
    let content = app
        .renderer
        .render(c.content.as_deref().ok_or(Error::INTERNAL)?, format)
        .map_err(|_| Error::INVALID)?;
    let mut data = json!({"id":c.id,"pageId":c.page_id,"url":c.url,"rootId":c.root_id,"replyToId":c.reply_to_id,
        "replyToUnavailable":row.target_unavailable,"deleted":false,"createdAt":date(c.created_at),"editedAt":c.edited_at.map(date),
        "author":{"name":c.author_name,"label":label,"website":c.website,"avatar":avatar},"content":content});
    if settings.public_device
        && let Some(device) = c.device
    {
        data["device"] = json!(device.public());
    }
    if settings.public_location
        && let Some(location) = c.location.and_then(|l| l.public())
    {
        data["location"] = Value::String(location);
    }
    Ok(data)
}

fn collection(
    app: &App,
    v: &Visitor,
    mut rows: Vec<Discussion>,
    p: &Page,
    format: Format,
) -> Result<Value> {
    let cursor = next_cursor(&mut rows, p, |r| &r.comment);
    let items = rows
        .into_iter()
        .map(|r| public(app, &v.settings, r, format))
        .collect::<Result<Vec<_>>>()?;
    Ok(json!({"items":items,"nextCursor":cursor}))
}
async fn list(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Query(q): Query<Options>,
) -> Result<Json<Value>> {
    let key = q
        .page_id
        .as_deref()
        .filter(|k| valid_key(k))
        .ok_or(Error::INVALID)?;
    let roots = q.page(Sort::Newest)?;
    let limit = q.reply_limit.unwrap_or(5);
    if limit > 20 {
        return Err(Error::INVALID);
    }
    let db = app.db.site(v.site);
    let mut rows = db.feed(Feed::Roots(key), &roots).await?;
    let cursor = next_cursor(&mut rows, &roots, |r| &r.comment);
    let sub = Page {
        limit: limit.into(),
        oldest: q.reply_sort.unwrap_or(Sort::Oldest) == Sort::Oldest,
        after: None,
    };
    let ids = rows.iter().map(|r| r.comment.id).collect::<Vec<_>>();
    let mut previews = if limit > 0 && !ids.is_empty() {
        db.previews(&ids, &sub).await?
    } else {
        Default::default()
    };
    let mut items = Vec::with_capacity(rows.len());
    let mut budget = 8 * 1024 * 1024usize;
    for row in rows {
        let id = row.comment.id;
        let mut item = public(&app, &v.settings, row, q.format)?;
        if limit > 0 {
            item["replies"] = collection(
                &app,
                &v,
                previews.remove(&id).unwrap_or_default(),
                &sub,
                q.format,
            )?;
        }
        budget = budget.checked_sub(item.to_string().len()).ok_or(Error(
            axum::http::StatusCode::UNPROCESSABLE_ENTITY,
            "REDUCE_PAGE_SIZE",
        ))?;
        items.push(item);
    }
    Ok(Json(json!({"items":items,"nextCursor":cursor})))
}
async fn latest(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Query(q): Query<Options>,
) -> Result<Json<Value>> {
    let page = q.page(Sort::Newest)?;
    let rows = app
        .db
        .site(v.site)
        .feed(
            Feed::Latest {
                include_replies: q.include_replies.unwrap_or(true),
            },
            &page,
        )
        .await?;
    Ok(Json(collection(&app, &v, rows, &page, q.format)?))
}
async fn replies(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Options>,
) -> Result<Json<Value>> {
    let db = app.db.site(v.site);
    if db.discussion(id).await?.comment.root_id.is_some() {
        return Err(Error::NOT_FOUND);
    }
    let page = q.page(Sort::Oldest)?;
    let rows = db.feed(Feed::Replies(id), &page).await?;
    Ok(Json(collection(&app, &v, rows, &page, q.format)?))
}
async fn detail(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Path((_, id)): Path<(Uuid, Uuid)>,
    Query(q): Query<Options>,
) -> Result<Json<Value>> {
    Ok(Json(public(
        &app,
        &v.settings,
        app.db.site(v.site).discussion(id).await?,
        q.format,
    )?))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub(crate) struct Batch {
    page_ids: Vec<String>,
}
async fn count(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Json(body): Json<Batch>,
) -> Result<Json<Value>> {
    if body.page_ids.len() > 100 || !body.page_ids.iter().all(|k| valid_key(k)) {
        return Err(Error::INVALID);
    }
    Ok(Json(
        json!({"items":app.db.site(v.site).counts(&body.page_ids).await?}),
    ))
}
