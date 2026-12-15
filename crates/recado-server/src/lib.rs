//! Recado application router and runtime configuration.
mod admin;
mod antispam;
mod auth;
mod comments;
#[cfg(feature = "openapi")]
pub mod contract;
mod delivery;
mod exchange;
mod hooks;
mod outbound;
mod problem;
mod spa;
mod traffic;
use axum::{
    Router,
    http::{HeaderValue, header},
    routing::get,
};
use problem::{Error, Result};
use recado_db::Database;
use sqlx::postgres::PgPoolOptions;
use std::sync::Arc;

#[derive(Clone)]
struct App {
    db: Database,
    auth: Arc<auth::Oidc>,
    renderer: Arc<recado_markdown::Renderer>,
    traffic: Arc<traffic::Traffic>,
    delivery: Arc<delivery::Delivery>,
}

pub async fn connect() -> anyhow::Result<Database> {
    let lookups = recado_db::client_info::Databases::from_env().map_err(anyhow::Error::msg)?;
    let pool = PgPoolOptions::new()
        .max_connections(12)
        .connect(&std::env::var("DATABASE_URL")?)
        .await?;
    Ok(Database::init(pool).await?.with_lookups(lookups))
}

pub async fn router(db: Database) -> anyhow::Result<Router> {
    let state = App {
        db,
        auth: Arc::new(auth::Oidc::discover().await?),
        renderer: Arc::new(recado_markdown::Renderer::new(8 * 1024 * 1024)),
        traffic: Arc::new(traffic::Traffic::from_env()?),
        delivery: Arc::new(delivery::Delivery::from_env()?),
    };
    state.traffic.start_expiry();
    delivery::start(state.clone());
    let private = Router::new()
        .nest("/auth", auth::routes())
        .nest(
            "/admin",
            admin::routes()
                .merge(comments::admin_routes())
                .merge(exchange::routes())
                .merge(hooks::routes())
                .merge(antispam::routes())
                .merge(delivery::routes()),
        )
        .layer(axum::middleware::map_response(
            |mut response: axum::response::Response| async move {
                response
                    .headers_mut()
                    .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
                response.headers_mut().insert(
                    header::REFERRER_POLICY,
                    HeaderValue::from_static("no-referrer"),
                );
                response
            },
        ));
    let api = private
        .merge(comments::public_routes(state.clone()))
        .fallback(|| async { Error::NOT_FOUND })
        .layer(axum::middleware::map_response(problem::normalize));
    Ok(Router::new()
        .merge(delivery::unsubscribe_routes())
        .nest("/api/v1", api)
        .route("/healthz", get(|| async { "ok" }))
        .fallback(spa::fallback)
        .with_state(state))
}
