use crate::{
    Scoped, Status,
    schema::{Comment, Rule},
};
use recado_core::{Moderation, normalized_email};
use sqlx::Result;
use std::net::IpAddr;
use uuid::Uuid;

pub struct Draft {
    pub page_id: String,
    pub url: Option<String>,
    pub reply_to_id: Option<Uuid>,
    pub name: String,
    pub email: Option<String>,
    pub website: Option<String>,
    pub ip: IpAddr,
    pub user_agent: Option<String>,
    pub content: String,
}
pub enum Submission {
    Duplicate,
    Accepted(Box<Comment>),
}
pub struct Edit {
    pub content: String,
    pub name: String,
    pub email: Option<String>,
    pub website: Option<String>,
}
pub enum Change {
    Moderate(Status),
    Edit(Edit),
    Delete,
    Restore,
    Purge,
}

impl Scoped<'_> {
    pub async fn submit(
        &self,
        d: Draft,
        moderation: Moderation,
        forced: Option<Status>,
    ) -> Result<Submission> {
        let mut tx = self.db.begin().await?;
        // Take the site lock before any comment locks, matching import and privacy maintenance.
        sqlx::query("SET LOCAL lock_timeout = '2s'")
            .execute(&mut *tx)
            .await?;
        let policy: sqlx::types::Json<recado_core::Settings> =
            sqlx::query_scalar("SELECT settings FROM sites WHERE id=$1 FOR SHARE")
                .bind(self.id)
                .fetch_one(&mut *tx)
                .await?;
        // Serialize duplicate detection on the same page, not the entire site.
        sqlx::query("SELECT pg_advisory_xact_lock(hashtext($1),hashtext($2))")
            .bind(self.id.to_string())
            .bind(&d.page_id)
            .execute(&mut *tx)
            .await?;
        let root: Option<Uuid> = if let Some(parent) = d.reply_to_id {
            Some(sqlx::query_scalar("SELECT thread_id FROM visible_comments WHERE site_id=$1 AND page_id=$2 AND id=$3 FOR SHARE")
              .bind(self.id).bind(&d.page_id).bind(parent).fetch_one(&mut *tx).await?)
        } else {
            None
        };
        let normalized = d.email.as_deref().map(normalized_email);
        let meta = self.db.lookups.prepare(&policy, Some(d.ip), d.user_agent);
        let duplicate:bool=sqlx::query_scalar("SELECT EXISTS(SELECT FROM comments WHERE site_id=$1 AND page_id=$2
            AND created_at > now()-interval '5 minutes' AND content=$3 AND (normalized_email=$4 OR (ip=$5 AND normalized_email IS NOT DISTINCT FROM $4))
            AND reply_to_id IS NOT DISTINCT FROM $6 AND deleted_at IS NULL)")
            .bind(self.id).bind(&d.page_id).bind(&d.content).bind(&normalized).bind(meta.ip).bind(d.reply_to_id).fetch_one(&mut *tx).await?;
        if duplicate {
            return Ok(Submission::Duplicate);
        }
        let status = match (forced, moderation) {
            (Some(status), _) => status,
            (_, Moderation::All) => Status::Pending,
            (_, Moderation::Direct) => Status::Published,
            (_, Moderation::First) => {
                let known:bool=sqlx::query_scalar("SELECT EXISTS (SELECT FROM visible_comments WHERE site_id=$1 AND normalized_email=$2)")
                    .bind(self.id).bind(&normalized).fetch_one(&mut *tx).await?;
                if known {
                    Status::Published
                } else {
                    Status::Pending
                }
            }
        };
        let row:Comment=sqlx::query_as("INSERT INTO comments(site_id,page_id,url,root_id,reply_to_id,author_name,email,normalized_email,website,ip,user_agent,content,status,notify_on_reply,published_at,device,location)
          VALUES($1,$2,$3,$4,$5,$6,$7,$8,$9,$10,$11,$12,$13,$7::text IS NOT NULL,CASE WHEN $13='published' THEN now() END,$14,$15) RETURNING *")
          .bind(self.id).bind(d.page_id).bind(d.url).bind(root).bind(d.reply_to_id).bind(d.name).bind(d.email).bind(normalized)
          .bind(d.website).bind(meta.ip).bind(meta.agent).bind(d.content).bind(status).bind(meta.device).bind(meta.location).fetch_one(&mut *tx).await?;
        crate::jobs::enqueue_mail(&mut tx, self.id, row.id, true).await?;
        crate::hooks::enqueue(&mut tx, self.id, row.id, "comment.created").await?;
        crate::hooks::enqueue(&mut tx, self.id, row.id, row.status.event()).await?;
        tx.commit().await?;
        Ok(Submission::Accepted(Box::new(row)))
    }
    pub async fn change(&self, actor: Uuid, id: Uuid, change: Change) -> Result<()> {
        let mut tx = self.db.begin().await?;
        let purge = matches!(change, Change::Purge);
        // Root and child moderation must agree on the moment a thread becomes
        // visible. Always take the root lock first to serialize both directions.
        sqlx::query_scalar::<_, Uuid>(
            "SELECT r.id FROM comments c JOIN comments r ON r.id=c.thread_id
            WHERE c.site_id=$1 AND c.id=$2 FOR UPDATE OF r",
        )
        .bind(self.id)
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
        let previous: Comment = sqlx::query_as(
            "SELECT c.* FROM comments c JOIN site_members m ON m.site_id=c.site_id
             WHERE c.site_id=$1 AND c.id=$2 AND NOT c.purged AND m.user_id=$3
             AND (NOT $4 OR m.role='owner') FOR UPDATE OF c FOR SHARE OF m",
        )
        .bind(self.id)
        .bind(id)
        .bind(actor)
        .bind(purge)
        .fetch_one(&mut *tx)
        .await?;
        if previous.deleted_at.is_some() != matches!(change, Change::Restore | Change::Purge) {
            return Err(sqlx::Error::RowNotFound);
        }
        let may_publish = matches!(
            change,
            Change::Restore | Change::Moderate(Status::Published)
        );
        let event = match &change {
            Change::Edit(_) => Some("comment.updated"),
            Change::Moderate(status) if *status != previous.status => Some(status.event()),
            Change::Delete => Some("comment.deleted"),
            Change::Restore => Some("comment.restored"),
            _ => None,
        };
        let query=match change{
            Change::Delete=>sqlx::query("UPDATE comments SET deleted_at=now() WHERE site_id=$1 AND id=$2").bind(self.id).bind(id),
            Change::Restore=>sqlx::query("UPDATE comments SET deleted_at=NULL WHERE site_id=$1 AND id=$2").bind(self.id).bind(id),
            Change::Purge=>sqlx::query("UPDATE comments SET author_name=NULL,email=NULL,normalized_email=NULL,website=NULL,ip=NULL,user_agent=NULL,device=NULL,location=NULL,content=NULL,url=NULL,purged=true,notify_on_reply=false WHERE site_id=$1 AND id=$2").bind(self.id).bind(id),
            Change::Moderate(status)=>sqlx::query("UPDATE comments SET status=$3 WHERE site_id=$1 AND id=$2")
                .bind(self.id).bind(id).bind(status),
            Change::Edit(e)=>{
                let normalized=e.email.as_deref().map(normalized_email);
                sqlx::query("UPDATE comments SET author_name=$3,email=$4,normalized_email=$5,website=$6,content=$7,edited_at=greatest(clock_timestamp(),coalesce(edited_at,created_at)+interval '1 microsecond'),
                    notify_on_reply=notify_on_reply AND normalized_email IS NOT DISTINCT FROM $5 WHERE site_id=$1 AND id=$2")
                    .bind(self.id).bind(id).bind(e.name).bind(e.email).bind(normalized).bind(e.website).bind(e.content)
            }
        };
        query.execute(&mut *tx).await?;
        if let Some(event) = event {
            crate::hooks::enqueue(&mut tx, self.id, id, event).await?;
        }
        if may_publish {
            let published = sqlx::query_scalar::<_, Uuid>(
                "UPDATE comments c SET published_at=clock_timestamp()
                WHERE c.site_id=$1 AND (c.id=$2 OR c.root_id=$2) AND c.published_at IS NULL
                AND EXISTS(SELECT FROM visible_comments v WHERE v.site_id=c.site_id AND v.id=c.id)
                RETURNING c.id",
            )
            .bind(self.id)
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
            for visible_id in published {
                crate::jobs::enqueue_mail(&mut tx, self.id, visible_id, false).await?;
            }
        }
        if purge {
            clear_references(&mut tx, self.id, id).await?;
        }
        tx.commit().await
    }
    pub async fn add_rule(
        &self,
        actor: Uuid,
        kind: &str,
        pattern: &str,
        action: &str,
    ) -> Result<Rule> {
        sqlx::query_as("INSERT INTO rules(site_id,kind,pattern,action) SELECT $1,$2,$3,$4 FROM site_members WHERE site_id=$1 AND user_id=$5 AND (role='owner' OR $2 IN ('ip','email')) RETURNING *")
            .bind(self.id).bind(kind).bind(pattern).bind(action).bind(actor).fetch_one(&self.db.pool).await
    }
    pub async fn delete_rule(&self, id: Uuid, actor: Uuid) -> Result<bool> {
        Ok(sqlx::query("DELETE FROM rules WHERE site_id=$1 AND id=$2 AND EXISTS (SELECT FROM site_members m WHERE m.site_id=$1 AND m.user_id=$3 AND (m.role='owner' OR rules.kind IN ('ip','email')))")
            .bind(self.id).bind(id).bind(actor).execute(&self.db.pool).await?.rows_affected()==1)
    }
}

/// Soft markers cannot rely on ON DELETE CASCADE. Forget address-level data for
/// this comment immediately, then trim the orphaned tail of its reply chain.
pub(crate) async fn clear_references(
    tx: &mut sqlx::PgConnection,
    site: Uuid,
    id: Uuid,
) -> Result<()> {
    sqlx::query("DELETE FROM jobs WHERE site_id=$1 AND (payload->>'commentId'=$2 OR payload->>'parentId'=$2)")
        .bind(site).bind(id.to_string()).execute(&mut *tx).await?;
    crate::hooks::enqueue(tx, site, id, "comment.purged").await?;
    sqlx::query("DELETE FROM unsubscriptions WHERE site_id=$1 AND comment_id=$2")
        .bind(site)
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let mut current = Some(id);
    while let Some(target) = current {
        current=sqlx::query_scalar::<_,Option<Uuid>>(
            "DELETE FROM comments c WHERE c.site_id=$1 AND c.id=$2 AND c.purged
             AND NOT EXISTS(SELECT FROM comments r WHERE r.site_id=$1 AND (r.reply_to_id=c.id OR r.root_id=c.id))
             RETURNING c.reply_to_id"
        ).bind(site).bind(target).fetch_optional(&mut *tx).await?.flatten();
    }
    Ok(())
}
