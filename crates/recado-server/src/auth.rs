use crate::{App, Error, Result};
use anyhow::{Context, ensure};
use axum::{
    Json, Router,
    extract::{FromRequestParts, Query, State},
    http::{HeaderMap, StatusCode, header, request::Parts},
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use cookie::{Cookie, SameSite};
use openidconnect::{
    AdditionalClaims, Audience, AuthorizationCode, ClaimsVerificationError, Client, ClientId,
    ClientSecret, CsrfToken, EmptyExtraTokenFields, EndpointMaybeSet, EndpointNotSet, EndpointSet,
    IdTokenFields, IssuerUrl, Nonce, PkceCodeChallenge, PkceCodeVerifier, RedirectUrl,
    RequestTokenError, Scope, StandardErrorResponse, StandardTokenResponse, TokenResponse, core::*,
    reqwest,
};
use recado_db::Account;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    env,
    sync::Mutex,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Debug, Serialize, Deserialize)]
struct Extra(serde_json::Map<String, Value>);
impl AdditionalClaims for Extra {}
type TokenFields = IdTokenFields<
    Extra,
    EmptyExtraTokenFields,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJwsSigningAlgorithm,
>;
type Provider = Client<
    Extra,
    CoreAuthDisplay,
    CoreGenderClaim,
    CoreJweContentEncryptionAlgorithm,
    CoreJsonWebKey,
    CoreAuthPrompt,
    StandardErrorResponse<CoreErrorResponseType>,
    StandardTokenResponse<TokenFields, CoreTokenType>,
    CoreTokenIntrospectionResponse,
    CoreRevocableToken,
    CoreRevocationErrorResponse,
    EndpointSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointNotSet,
    EndpointMaybeSet,
    EndpointMaybeSet,
>;

struct Attempt {
    return_to: String,
    state: String,
    nonce: Nonce,
    verifier: Option<PkceCodeVerifier>,
    expires: Instant,
}
pub struct Oidc {
    provider: Provider,
    pkce: bool,
    allow_additional_audiences: bool,
    trusted_audiences: Vec<Audience>,
    http: reqwest::Client,
    pub(crate) origin: String,
    claim: String,
    value: String,
    attempts: Mutex<HashMap<String, Attempt>>,
}

pub fn secret() -> String {
    CsrfToken::new_random_len(32).secret().to_owned()
}
pub fn digest(value: &str) -> Vec<u8> {
    Sha256::digest(value.as_bytes()).to_vec()
}

fn optional(key: &str) -> anyhow::Result<Option<String>> {
    let Some(raw) = env::var_os(key) else {
        return Ok(None);
    };
    let v = raw
        .into_string()
        .map_err(|_| anyhow::anyhow!("invalid UTF-8 in {key}"))?;
    ensure!(!v.trim().is_empty(), "empty {key}");
    Ok(Some(v))
}
fn required(key: &str) -> anyhow::Result<String> {
    optional(key)?.with_context(|| format!("missing {key}"))
}
fn flag(key: &str, default: bool) -> anyhow::Result<bool> {
    optional(key)?
        .map(|value| value.parse::<bool>())
        .transpose()
        .with_context(|| format!("{key} must be true or false"))
        .map(|value| value.unwrap_or(default))
}
fn secure_url(url: &Url) -> bool {
    url.host().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && (url.scheme() == "https"
            || (url.scheme() == "http"
                && matches!(url.host_str(), Some("127.0.0.1" | "[::1]" | "localhost"))))
}
impl Oidc {
    pub async fn discover() -> anyhow::Result<Self> {
        let client_secret = optional("RECADO_CLIENT_SECRET")?.map(ClientSecret::new);
        let pkce = flag("RECADO_PKCE", true)?;
        let allow_additional_audiences = flag("RECADO_ALLOW_ADDITIONAL_AUDIENCES", false)?;
        ensure!(
            pkce || client_secret.is_some(),
            "RECADO_PKCE=false requires RECADO_CLIENT_SECRET"
        );
        let mut trusted_audiences = Vec::new();
        if let Some(list) = optional("RECADO_TRUSTED_AUDIENCES")? {
            for id in list.split(',') {
                ensure!(
                    !id.is_empty() && id != "*" && !id.contains(char::is_whitespace),
                    "invalid entry in RECADO_TRUSTED_AUDIENCES"
                );
                trusted_audiences.push(Audience::new(id.to_owned()));
            }
        }
        let url = Url::parse(&required("RECADO_ORIGIN")?)?;
        ensure!(
            secure_url(&url)
                && url.path() == "/"
                && url.query().is_none()
                && url.fragment().is_none(),
            "RECADO_ORIGIN must be an HTTPS origin or local loopback"
        );
        let origin = url.origin().ascii_serialization();
        let http = reqwest::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .timeout(Duration::from_secs(10))
            .build()?;
        let issuer = IssuerUrl::new(required("RECADO_ISSUER")?)?;
        ensure!(secure_url(issuer.url()), "invalid issuer");
        let metadata = CoreProviderMetadata::discover_async(issuer, &http)
            .await
            .context("OIDC discovery failed")?;
        ensure!(
            secure_url(metadata.authorization_endpoint().url())
                && metadata
                    .token_endpoint()
                    .is_some_and(|x| secure_url(x.url()))
                && secure_url(metadata.jwks_uri().url()),
            "invalid OIDC endpoints"
        );
        let provider = Provider::from_provider_metadata(
            metadata,
            ClientId::new(required("RECADO_CLIENT_ID")?),
            client_secret,
        )
        .set_redirect_uri(RedirectUrl::new(format!("{origin}/api/v1/auth/callback"))?);
        Ok(Self {
            provider,
            pkce,
            allow_additional_audiences,
            trusted_audiences,
            http,
            origin,
            claim: required("RECADO_CREATE_CLAIM")?,
            value: required("RECADO_CREATE_VALUE")?,
            attempts: Mutex::default(),
        })
    }
    fn cookie(&self, key: &'static str, value: String, seconds: i64) -> String {
        Cookie::build((key, value))
            .http_only(true)
            .secure(self.origin.starts_with("https://"))
            .same_site(SameSite::Lax)
            .max_age(time::Duration::seconds(seconds))
            .path("/")
            .build()
            .to_string()
    }
    fn permits_create(&self, claims: &Extra) -> bool {
        let matches = |v: &Value| v.as_str() == Some(self.value.as_str());
        match claims.0.get(&self.claim) {
            Some(Value::Array(a)) => a.iter().any(matches),
            Some(v) => matches(v),
            None => false,
        }
    }
}

