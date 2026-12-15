//! Transactional notification outbox. No transport I/O inside a transaction.
use crate::{
    Database, Scoped,
    comments::write::clear_references,
    schema::{Job, JobState},
};
use sqlx::{FromRow, PgConnection, Result};
use uuid::Uuid;

pub enum Outcome {
    Delivered,
    Temporary(&'static str),
    Permanent(&'static str),
}

#[derive(FromRow)]
pub struct Email {
    pub recipient: String,
    pub parent_id: Option<Uuid>,
    pub original: Option<String>,
    pub name: String,
    pub content: String,
    pub url: Option<String>,
    pub kind: String,
}

pub(crate) async fn enqueue_mail(
    tx: &mut PgConnection,
    site: Uuid,
    id: Uuid,
    created: bool,
) -> Result<()> {
    // One envelope per normalized address, even if a member also wrote the parent.
    sqlx::query(
        "INSERT INTO jobs (site_id,event_id,channel,target,payload)
        SELECT site_id,$3,'email',encode(sha256(convert_to(address,'UTF8')),'hex'),
          jsonb_build_object('commentId',comment_id,'event',event,
            'parentId',max(parent_id::text),'memberId',max(member_id::text))
        FROM mail_candidates m
        WHERE site_id=$1 AND comment_id=$2 AND ($4 OR parent_id IS NOT NULL)
          AND NOT EXISTS (SELECT FROM import_ids WHERE site_id=$1 AND comment_id=$2)
          AND EXISTS (SELECT FROM site_secrets WHERE site_id=$1 AND kind='smtp')
        GROUP BY site_id,comment_id,event,address",
    )
    .bind(site)
    .bind(id)
    .bind(Uuid::now_v7())
    .bind(created)
    .execute(tx)
    .await?;
    Ok(())
}

impl Database {
    /// due_at is the next retry time or, while running, the lease deadline.
    pub async fn claim(&self) -> Result<Option<Job>> {
        sqlx::query_as("WITH available AS (
          SELECT id FROM jobs WHERE state IN ('pending','running') AND due_at<=now() AND attempts<6
          ORDER BY due_at,id FOR UPDATE SKIP LOCKED LIMIT 1)
          UPDATE jobs j SET state='running',lease_id=uuidv7(),due_at=now()+interval '90 seconds',attempts=attempts+1
          FROM available a WHERE j.id=a.id RETURNING j.*").fetch_optional(&self.pool).await
    }
    pub async fn finish(&self, j: &Job, outcome: Outcome) -> Result<bool> {
        let delay = [30, 120, 600, 3600, 21600]
            .get((j.attempts - 1) as usize)
            .copied();
        let (state, code) = match outcome {
            Outcome::Delivered => (JobState::Succeeded, None),
            Outcome::Temporary(code) if delay.is_some() => (JobState::Pending, Some(code)),
            Outcome::Permanent(code) | Outcome::Temporary(code) => (JobState::Failed, Some(code)),
        };
        let result = sqlx::query(
            "UPDATE jobs SET state=$3,lease_id=NULL,last_error=$4,
            finished_at=CASE WHEN $3='pending' THEN NULL ELSE now() END,
            due_at=now()+make_interval(secs=>$5::int*(1+random()*0.1))
            WHERE id=$1 AND lease_id=$2 AND state='running'",
        )
        .bind(j.id)
        .bind(j.lease_id)
        .bind(state)
        .bind(code)
        .bind(delay.unwrap_or(0))
        .execute(&self.pool)
        .await?;
        Ok(result.rows_affected() == 1)
    }
    pub async fn cleanup(&self) -> Result<()> {
        let mut tx = self.begin().await?;
        for stmt in [
            "DELETE FROM sessions WHERE expires_at<=now()",
            "DELETE FROM invites WHERE expires_at<=now()",
            "DELETE FROM jobs WHERE (state='succeeded' AND finished_at<now()-interval '24 hours') OR (state='failed' AND finished_at<now()-interval '30 days')",
            "UPDATE jobs SET state='failed',last_error='LEASE_EXPIRED',finished_at=now(),lease_id=NULL WHERE state='running' AND attempts>=6 AND due_at<=now()",
        ] {
            sqlx::query(stmt).execute(&mut *tx).await?;
        }
        let due=sqlx::query_as::<_,(Uuid,Uuid)>("SELECT c.site_id,c.id FROM comments c JOIN sites s ON s.id=c.site_id
           WHERE NOT c.purged AND c.deleted_at<=now()-make_interval(days=>coalesce((s.settings->>'retentionDays')::int,30))
           ORDER BY c.deleted_at LIMIT 100 FOR UPDATE OF c SKIP LOCKED").fetch_all(&mut *tx).await?;
        for (site, id) in due {
            sqlx::query("UPDATE comments SET author_name=NULL,email=NULL,normalized_email=NULL,website=NULL,ip=NULL,user_agent=NULL,device=NULL,location=NULL,content=NULL,url=NULL,purged=true,notify_on_reply=false WHERE site_id=$1 AND id=$2")
                .bind(site).bind(id).execute(&mut *tx).await?;
            clear_references(&mut tx, site, id).await?;
        }
        tx.commit().await
    }
}
impl Scoped<'_> {
    pub async fn put_secret(&self, actor: Uuid, kind: &str, ciphertext: &[u8]) -> Result<()> {
        let mut tx = self.db.begin().await?;
        sqlx::query_scalar::<_,Uuid>("INSERT INTO site_secrets(site_id,kind,ciphertext) SELECT id,$3,$4 FROM sites WHERE id=$1 AND owner_id=$2
          ON CONFLICT(site_id,kind) DO UPDATE SET ciphertext=EXCLUDED.ciphertext RETURNING site_id")
             .bind(self.id).bind(actor).bind(kind).bind(ciphertext).fetch_one(&mut *tx).await?;
        if kind == "smtp" {
            // Invalidate any worker that may already have resolved the previous
            // SMTP server. The final authorization query checks the lease after
            // DNS; only a fresh claim may deliver using the new secret.
            sqlx::query("UPDATE jobs SET state='pending',lease_id=NULL,due_at=now(),attempts=greatest(0,attempts-1)
                WHERE site_id=$1 AND channel='email' AND state='running'")
                .bind(self.id).execute(&mut *tx).await?;
        }
        tx.commit().await
    }
    pub async fn secret(&self, kind: &str) -> Result<Option<Vec<u8>>> {
        sqlx::query_scalar("SELECT ciphertext FROM site_secrets WHERE site_id=$1 AND kind=$2")
            .bind(self.id)
            .bind(kind)
            .fetch_optional(&self.db.pool)
            .await
    }
    pub async fn remove_secret(&self, actor: Uuid, kind: &str) -> Result<bool> {
        let mut tx = self.db.begin().await?;
        let removed=sqlx::query("DELETE FROM site_secrets WHERE site_id=$1 AND kind=$3 AND EXISTS(SELECT FROM sites WHERE id=$1 AND owner_id=$2)")
            .bind(self.id).bind(actor).bind(kind).execute(&mut *tx).await?.rows_affected()==1;
        if kind == "smtp" && removed {
            sqlx::query(
                "DELETE FROM jobs WHERE site_id=$1 AND channel='email' AND state<>'succeeded'",
            )
            .bind(self.id)
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(removed)
    }
    pub async fn unsubscribe(&self, address: &str, comment: Option<Uuid>) -> Result<()> {
        let mut tx = self.db.begin().await?;
        merge_optout(&mut tx, self.id, address, comment).await?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn email_for(&self, job: &Job) -> Result<Option<Email>> {
        // Both scope and recipient authorization must still match the original event.
        sqlx::query_as("SELECT m.recipient,m.parent_id,m.original,c.author_name AS name,c.content,c.url,
            CASE WHEN m.parent_id IS NOT NULL THEN 'reply' ELSE m.event END AS kind
            FROM jobs j JOIN mail_candidates m ON m.site_id=j.site_id AND m.comment_id=(j.payload->>'commentId')::uuid
            JOIN comments c ON c.id=m.comment_id
            WHERE j.id=$1 AND j.site_id=$2 AND j.state='running' AND j.lease_id=$3 AND j.due_at>now()
            AND j.channel='email' AND m.event=j.payload->>'event'
            AND (m.parent_id::text=j.payload->>'parentId' OR m.member_id::text=j.payload->>'memberId')
            AND j.target=encode(sha256(convert_to(m.address,'UTF8')),'hex')
            ORDER BY m.parent_id NULLS LAST LIMIT 1")
            .bind(job.id).bind(self.id).bind(job.lease_id).fetch_optional(&self.db.pool).await
    }
    pub async fn failures(&self) -> Result<Vec<Job>> {
        sqlx::query_as("SELECT * FROM jobs WHERE site_id=$1 AND state='failed' ORDER BY finished_at DESC LIMIT 100")
            .bind(self.id).fetch_all(&self.db.pool).await
    }
    pub async fn over_mail_quota(&self, target: &str) -> Result<bool> {
        sqlx::query_scalar("SELECT count(*)>=10 FROM jobs WHERE site_id=$1 AND channel='email' AND target=$2 AND state='succeeded' AND finished_at>now()-interval '1 hour'")
            .bind(self.id).bind(target).fetch_one(&self.db.pool).await
    }
    pub async fn retry(&self, actor: Uuid, id: Uuid) -> Result<bool> {
        Ok(sqlx::query("UPDATE jobs SET state='pending',attempts=0,due_at=now(),finished_at=NULL,last_error=NULL
            WHERE site_id=$1 AND id=$2 AND state='failed' AND EXISTS(SELECT FROM sites WHERE id=$1 AND owner_id=$3)")
            .bind(self.id).bind(id).bind(actor).execute(&self.db.pool).await?.rows_affected()==1)
    }
}

/// Take a row lock in the same statement as the insert. If purge won the
/// race, a stale link must succeed without reintroducing an email address.
pub(crate) async fn merge_optout(
    tx: &mut PgConnection,
    site: Uuid,
    address: &str,
    comment: Option<Uuid>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO unsubscriptions(site_id,normalized_email,comment_id)
                 SELECT $1,$2,$3 WHERE $3::uuid IS NULL OR EXISTS (
                   SELECT FROM comments WHERE site_id=$1 AND id=$3 AND NOT purged FOR SHARE
                 ) ON CONFLICT DO NOTHING",
    )
    .bind(site)
    .bind(recado_core::normalized_email(address))
    .bind(comment)
    .execute(tx)
    .await?;
    Ok(())
}
