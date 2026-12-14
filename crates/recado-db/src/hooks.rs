use crate::{
    Scoped, Status,
    schema::{Job, Webhook},
};
use serde_json::Value;
use sqlx::{PgConnection, Result};
use uuid::Uuid;

impl Status {
    pub fn event(self) -> &'static str {
        match self {
            Self::Pending => "comment.pending",
            Self::Published => "comment.published",
            Self::Hidden => "comment.hidden",
            Self::Spam => "comment.spam",
        }
    }
}

/// Capture the event and its nonprivate snapshot before commit. Private fields
/// are never persisted to jobs, and are read only on authorized delivery.
pub(crate) async fn enqueue(
    tx: &mut PgConnection,
    site: Uuid,
    comment: Uuid,
    event: &str,
) -> Result<()> {
    sqlx::query("INSERT INTO jobs(site_id,event_id,channel,target,payload)
        SELECT w.site_id,$4,'webhook',w.id::text,
          jsonb_build_object('commentId',c.id,'event',$3::text,'occurredAt',statement_timestamp(),
           'revision',extract(epoch from coalesce(c.edited_at,c.created_at)),
          'sensitive',w.sensitive,'comment',CASE WHEN $3='comment.purged' THEN jsonb_build_object('id',c.id)
          ELSE jsonb_build_object('id',c.id,'pageId',c.page_id,'url',c.url,'rootId',c.root_id,
            'replyToId',c.reply_to_id,'content',c.content,'status',c.status,
            'author',jsonb_build_object('name',c.author_name,'website',c.website)) END)
        FROM webhooks w JOIN comments c ON c.site_id=w.site_id AND c.id=$2
        WHERE w.site_id=$1 AND w.enabled AND $3=ANY(w.events)")
        .bind(site).bind(comment).bind(event).bind(Uuid::now_v7()).execute(tx).await?;
    Ok(())
}

impl Scoped<'_> {
    pub async fn hooks(&self) -> Result<Vec<Webhook>> {
        sqlx::query_as("SELECT * FROM webhooks WHERE site_id=$1 ORDER BY id")
            .bind(self.id)
            .fetch_all(&self.db.pool)
            .await
    }
    pub async fn add_hook(&self, actor: Uuid, hook: &Webhook) -> Result<()> {
        sqlx::query_scalar::<_, Uuid>(
            "INSERT INTO webhooks(id,site_id,url,ciphertext,events,sensitive,enabled)
          SELECT $3,id,$4,$5,$6,$7,$8 FROM sites WHERE id=$1 AND owner_id=$2 RETURNING id",
        )
        .bind(self.id)
        .bind(actor)
        .bind(hook.id)
        .bind(&hook.url)
        .bind(&hook.ciphertext)
        .bind(&hook.events)
        .bind(hook.sensitive)
        .bind(hook.enabled)
        .fetch_one(&self.db.pool)
        .await?;
        Ok(())
    }
    pub async fn update_hook(&self, actor: Uuid, hook: &Webhook) -> Result<()> {
        // A new destination must get its own signing key and cannot inherit old messages.
        sqlx::query_scalar::<_,Uuid>("UPDATE webhooks w SET events=$5,sensitive=$6,enabled=$7 FROM sites s
          WHERE w.site_id=$1 AND s.id=w.site_id AND s.owner_id=$2 AND w.id=$3 AND w.url=$4 RETURNING w.id")
            .bind(self.id).bind(actor).bind(hook.id).bind(&hook.url).bind(&hook.events).bind(hook.sensitive).bind(hook.enabled).fetch_one(&self.db.pool).await?;
        Ok(())
    }
    pub async fn remove_hook(&self, actor: Uuid, id: Uuid) -> Result<()> {
        let mut tx = self.db.begin().await?;
        sqlx::query_scalar::<_,Uuid>("DELETE FROM webhooks w USING sites s WHERE w.site_id=$1 AND w.id=$2 AND w.site_id=s.id AND s.owner_id=$3 RETURNING w.id")
            .bind(self.id).bind(id).bind(actor).fetch_one(&mut *tx).await?;
        sqlx::query("DELETE FROM jobs WHERE site_id=$1 AND channel='webhook' AND target=$2")
            .bind(self.id)
            .bind(id.to_string())
            .execute(&mut *tx)
            .await?;
        tx.commit().await
    }
    pub async fn hook_for(&self, job: &Job) -> Result<Option<Webhook>> {
        sqlx::query_as("SELECT w.* FROM webhooks w JOIN jobs j ON j.site_id=w.site_id AND j.target=w.id::text
            WHERE j.id=$1 AND j.site_id=$2 AND j.lease_id=$3 AND j.state='running' AND j.due_at>now()
              AND w.enabled AND (j.payload->>'event')=ANY(w.events) AND j.channel='webhook'")
            .bind(job.id).bind(self.id).bind(job.lease_id).fetch_optional(&self.db.pool).await
    }
    pub async fn hook_body(&self, job: &Job) -> Result<Option<Value>> {
        sqlx::query_scalar("SELECT jsonb_build_object('id',j.event_id,'type',j.payload->>'event','version',1,
            'occurredAt',j.payload->>'occurredAt','site',jsonb_build_object('id',s.id,'name',s.name),
            'data',jsonb_build_object('comment',CASE WHEN w.sensitive AND (j.payload->>'sensitive')::boolean
              AND j.payload->>'event'<>'comment.purged' AND NOT c.purged
              AND (j.payload->>'revision')::numeric=extract(epoch from coalesce(c.edited_at,c.created_at))
              THEN jsonb_set(j.payload->'comment','{author,email}',coalesce(to_jsonb(c.email),'null'))
                ||jsonb_build_object('ip',host(c.ip),'userAgent',c.user_agent)
              ELSE j.payload->'comment' END))
            FROM jobs j JOIN sites s ON j.site_id=s.id JOIN webhooks w ON w.site_id=s.id AND w.id::text=j.target
            LEFT JOIN comments c ON c.site_id=s.id AND c.id=(j.payload->>'commentId')::uuid
            WHERE j.site_id=$1 AND j.id=$2 AND j.lease_id=$3 AND j.state='running' AND j.due_at>now()
              AND w.enabled AND (j.payload->>'event')=ANY(w.events) AND j.channel='webhook'")
           .bind(self.id).bind(job.id).bind(job.lease_id).fetch_optional(&self.db.pool).await
    }
}
