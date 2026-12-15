use crate::{
    App, Error, Result,
    auth::{User, digest, secret},
};
use axum::{
    Router,
    extract::{Json, Path, State},
    http::StatusCode,
    routing::{delete, get, patch, post, put},
};
use recado_core::Settings;
use recado_db::{Role, schema::Site};
use serde::Deserialize;
use serde_json::{Value, json};
use time::format_description::well_known::Rfc3339;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/me/emails", get(emails).post(bind))
        .route("/me/emails/{id}", delete(unbind))
        .route("/sites", get(list).post(create))
        .route("/sites/{site}", get(details).put(update).delete(remove))
        .route("/sites/{site}/privacy", post(privacy))
        .route("/sites/{site}/members", get(members))
        .route("/sites/{site}/members/{user}", patch(label).delete(kick))
        .route("/sites/{site}/notifications", put(preferences))
        .route("/sites/{site}/transfer", post(transfer))
        .route("/sites/{site}/invites", get(invites).post(invite))
        .route("/sites/{site}/invites/{id}", delete(revoke))
        .route("/invites/accept", post(accept))
}

async fn privacy(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(request): Json<recado_db::privacy::PrivacyRequest>,
) -> Result<Json<recado_db::privacy::PrivacyReport>> {
    use recado_db::privacy::PrivacyError;
    app.db
        .site(site)
        .privacy(user.account.id, request)
        .await
        .map(Json)
        .map_err(|e| match e {
            PrivacyError::Forbidden => Error::DENIED,
            PrivacyError::Invalid => Error::INVALID,
            PrivacyError::Stale => Error(StatusCode::CONFLICT, "STALE_PRIVACY_PREVIEW"),
            PrivacyError::Database(err) => err.into(),
        })
}