pub fn routes() -> Router<App> {
    Router::new()
        .route("/login", get(login))
        .route("/callback", get(callback))
        .route("/session", get(session))
        .route("/logout", post(logout))
}

fn cookie_value(headers: &HeaderMap, name: &str) -> Option<String> {
    headers
        .get_all(header::COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok())
        .flat_map(Cookie::split_parse)
        .filter_map(std::result::Result::ok)
        .find(|c| c.name() == name)
        .map(|c| c.value().to_owned())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Login {
    return_to: Option<String>,
}

fn destination(value: String) -> Result<String> {
    let path = value.split('?').next().unwrap_or_default();
    let valid = matches!(path, "/" | "/new" | "/invite" | "/profile")
        || matches!(path.split('/').collect::<Vec<_>>().as_slice(),
        ["","sites",id,"comments"|"members"|"rules"|"settings"|"integrations"|"exchange"] if uuid::Uuid::parse_str(id).is_ok());
    if !valid
        || value.len() > 4096
        || value.contains(['#', '\\'])
        || value.bytes().any(|b| !b.is_ascii_graphic())
    {
        return Err(Error::STATE);
    }
    Ok(value)
}

async fn login(State(app): State<App>, Query(q): Query<Login>) -> Result<Response> {
    let return_to = destination(q.return_to.unwrap_or_else(|| "/".into()))?;
    let auth = &app.auth;
    let mut request = auth
        .provider
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("profile".into()));
    let verifier = if auth.pkce {
        let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
        request = request.set_pkce_challenge(challenge);
        Some(verifier)
    } else {
        None
    };
    let (url, state, nonce) = request.url();
    let key = secret();
    let mut attempts = auth.attempts.lock().unwrap();
    let now = Instant::now();
    attempts.retain(|_, v| v.expires > now);
    if attempts.len() >= 4096 {
        return Err(Error(StatusCode::TOO_MANY_REQUESTS, "LOGIN_BUSY"));
    }
    attempts.insert(
        key.clone(),
        Attempt {
            return_to,
            state: state.secret().clone(),
            nonce,
            verifier,
            expires: now + Duration::from_secs(300),
        },
    );
    Ok((
        [(header::SET_COOKIE, auth.cookie("recado_login", key, 300))],
        Redirect::to(url.as_str()),
    )
        .into_response())
}

#[derive(Deserialize)]
struct Callback {
    state: String,
    code: String,
}

// Provider errors can contain tokens, response bodies or claim values. Log only fixed labels.
fn oidc_failure(reason: &'static str) -> Error {
    tracing::warn!(reason, "OIDC verification failed");
    Error::EXCHANGE
}

