use crate::{App, Error, Result, auth::User};
use axum::{
    Json, Router,
    extract::{DefaultBodyLimit, Path, State},
    http::{StatusCode, header},
    response::IntoResponse,
    routing::post,
};
use recado_db::exchange::{Document, Failure, Options, Report};
use serde::Deserialize;
use uuid::Uuid;

pub fn routes() -> Router<App> {
    Router::new()
        .route("/sites/{site}/export", post(export))
        .route(
            "/sites/{site}/import",
            post(import).layer(DefaultBodyLimit::max(16 * 1024 * 1024)),
        )
}

impl From<Failure> for Error {
    fn from(value: Failure) -> Self {
        match value {
            Failure::Forbidden => Error::DENIED,
            Failure::Database(e) => e.into(),
            Failure::Json(_) => Error::INTERNAL,
            Failure::Format | Failure::Configuration | Failure::Unsubscription => {
                Error(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_EXCHANGE")
            }
        }
    }
}

async fn export(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(options): Json<Options>,
) -> Result<impl IntoResponse> {
    user.owner(&app, site).await?;
    let doc = app
        .db
        .site(site)
        .export(Some(user.account.id), options)
        .await?;
    Ok((
        [(
            header::CONTENT_DISPOSITION,
            format!("attachment; filename=\"recado-{site}.json\""),
        )],
        Json(doc),
    ))
}

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct ImportRequest {
    document: Document,
    options: Option<Options>,
    confirm_site_id: Option<Uuid>,
}
async fn import(
    State(app): State<App>,
    user: User,
    Path(site): Path<Uuid>,
    Json(input): Json<ImportRequest>,
) -> Result<Json<Report>> {
    user.owner(&app, site).await?;
    if input.confirm_site_id.is_some_and(|id| id != site) {
        return Err(Error::INVALID);
    }
    let mut options = input.options.unwrap_or_default();
    options.dry_run |= input.confirm_site_id.is_none();
    let report = app
        .db
        .site(site)
        .import(Some(user.account.id), input.document, options)
        .await?;
    Ok(Json(report))
}