impl User {
    pub async fn member(&self, app: &App, site: Uuid) -> Result<Role> {
        app.db
            .site(site)
            .role(self.account.id)
            .await?
            .ok_or(Error::DENIED)
    }
    pub async fn owner(&self, app: &App, site: Uuid) -> Result<()> {
        if self.member(app, site).await? != Role::Owner {
            return Err(Error::DENIED);
        }
        Ok(())
    }
}
fn changed(ok: bool) -> Result<StatusCode> {
    ok.then_some(StatusCode::NO_CONTENT).ok_or(Error::NOT_FOUND)
}
fn site_dto(site: Site, role: Role) -> Json<Value> {
    Json(json!({"id":site.id,"name":site.name,"role":role,"settings":site.settings.0}))
}
async fn emails(State(app): State<App>, user: User) -> Result<Json<Value>> {
    let items = app
        .db
        .emails(user.account.id)
        .await?
        .into_iter()
        .map(|e| json!({"id":e.id,"email":e.email}))
        .collect::<Vec<_>>();
    Ok(Json(json!({"items":items})))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Email {
    email: String,
}
async fn bind(
    State(app): State<App>,
    user: User,
    Json(body): Json<Email>,
) -> Result<(StatusCode, Json<Value>)> {
    let email = body.email.trim();
    if !recado_core::valid_email(email) {
        return Err(Error::INVALID);
    }
    let row = app.db.bind_email(user.account.id, email).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"id":row.id,"email":row.email})),
    ))
}
async fn unbind(State(app): State<App>, user: User, Path(id): Path<Uuid>) -> Result<StatusCode> {
    changed(app.db.unbind(user.account.id, id).await?)
}
async fn list(State(app): State<App>, user: User) -> Result<Json<Value>> {
    let rows = app
        .db
        .sites(user.account.id)
        .await?
        .into_iter()
        .map(|s| json!({"id":s.id,"name":s.name,"role":s.role}))
        .collect::<Vec<_>>();
    Ok(Json(json!({"items":rows})))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct NewSite {
    name: String,
}
async fn create(
    State(app): State<App>,
    user: User,
    Json(body): Json<NewSite>,
) -> Result<(StatusCode, Json<Value>)> {
    if !user.account.can_create {
        return Err(Error::DENIED);
    }
    let site = app.db.create_site(user.account.id, &body.name).await?;
    Ok((StatusCode::CREATED, site_dto(site, Role::Owner)))
}
async fn details(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<Json<Value>> {
    let role = user.member(&app, site).await?;
    Ok(site_dto(app.db.site(site).get().await?, role))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Configuration {
    name: String,
    // Keep omitted flags distinguishable from explicitly submitted defaults.
    #[cfg_attr(feature = "openapi", schemars(with = "Settings"))]
    settings: Value,
}
async fn update(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(body): Json<Configuration>,
) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let settings: Settings =
        serde_json::from_value(body.settings.clone()).map_err(|_| Error::INVALID)?;
    if !body.settings.is_object() || !settings.valid() {
        return Err(Error::INVALID);
    }
    Ok(site_dto(
        app.db
            .site(site)
            .configure(user.account.id, body.name.trim(), &body.settings)
            .await?,
        Role::Owner,
    ))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Confirmation {
    confirmation: String,
}
async fn remove(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(body): Json<Confirmation>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    app.db
        .site(site)
        .delete(user.account.id, &body.confirmation)
        .await?
        .then_some(StatusCode::NO_CONTENT)
        .ok_or(Error::INVALID)
}
async fn members(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<Json<Value>> {
    user.member(&app, site).await?;
    let items = app
        .db
        .site(site)
        .members()
        .await?
        .into_iter()
        .map(|m| {
            let mut member = json!({"id":m.user_id,"name":m.name,"role":m.role,"label":m.label});
            if m.user_id == user.account.id {
                member["notifications"] = json!({"enabled":m.notify,"emailId":m.email_id})
            }
            member
        })
        .collect::<Vec<_>>();
    Ok(Json(json!({"items":items})))
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Label {
    label: Option<String>,
}
async fn label(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
    Json(body): Json<Label>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    changed(
        app.db
            .site(site)
            .update_label(user.account.id, id, body.label.as_deref())
            .await?,
    )
}
async fn kick(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    changed(app.db.site(site).remove_member(user.account.id, id).await?)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Preferences {
    enabled: bool,
    email_id: Option<Uuid>,
}
async fn preferences(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(body): Json<Preferences>,
) -> Result<StatusCode> {
    user.member(&app, site).await?;
    if body.enabled && body.email_id.is_none() {
        return Err(Error::INVALID);
    }
    changed(
        app.db
            .site(site)
            .preferences(user.account.id, body.enabled, body.email_id)
            .await?,
    )
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Transfer {
    user_id: Uuid,
}
async fn transfer(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(body): Json<Transfer>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    changed(
        app.db
            .site(site)
            .transfer(user.account.id, body.user_id)
            .await?,
    )
}
async fn invite(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<(StatusCode, Json<Value>)> {
    user.owner(&app, site).await?;
    let token = secret();
    let i = app
        .db
        .site(site)
        .invite(user.account.id, &digest(&token))
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({"id":i.id,"expiresAt":i.expires_at.format(&Rfc3339).unwrap(),"token":token})),
    ))
}
async fn invites(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
) -> Result<Json<Value>> {
    user.owner(&app, site).await?;
    let rows = app
        .db
        .site(site)
        .invites()
        .await?
        .into_iter()
        .map(|i| json!({"id":i.id,"expiresAt":i.expires_at.format(&Rfc3339).unwrap()}))
        .collect::<Vec<_>>();
    Ok(Json(json!({"items":rows})))
}
async fn revoke(
    State(app): State<App>,
    user: User,
    Path((site, id)): Path<(Uuid, Uuid)>,
) -> Result<StatusCode> {
    user.owner(&app, site).await?;
    changed(app.db.site(site).revoke(user.account.id, id).await?)
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
pub(crate) struct Accept {
    token: String,
}
async fn accept(
    State(app): State<App>,
    user: User,
    Json(body): Json<Accept>,
) -> Result<Json<Value>> {
    let site = app
        .db
        .accept(user.account.id, &digest(&body.token))
        .await?
        .ok_or(Error::NOT_FOUND)?;
    Ok(Json(json!({"siteId":site})))
}
