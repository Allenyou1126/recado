use super::{Options, public, valid_key};
use crate::{App, Error, Result, traffic::Visitor};
use axum::{
    Extension, Json,
    extract::{Query, State},
    http::StatusCode,
};
use recado_core::{http_url, normalized_email, valid_email};
use recado_db::{
    Status,
    comments::{Draft, Submission},
    schema::Rule,
};
use recado_markdown::Format;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub(crate) struct Author {
    pub name: String,
    pub email: Option<String>,
    pub website: Option<String>,
}

impl Author {
    pub fn checked(mut self, require_email: bool) -> Result<Self> {
        self.name = self.name.trim().to_string();
        self.email = self
            .email
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty());
        self.website = self.website.filter(|s| !s.is_empty());
        if self.name.contains('\0')
            || !(1..=64).contains(&self.name.chars().count())
            || self
                .email
                .as_deref()
                .map_or(require_email, |s| !valid_email(s))
            || self
                .website
                .as_deref()
                .is_some_and(|s| http_url(s).is_none())
        {
            return Err(Error::INVALID);
        }
        Ok(self)
    }
}
pub(super) fn check_content(app: &App, content: &str) -> Result<()> {
    if content.trim().is_empty() || content.contains('\0') {
        return Err(Error::INVALID);
    }
    for format in [Format::Mdast, Format::Hast, Format::Html] {
        app.renderer
            .render(content, format)
            .map_err(|_| Error::INVALID)?;
    }
    Ok(())
}
#[derive(Deserialize)]
#[cfg_attr(feature = "openapi", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Create {
    page_id: String,
    author: Author,
    content: String,
    url: Option<String>,
    reply_to_id: Option<Uuid>,
    honeypot: Option<String>,
    turnstile_token: Option<String>,
}

pub(super) fn compile(pattern: &str) -> Result<regex::Regex> {
    regex::RegexBuilder::new(pattern)
        .size_limit(256 * 1024)
        .dfa_size_limit(256 * 1024)
        .build()
        .map_err(|_| Error::INVALID)
}
fn moderate(rules: Vec<Rule>, draft: &Draft) -> Result<Option<Status>> {
    let mut forced = None;
    for rule in rules {
        let hit = match rule.kind.as_str() {
            "email" => draft
                .email
                .as_deref()
                .is_some_and(|email| normalized_email(email) == rule.pattern),
            "ip" => rule
                .pattern
                .parse::<ipnet::IpNet>()
                .is_ok_and(|n| n.contains(&draft.ip)),
            "keyword" => draft.content.contains(&rule.pattern),
            "regex" => compile(&rule.pattern)?.is_match(&draft.content),
            _ => return Err(Error::INTERNAL),
        };
        if hit {
            if rule.action == "reject" {
                return Err(Error::DENIED);
            }
            forced = Some(Status::Pending);
        }
    }
    Ok(forced)
}

pub(super) async fn create(
    State(app): State<App>,
    Extension(v): Extension<Visitor>,
    Query(q): Query<Options>,
    Json(body): Json<Create>,
) -> Result<(StatusCode, Json<Value>)> {
    if body.honeypot.is_some_and(|s| !s.is_empty()) {
        return Err(Error::DENIED);
    }
    if !valid_key(&body.page_id) || body.url.as_deref().is_some_and(|u| http_url(u).is_none()) {
        return Err(Error::INVALID);
    }
    let author = body.author.checked(v.settings.require_email)?;
    let draft = Draft {
        page_id: body.page_id,
        url: body.url,
        reply_to_id: body.reply_to_id,
        name: author.name,
        email: author.email,
        website: author.website,
        ip: v.ip,
        user_agent: v.agent,
        content: body.content,
    };
    let db = app.db.site(v.site);
    let forced = moderate(db.rules().await?, &draft)?;
    check_content(&app, &draft.content)?;
    let forced = crate::antispam::screen(&app, v.site, &draft, body.turnstile_token.as_deref())
        .await?
        .or(forced);
    match db.submit(draft, v.settings.moderation, forced).await? {
        Submission::Duplicate => Err(Error(StatusCode::CONFLICT, "DUPLICATE_COMMENT")),
        Submission::Accepted(row) if row.status == Status::Published => Ok((
            StatusCode::CREATED,
            Json(public(
                &app,
                &v.settings,
                db.discussion(row.id).await?,
                q.format,
            )?),
        )),
        Submission::Accepted(_) => Ok((StatusCode::ACCEPTED, Json(json!({"status":"pending"})))),
    }
}
