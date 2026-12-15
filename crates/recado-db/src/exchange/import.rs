use super::*;
use crate::Scoped;
use recado_core::{http_url, normalized_email, valid_email};
use recado_markdown::{Format, Renderer};
use sqlx::{FromRow, PgConnection};
use std::collections::{HashMap, HashSet, VecDeque};
use uuid::Uuid;

#[derive(FromRow)]
struct Resolved {
    original_id: String,
    comment_id: Option<Uuid>,
    page_id: Option<String>,
    thread_id: Option<Uuid>,
    reply_to_id: Option<Uuid>,
    purged: Option<bool>,
}
struct Candidate {
    index: usize,
    row: Record,
}
fn key(s: &str) -> bool {
    !s.trim().is_empty() && s.len() <= 512 && !s.contains('\0')
}
impl Record {
    fn valid(&self, renderer: &Renderer) -> bool {
        if !key(&self.id)
            || !key(&self.page_id)
            || self.reply_to_id.is_some() != self.root_id.is_some()
        {
            return false;
        }
        if self.purged {
            return self.deleted_at.is_some()
                && self.author.is_none()
                && self.content.is_none()
                && self.ip.is_none()
                && self.user_agent.is_none()
                && self.url.is_none();
        }
        let (Some(author), Some(content)) = (&self.author, &self.content) else {
            return false;
        };
        !author.name.trim().is_empty()
            && author.name.chars().count() <= 64
            && !author.name.contains('\0')
            && author
                .email
                .as_ref()
                .is_none_or(|e| valid_email(e) && normalized_email(e).len() <= 254)
            && author
                .website
                .as_ref()
                .is_none_or(|v| http_url(v).is_some())
            && self.url.as_ref().is_none_or(|v| http_url(v).is_some())
            && self
                .user_agent
                .as_ref()
                .is_none_or(|v| v.len() <= 4096 && !v.contains('\0'))
            && !content.trim().is_empty()
            && !content.contains('\0')
            && [Format::Mdast, Format::Hast, Format::Html]
                .into_iter()
                .all(|format| renderer.render(content, format).is_ok())
    }
}
fn valid_rule(r: &RuleData) -> bool {
    if !key(&r.pattern) || !matches!(r.action.as_str(), "reject" | "review") {
        return false;
    }
    match r.kind.as_str() {
        "keyword" => true,
        "regex" => regex::RegexBuilder::new(&r.pattern)
            .size_limit(256 * 1024)
            .build()
            .is_ok(),
        "email" => {
            r.action == "reject"
                && valid_email(&r.pattern)
                && r.pattern == normalized_email(&r.pattern)
        }
        "ip" => r.action == "reject" && r.pattern.parse::<ipnet::IpNet>().is_ok(),
        _ => false,
    }
}

