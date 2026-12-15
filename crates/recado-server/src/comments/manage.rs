use super::{
    date, next_cursor, page,
    submit::{self, Author},
};
use crate::{App, Error, Result, auth::User};
use axum::{
    Json, Router,
    extract::{Path, Query, State},
    http::StatusCode,
    routing::{delete, get, patch},
};
use recado_db::{
    Role, Status,
    comments::{Change, Edit, Filter},
    schema::Rule,
};
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

pub fn admin_routes() -> Router<App> {
    Router::new()
        .route("/sites/{site}/comments", get(search))
        .route("/sites/{site}/comments/{id}", patch(modify).delete(remove))
        .route("/sites/{site}/rules", get(rules).post(add_rule))
        .route("/sites/{site}/rules/{id}", delete(delete_rule))
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    q: Option<String>,
    page_id: Option<String>,
    status: Option<Status>,
    deleted: Option<bool>,
    limit: Option<u16>,
    cursor: Option<String>,
}
async fn search(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Query(q): Query<Search>,
) -> Result<Json<Value>> {
    user.member(&app, site).await?;
    let f = Filter {
        q: q.q,
        page_id: q.page_id,
        status: q.status,
        deleted: q.deleted.unwrap_or(false),
        page: page(q.limit.unwrap_or(25), false, q.cursor.as_deref())?,
    };
    let mut rows = app.db.site(site).search(&f).await?;
    let counts = if let Some(key) = &f.page_id {
        app.db
            .site(site)
            .counts(std::slice::from_ref(key))
            .await?
            .pop()
    } else {
        None
    };
    let cursor = next_cursor(&mut rows, &f.page, |c| c);
    let items=rows.into_iter().map(|c|json!({
    "id":c.id,"pageId":c.page_id,"url":c.url,"rootId":c.root_id,"replyToId":c.reply_to_id,
    "status":c.status,"createdAt":date(c.created_at),"editedAt":c.edited_at.map(date),"deletedAt":c.deleted_at.map(date),
    "ip":c.ip.map(|i|i.addr()),"userAgent":c.user_agent,"notifyOnReply":c.notify_on_reply,
    "device":c.device,"location":c.location,
    "author":{"name":c.author_name,"email":c.email,"website":c.website},"content":c.content
 })).collect::<Vec<_>>();
    Ok(Json(
        json!({"items":items,"nextCursor":cursor,"pageCounts":counts}),
    ))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(rename_all = "lowercase")]
pub(crate) enum Action {
    Restore,
    Purge,
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(untagged, deny_unknown_fields)]
pub(crate) enum Modification {
    Moderate { status: Status },
    Action { action: Action },
    Edit { content: String, author: Author },
}
async fn modify(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<Modification>,
) -> Result<StatusCode> {
    let role = user.member(&app, site).await?;
    let change = match body {
        Modification::Moderate { status } => Change::Moderate(status),
        Modification::Action {
            action: Action::Restore,
        } => Change::Restore,
        Modification::Action {
            action: Action::Purge,
        } => {
            if role != Role::Owner {
                return Err(Error::DENIED);
            }
            Change::Purge
        }
        Modification::Edit { content, author } => {
            let author = author.checked(false)?;
            submit::check_content(&app, &content)?;
            Change::Edit(Edit {
                content,
                name: author.name,
                email: author.email,
                website: author.website,
            })
        }
    };
    app.db
        .site(site)
        .change(user.account.id, id, change)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}
async fn remove(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.member(&app, site).await?;
    app.db
        .site(site)
        .change(user.account.id, id, Change::Delete)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn rule(r: Rule) -> Value {
    json!({"id":r.id,"kind":r.kind,"pattern":r.pattern,"action":r.action})
}
async fn rules(State(app): State<App>, user: User, Path(site): Path<Uuid>) -> Result<Json<Value>> {
    user.member(&app, site).await?;
    let items = app
        .db
        .site(site)
        .rules()
        .await?
        .into_iter()
        .map(rule)
        .collect::<Vec<_>>();
    Ok(Json(json!({"items":items})))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct NewRule {
    kind: String,
    pattern: String,
    action: String,
}
async fn add_rule(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(r): Json<NewRule>,
) -> Result<(StatusCode, Json<Value>)> {
    let role = user.member(&app, site).await?;
    let p = r.pattern.trim();
    if p.is_empty()
        || p.len() > 512
        || p.contains('\0')
        || !matches!(r.action.as_str(), "reject" | "review")
    {
        return Err(Error::INVALID);
    }
    let pattern = match r.kind.as_str() {
        "ip" if r.action == "reject" => p
            .parse::<ipnet::IpNet>()
            .or_else(|_| p.parse::<std::net::IpAddr>().map(ipnet::IpNet::from))
            .map_err(|_| Error::INVALID)?
            .to_string(),
        "email" if r.action == "reject" && recado_core::valid_email(p) => {
            recado_core::normalized_email(p)
        }
        "keyword" | "regex" => {
            if role != Role::Owner {
                return Err(Error::DENIED);
            }
            if r.kind == "regex" {
                submit::compile(p)?;
            }
            p.to_owned()
        }
        _ => return Err(Error::INVALID),
    };
    let saved = app
        .db
        .site(site)
        .add_rule(user.account.id, &r.kind, &pattern, &r.action)
        .await?;
    Ok((StatusCode::CREATED, Json(rule(saved))))
}
async fn delete_rule(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.member(&app, site).await?;
    app.db
        .site(site)
        .delete_rule(id, user.account.id)
        .await?
        .then_some(StatusCode::NO_CONTENT)
        .ok_or(Error::NOT_FOUND)
}
