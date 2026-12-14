use super::*;
use crate::{
    Scoped,
    schema::{Comment, Rule, Site, Unsubscription},
};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

impl Scoped<'_> {
    /// Read one consistent snapshot even when a moderator is editing a thread.
    /// `actor=None` is reserved for the local operator CLI with database access.
    pub async fn export(&self, actor: Option<Uuid>, opts: Options) -> Result<Document> {
        let mut tx = self.db.begin().await?;
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await?;
        let site: Site =
            sqlx::query_as("SELECT * FROM sites WHERE id=$1 AND ($2::uuid IS NULL OR owner_id=$2)")
                .bind(self.id)
                .bind(actor)
                .fetch_optional(&mut *tx)
                .await?
                .ok_or(Failure::Forbidden)?;
        let rows: Vec<Comment> =
            sqlx::query_as("SELECT * FROM comments WHERE site_id=$1 ORDER BY created_at,id")
                .bind(self.id)
                .fetch_all(&mut *tx)
                .await?;
        let optouts: Vec<Unsubscription> = sqlx::query_as(
            "SELECT * FROM unsubscriptions WHERE site_id=$1 ORDER BY normalized_email,comment_id",
        )
        .bind(self.id)
        .fetch_all(&mut *tx)
        .await?;
        let rules = if opts.include_rules {
            let data: Vec<Rule> =
                sqlx::query_as("SELECT * FROM rules WHERE site_id=$1 ORDER BY id")
                    .bind(self.id)
                    .fetch_all(&mut *tx)
                    .await?;
            Some(
                data.into_iter()
                    .map(|r| RuleData {
                        kind: r.kind,
                        pattern: r.pattern,
                        action: r.action,
                    })
                    .collect(),
            )
        } else {
            None
        };
        tx.commit().await?;
        let selected: HashSet<_> = rows
            .iter()
            .filter(|c| {
                !c.purged
                    && (opts.include_deleted || c.deleted_at.is_none())
                    && (opts.include_spam || c.status != Status::Spam)
            })
            .map(|c| c.id)
            .collect();
        // Excluded parents still need a structural placeholder. Never export
        // personal fields from them, or orphan a visible reply by filtering.
        let parents: HashMap<_, _> = rows.iter().map(|c| (c.id, c.reply_to_id)).collect();
        let mut required = selected.clone();
        for id in &selected {
            let mut cursor = *id;
            while let Some(Some(parent)) = parents.get(&cursor) {
                if !required.insert(*parent) {
                    break;
                }
                cursor = *parent;
            }
        }
        let mut comments = Vec::with_capacity(required.len());
        for c in rows.into_iter().filter(|c| required.contains(&c.id)) {
            let keep = selected.contains(&c.id);
            let network = keep && opts.include_network;
            let record = Record {
                id: c.id.to_string(),
                page_id: c.page_id,
                url: c.url.filter(|_| keep),
                root_id: c.root_id.map(|v| v.to_string()),
                reply_to_id: c.reply_to_id.map(|v| v.to_string()),
                author: if keep {
                    Some(Author {
                        name: c.author_name.ok_or(Failure::Format)?,
                        email: c.email,
                        website: c.website,
                    })
                } else {
                    None
                },
                content: c.content.filter(|_| keep),
                status: c.status,
                created_at: c.created_at,
                edited_at: c.edited_at.filter(|_| keep),
                deleted_at: if keep {
                    c.deleted_at
                } else {
                    Some(c.deleted_at.unwrap_or(c.created_at))
                },
                ip: c.ip.filter(|_| network).map(|i| i.addr()),
                user_agent: c.user_agent.filter(|_| network),
                notify_on_reply: keep && c.notify_on_reply,
                purged: !keep,
            };
            comments.push(serde_json::to_value(record)?);
        }
        let unsubscriptions = optouts
            .into_iter()
            .filter(|u| u.comment_id.is_none_or(|id| selected.contains(&id)))
            .map(|u| Unsubscribe {
                email: u.normalized_email,
                comment_id: u.comment_id.map(|id| id.to_string()),
            })
            .collect();
        Ok(Document {
            format: "recado".into(),
            version: 1,
            exported_at: OffsetDateTime::now_utc(),
            source: Source {
                name: "recado".into(),
                instance: site.id.to_string(),
            },
            site: SiteInfo {
                name: site.name,
                settings: opts.include_settings.then_some(site.settings.0),
            },
            comments,
            unsubscriptions,
            rules,
        })
    }
}