/// Iterative parent-first traversal; input order does not imply thread order.
fn prepare(
    doc: &Document,
    known: &mut HashMap<String, Resolved>,
    report: &mut Report,
) -> Vec<Candidate> {
    let renderer = Renderer::new(0);
    let mut ids = HashSet::new();
    let mut duplicates = HashSet::new();
    for value in &doc.comments {
        if let Some(s) = value["id"].as_str()
            && !ids.insert(s)
        {
            duplicates.insert(s);
        }
    }
    let mut valid = HashMap::new();
    let mut children: HashMap<String, Vec<String>> = HashMap::new();
    let mut ready = VecDeque::new();
    for (index, raw) in doc.comments.iter().enumerate() {
        let id = raw["id"].as_str().map(str::to_owned);
        let reason = match serde_json::from_value::<Record>(raw.clone()) {
            Ok(row) if duplicates.contains(row.id.as_str()) => "duplicate-id",
            Ok(row) if row.valid(&renderer) => {
                if let Some(parent) = &row.reply_to_id
                    && ids.contains(parent.as_str())
                {
                    children
                        .entry(parent.clone())
                        .or_default()
                        .push(row.id.clone());
                } else {
                    ready.push_back(row.id.clone());
                }
                valid.insert(row.id.clone(), Candidate { index, row });
                continue;
            }
            _ => "invalid-record",
        };
        report.errors.push(Issue { index, id, reason });
    }
    let mut inserts = Vec::new();
    while let Some(id) = ready.pop_front() {
        let Some(Candidate { index, row }) = valid.remove(&id) else {
            continue;
        };
        // A physical purge deliberately clears the FK on the mapping. Such
        // entries are already processed, even if their parent was purged too.
        // New descendants still have to resolve an actual parent below.
        if known
            .get(&id)
            .is_some_and(|entry| entry.comment_id.is_none())
        {
            report.skipped += 1;
            if let Some(dependents) = children.remove(&id) {
                ready.extend(dependents)
            }
            continue;
        }
        let reject = |report: &mut Report, reason| {
            report.errors.push(Issue {
                index,
                id: Some(id.clone()),
                reason,
            })
        };
        let mut root_uuid = None;
        let mut parent_uuid = None;
        if let (Some(parent), Some(root)) = (&row.reply_to_id, &row.root_id) {
            let (Some(target), Some(top)) = (known.get(parent), known.get(root)) else {
                reject(report, "missing-parent");
                continue;
            };
            if target.page_id.as_ref() != Some(&row.page_id)
                || top.page_id.as_ref() != Some(&row.page_id)
            {
                reject(report, "cross-page");
                continue;
            }
            if top.comment_id.is_none()
                || top.thread_id != top.comment_id
                || target.thread_id != top.comment_id
                || target.comment_id.is_none()
            {
                reject(report, "wrong-thread");
                continue;
            }
            parent_uuid = target.comment_id;
            root_uuid = top.comment_id;
        }
        if let Some(mapped) = known.get(&id) {
            if mapped.comment_id.is_some()
                && (mapped.page_id.as_ref() != Some(&row.page_id)
                    || mapped.reply_to_id != parent_uuid
                    || mapped.thread_id != root_uuid.or(mapped.comment_id))
            {
                reject(report, "mapping-conflict");
                continue;
            }
            report.skipped += 1;
        } else {
            let new_id = Uuid::now_v7();
            known.insert(
                id.clone(),
                Resolved {
                    original_id: id.clone(),
                    comment_id: Some(new_id),
                    page_id: Some(row.page_id.clone()),
                    thread_id: root_uuid.or(Some(new_id)),
                    reply_to_id: parent_uuid,
                    purged: Some(row.purged),
                },
            );
            inserts.push(Candidate { index, row });
        }
        if let Some(dependents) = children.remove(&id) {
            ready.extend(dependents)
        }
    }
    for (id, c) in valid {
        report.errors.push(Issue {
            index: c.index,
            id: Some(id),
            reason: "cycle-or-invalid-ancestor",
        })
    }
    report.errors.sort_by_key(|e| e.index);
    for c in &inserts {
        *report.pages.entry(c.row.page_id.clone()).or_default() += 1;
        let status = match c.row.status {
            Status::Pending => "pending",
            Status::Published => "published",
            Status::Hidden => "hidden",
            Status::Spam => "spam",
        };
        *report.statuses.entry(status.into()).or_default() += 1;
        if c.row.root_id.is_some() {
            report.replies += 1
        } else {
            report.roots += 1
        }
    }
    report.added = inserts.len();
    inserts
}

async fn insert(
    tx: &mut PgConnection,
    site: Uuid,
    source: &Source,
    c: Record,
    mapping: &Resolved,
    meta: crate::client_info::Metadata,
) -> Result<()> {
    let id = mapping.comment_id.ok_or(Failure::Format)?;
    let author = c.author.as_ref();
    let email = author.and_then(|a| a.email.as_deref());
    // Import is not a publication. A subsequent status change must never emit
    // a retroactive first-publication email for a historical reply.
    sqlx::query("INSERT INTO comments(id,site_id,page_id,url,root_id,reply_to_id,author_name,email,normalized_email,website,ip,user_agent,content,status,notify_on_reply,created_at,published_at,edited_at,deleted_at,purged,device,location)
      VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$14,false,$15,CASE WHEN $14='published' THEN $15::timestamptz END,$16,$17,$18,$19,$20)")
        .bind(id).bind(site).bind(&c.page_id).bind(c.url).bind(c.root_id.and(mapping.thread_id)).bind(mapping.reply_to_id)
        .bind(author.map(|a|&a.name)).bind(email).bind(email.map(normalized_email)).bind(author.and_then(|a|a.website.as_ref()))
        .bind(meta.ip).bind(meta.agent).bind(c.content).bind(c.status)
        .bind(c.created_at).bind(c.edited_at).bind(c.deleted_at).bind(c.purged).bind(meta.device).bind(meta.location).execute(&mut *tx).await?;
    sqlx::query("INSERT INTO import_ids(site_id,source,instance,original_id,comment_id) VALUES ($1,$2,$3,$4,$5)")
        .bind(site).bind(&source.name).bind(&source.instance).bind(c.id).bind(id).execute(tx).await?;
    Ok(())
}

