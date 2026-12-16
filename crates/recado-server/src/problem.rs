use axum::{
    Json,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde_json::json;

pub type Result<T> = std::result::Result<T, Error>;

/// Axum's Path, Query and Json rejections bypass the handler. Replace only the
/// payload, retaining Origin, Allow, cache and rate-limit response headers.
pub async fn normalize(mut response: Response) -> Response {
    let status = response.status();
    if (status.is_client_error() || status.is_server_error())
        && response
            .headers()
            .get(header::CONTENT_TYPE)
            .is_none_or(|v| v != "application/problem+json")
    {
        let code = match status {
            StatusCode::NOT_FOUND => "NOT_FOUND",
            StatusCode::METHOD_NOT_ALLOWED => "METHOD_NOT_ALLOWED",
            StatusCode::PAYLOAD_TOO_LARGE => "PAYLOAD_TOO_LARGE",
            _ if status.is_server_error() => "INTERNAL_ERROR",
            _ => "INVALID_INPUT",
        };
        let error = Error(status, code).into_response();
        response.headers_mut().remove(header::CONTENT_LENGTH);
        response.headers_mut().insert(
            header::CONTENT_TYPE,
            error.headers()[header::CONTENT_TYPE].clone(),
        );
        *response.body_mut() = error.into_body();
    }
    response
}
#[derive(Debug)]
pub struct Error(pub StatusCode, pub &'static str);
impl Error {
    pub const LOGIN: Self = Self(StatusCode::UNAUTHORIZED, "LOGIN_REQUIRED");
    pub const DENIED: Self = Self(StatusCode::FORBIDDEN, "FORBIDDEN");
    pub const NOT_FOUND: Self = Self(StatusCode::NOT_FOUND, "NOT_FOUND");
    pub const INVALID: Self = Self(StatusCode::UNPROCESSABLE_ENTITY, "INVALID_INPUT");
    pub const INTERNAL: Self = Self(StatusCode::INTERNAL_SERVER_ERROR, "INTERNAL_ERROR");
    pub const EXCHANGE: Self = Self(StatusCode::UNAUTHORIZED, "OIDC_VERIFICATION_FAILED");
    pub const STATE: Self = Self(StatusCode::BAD_REQUEST, "LOGIN_STATE_INVALID");
}
impl From<sqlx::Error> for Error {
    fn from(value: sqlx::Error) -> Self {
        match value {
            sqlx::Error::RowNotFound => Self::NOT_FOUND,
            sqlx::Error::Database(e) if e.code().as_deref() == Some("55P03") => {
                Self(StatusCode::SERVICE_UNAVAILABLE, "SITE_BUSY")
            }
            sqlx::Error::Database(e) if e.is_unique_violation() => {
                Self(StatusCode::CONFLICT, "ALREADY_EXISTS")
            }
            sqlx::Error::Database(e) if e.is_foreign_key_violation() || e.is_check_violation() => {
                Self::INVALID
            }
            e => {
                tracing::error!(kind=?std::mem::discriminant(&e),"database operation failed");
                Self::INTERNAL
            }
        }
    }
}
impl IntoResponse for Error {
    fn into_response(self) -> Response {
        (
            self.0,
            [(header::CONTENT_TYPE, "application/problem+json")],
            Json(json!({
                "status":self.0.as_u16(),"title":self.0.canonical_reason(),"code":self.1,
                "type":format!("urn:recado:error:{}",self.1.to_lowercase().replace('_',"-"))
            })),
        )
            .into_response()
    }
}
