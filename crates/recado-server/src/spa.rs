use axum::{
    http::{Method, StatusCode, Uri, header},
    response::{IntoResponse, Response},
};
fn asset(path: &str) -> Option<(&'static str, &'static [u8])> {
    include!(concat!(env!("OUT_DIR"), "/spa.rs"))
}
pub async fn fallback(method: Method, uri: Uri) -> Response {
    let path = uri.path().trim_start_matches('/');
    if !matches!(method, Method::GET | Method::HEAD) || path == "api" || path.starts_with("api/") {
        return StatusCode::NOT_FOUND.into_response();
    }
    let hashed = path.starts_with("assets/");
    let Some((mime, data)) = asset(if hashed { path } else { "index.html" }) else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if hashed {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    (
        [
            (header::CONTENT_TYPE, mime),
            (header::CACHE_CONTROL, cache),
            (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
            (header::REFERRER_POLICY, "no-referrer"),
            (header::X_FRAME_OPTIONS, "DENY"),
        ],
        data,
    )
        .into_response()
}