impl Scoped<'_> {
    pub async fn import(
        &self,
        actor: Option<Uuid>,
        doc: Document,
        opts: Options,
    ) -> Result<Report> {
        if doc.format != "recado"
            || doc.version != 1
            || !key(&doc.source.name)
            || !key(&doc.source.instance)
            || !key(&doc.site.name)
        {
            return Err(Failure::Format);
        }
        if doc.site.settings.as_ref().is_some_and(|s| !s.valid())
            || doc
                .rules
                .as_ref()
                .is_some_and(|rules| !rules.iter().all(valid_rule))
        {
            return Err(Failure::Configuration);
        }
        let mut tx = self.db.begin().await?;
        // Serialize imports to this site and block a concurrent ownership change.
        let policy = sqlx::query_scalar::<_, sqlx::types::Json<Settings>>(
            "SELECT settings FROM sites WHERE id=$1 AND ($2::uuid IS NULL OR owner_id=$2) FOR UPDATE",
        )
        .bind(self.id)
        .bind(actor)
        .fetch_optional(&mut *tx)
        .await?.ok_or(Failure::Forbidden)?;
        let known_rows = sqlx::query_as::<_, Resolved>(
            "SELECT m.original_id,m.comment_id,c.page_id,c.thread_id,c.reply_to_id,c.purged
            FROM import_ids m LEFT JOIN comments c ON c.site_id=m.site_id AND c.id=m.comment_id
            WHERE m.site_id=$1 AND m.source=$2 AND m.instance=$3",
        )
        .bind(self.id)
        .bind(&doc.source.name)
        .bind(&doc.source.instance)
        .fetch_all(&mut *tx)
        .await?;
        let mut known: HashMap<_, _> = known_rows
            .into_iter()
            .map(|r| (r.original_id.clone(), r))
            .collect();
        let mut report = Report {
            total: doc.comments.len(),
            ..Default::default()
        };
        let inserts = prepare(&doc, &mut known, &mut report);
        let mut preferences = Vec::new();
        for u in &doc.unsubscriptions {
            if !valid_email(&u.email) {
                return Err(Failure::Unsubscription);
            }
            let target = if let Some(key) = &u.comment_id {
                let Some(c) = known.get(key) else {
                    if report.errors.iter().any(|e| e.id.as_ref() == Some(key)) {
                        continue;
                    }
                    return Err(Failure::Unsubscription);
                };
                if c.purged != Some(false) {
                    continue;
                }
                c.comment_id
            } else {
                None
            };
            preferences.push((normalized_email(&u.email), target));
        }
        report.unsubscriptions = preferences.len();
        if opts.dry_run || (!opts.tolerant && !report.errors.is_empty()) {
            tx.rollback().await?;
            return Ok(report);
        }
        for mut c in inserts {
            let mapping = &known[&c.row.id];
            let meta = self
                .db
                .lookups
                .prepare(&policy, c.row.ip, c.row.user_agent.take());
            insert(&mut tx, self.id, &doc.source, c.row, mapping, meta).await?;
        }
        for (address, target) in preferences {
            crate::jobs::merge_optout(&mut tx, self.id, &address, target).await?;
        }
        if opts.include_settings
            && let Some(settings) = doc.site.settings
        {
            sqlx::query("UPDATE sites SET settings=settings || ($2::jsonb - ARRAY['saveDevice','saveLocation','publicDevice','publicLocation']) WHERE id=$1")
                .bind(self.id)
                .bind(sqlx::types::Json(settings))
                .execute(&mut *tx)
                .await?;
        }
        if opts.include_rules
            && let Some(rules) = doc.rules
        {
            for rule in rules {
                sqlx::query("INSERT INTO rules(site_id,kind,pattern,action) VALUES ($1,$2,$3,$4) ON CONFLICT DO NOTHING")
                    .bind(self.id).bind(rule.kind).bind(rule.pattern).bind(rule.action).execute(&mut *tx).await?;
            }
        }
        tx.commit().await?;
        report.committed = true;
        Ok(report)
    }
}