async fn callback(
    State(app): State<App>,
    headers: HeaderMap,
    Query(q): Query<Callback>,
) -> Result<Response> {
    let auth = &app.auth;
    let key = cookie_value(&headers, "recado_login").ok_or(Error::STATE)?;
    let attempt = auth
        .attempts
        .lock()
        .unwrap()
        .remove(&key)
        .filter(|a| a.state == q.state && a.expires > Instant::now())
        .ok_or(Error::STATE)?;
    let mut exchange = auth
        .provider
        .exchange_code(AuthorizationCode::new(q.code))
        .map_err(|_| oidc_failure("token_endpoint"))?;
    if let Some(verifier) = attempt.verifier {
        exchange = exchange.set_pkce_verifier(verifier);
    }
    let response = exchange.request_async(&auth.http).await.map_err(|err| {
        oidc_failure(match err {
            RequestTokenError::Parse(..) => "token_parse",
            RequestTokenError::Request(_) => "token_request",
            RequestTokenError::ServerResponse(_) => "token_rejected",
            _ => "token_exchange",
        })
    })?;
    // The verifier still requires this client's ID in aud, even if every other ID is trusted.
    let verifier = auth
        .provider
        .id_token_verifier()
        .set_other_audience_verifier_fn(|aud| {
            auth.allow_additional_audiences || auth.trusted_audiences.contains(aud)
        });
    let claims = response
        .id_token()
        .ok_or_else(|| oidc_failure("missing_id_token"))?
        .claims(&verifier, &attempt.nonce)
        .map_err(|err| {
            oidc_failure(match err {
                ClaimsVerificationError::InvalidAudience(_) => "audience",
                ClaimsVerificationError::InvalidIssuer(_) => "issuer",
                ClaimsVerificationError::InvalidNonce(_) => "nonce",
                ClaimsVerificationError::Expired(_) => "expired",
                ClaimsVerificationError::SignatureVerification(_) => "signature",
                _ => "claims",
            })
        })?;
    // openidconnect 4.x leaves OIDC Core §3.1.3.7 steps 4–5 to the application.
    match claims.authorized_party() {
        Some(azp) if azp != auth.provider.client_id() => return Err(oidc_failure("azp_mismatch")),
        None if claims.audiences().len() > 1 => return Err(oidc_failure("missing_azp")),
        _ => {}
    }
    let name = claims
        .name()
        .and_then(|n| n.get(None))
        .map(|n| n.as_str())
        .unwrap_or(claims.subject().as_str());
    let user = app
        .db
        .identity(claims.issuer().as_str(), claims.subject().as_str(), name)
        .await?;
    let token = secret();
    app.db
        .new_session(
            &digest(&token),
            user.id,
            auth.permits_create(claims.additional_claims()),
            &secret(),
        )
        .await?;
    if let Some(old) = cookie_value(&headers, "recado_session") {
        app.db.logout(&digest(&old)).await?;
    }
    Ok((
        axum::response::AppendHeaders([
            (
                header::SET_COOKIE,
                auth.cookie("recado_session", token, 43200),
            ),
            (
                header::SET_COOKIE,
                auth.cookie("recado_login", String::new(), 0),
            ),
        ]),
        Redirect::to(&attempt.return_to),
    )
        .into_response())
}

pub struct User {
    pub account: Account,
    hash: Vec<u8>,
}
impl FromRequestParts<App> for User {
    type Rejection = Error;
    async fn from_request_parts(parts: &mut Parts, app: &App) -> Result<Self> {
        let headers = &parts.headers;
        let hash = digest(&cookie_value(headers, "recado_session").ok_or(Error::LOGIN)?);
        let account = app.db.account(&hash).await?.ok_or(Error::LOGIN)?;
        if !parts.method.is_safe()
            && (headers.get(header::ORIGIN).and_then(|x| x.to_str().ok())
                != Some(app.auth.origin.as_str())
                || headers.get("x-csrf-token").and_then(|x| x.to_str().ok())
                    != Some(account.csrf.as_str()))
        {
            return Err(Error::DENIED);
        }
        Ok(Self { account, hash })
    }
}
async fn session(user: User) -> Json<Value> {
    let a = user.account;
    Json(json!({"id":a.id,"name":a.name,"csrfToken":a.csrf,"canCreate":a.can_create}))
}
async fn logout(State(app): State<App>, user: User) -> Result<Response> {
    app.db.logout(&user.hash).await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(
            header::SET_COOKIE,
            app.auth.cookie("recado_session", String::new(), 0),
        )],
    )
        .into_response())
}
