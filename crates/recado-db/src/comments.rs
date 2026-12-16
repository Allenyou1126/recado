//! All public projections share the visibility rules in 0002_visibility.sql.
pub(crate) mod write;
use crate::{
    Role, Scoped, Status,
    schema::{Comment, Rule},
};
use sqlx::{FromRow, Postgres, QueryBuilder, Result};
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;
pub use write::{Change, Draft, Edit, Submission};

#[derive(FromRow)]
pub struct Discussion {
    #[sqlx(flatten)]
    pub comment: Comment,
    pub member_role: Option<Role>,
    pub member_label: Option<String>,
    pub target_unavailable: bool,
    pub public_device: bool,
    pub public_location: bool,
}
#[derive(FromRow, serde::Serialize)]
#[cfg_attr(feature = "schemars", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Count {
    pub page_id: String,
    pub root_count: i64,
    pub total_count: i64,
}
pub struct Page {
    pub limit: i64,
    pub oldest: bool,
    pub after: Option<(OffsetDateTime, Uuid)>,
}
impl Page {
    fn finish(&self, b: &mut QueryBuilder<'_, Postgres>) {
        if let Some((time, id)) = self.after {
            b.push(if self.oldest {
                " AND (created_at,id) > ("
            } else {
                " AND (created_at,id) < ("
            })
            .push_bind(time)
            .push(",")
            .push_bind(id)
            .push(")");
        }
        b.push(if self.oldest {
            " ORDER BY created_at,id"
        } else {
            " ORDER BY created_at DESC,id DESC"
        })
        .push(" LIMIT ")
        .push_bind(self.limit + 1);
    }
}

pub enum Feed<'a> {
    Roots(&'a str),
    Replies(Uuid),
    Latest { include_replies: bool },
}
pub struct Filter {
    pub page: Page,
    pub q: Option<String>,
    pub status: Option<Status>,
    pub deleted: bool,
    pub page_id: Option<String>,
}

impl Scoped<'_> {
    pub async fn discussion(&self, id: Uuid) -> Result<Discussion> {
        sqlx::query_as("SELECT * FROM discussion_rows WHERE site_id=$1 AND id=$2")
            .bind(self.id)
            .bind(id)
            .fetch_one(&self.db.pool)
            .await
    }
    pub async fn feed(&self, feed: Feed<'_>, page: &Page) -> Result<Vec<Discussion>> {
        let mut b = QueryBuilder::new("SELECT * FROM discussion_rows WHERE site_id=");
        b.push_bind(self.id);
        match feed {
            Feed::Roots(key) => {
                b.push(" AND root_id IS NULL AND page_id=").push_bind(key);
            }
            Feed::Replies(id) => {
                b.push(" AND root_id=").push_bind(id);
            }
            Feed::Latest { include_replies } => {
                b.push(" AND deleted_at IS NULL");
                if !include_replies {
                    b.push(" AND root_id IS NULL");
                }
            }
        }
        page.finish(&mut b);
        b.build_query_as().fetch_all(&self.db.pool).await
    }
    // A bounded index scan per root, without a round trip per thread.
    pub async fn previews(
        &self,
        ids: &[Uuid],
        page: &Page,
    ) -> Result<HashMap<Uuid, Vec<Discussion>>> {
        let mut b = QueryBuilder::new("SELECT r.* FROM unnest(");
        b.push_bind(ids).push("::uuid[]) AS roots(root) CROSS JOIN LATERAL (SELECT * FROM discussion_rows WHERE site_id=")
            .push_bind(self.id).push(" AND root_id=roots.root");
        page.finish(&mut b);
        b.push(") r ORDER BY r.root_id,").push(if page.oldest {
            "r.created_at,r.id"
        } else {
            "r.created_at DESC,r.id DESC"
        });
        let mut out = HashMap::new();
        for row in b
            .build_query_as::<Discussion>()
            .fetch_all(&self.db.pool)
            .await?
        {
            out.entry(row.comment.thread_id)
                .or_insert_with(Vec::new)
                .push(row);
        }
        Ok(out)
    }
    pub async fn counts(&self, keys: &[String]) -> Result<Vec<Count>> {
        sqlx::query_as!(Count,r#"SELECT k.page_id AS "page_id!", count(v.id) FILTER(WHERE v.root_id IS NULL) AS "root_count!", count(v.id) AS "total_count!"
          FROM unnest($2::text[]) WITH ORDINALITY AS k(page_id,ord)
          LEFT JOIN visible_comments v ON v.site_id=$1 AND v.page_id=k.page_id GROUP BY k.ord,k.page_id ORDER BY k.ord"#,self.id,keys)
          .fetch_all(&self.db.pool).await
    }
    pub async fn search(&self, f: &Filter) -> Result<Vec<Comment>> {
        let mut b = QueryBuilder::new("SELECT * FROM comments WHERE NOT purged AND site_id=");
        b.push_bind(self.id).push(if f.deleted {
            " AND deleted_at IS NOT NULL"
        } else {
            " AND deleted_at IS NULL"
        });
        if let Some(s) = f.status {
            b.push(" AND status=").push_bind(s);
        }
        if let Some(key) = &f.page_id {
            b.push(" AND page_id=").push_bind(key);
        }
        if let Some(q) = &f.q {
            let needle = format!(
                "%{}%",
                q.replace('\\', "\\\\")
                    .replace('%', "\\%")
                    .replace('_', "\\_")
            );
            b.push(" AND concat_ws(' ',content,author_name,email) ILIKE ")
                .push_bind(needle);
        }
        f.page.finish(&mut b);
        b.build_query_as().fetch_all(&self.db.pool).await
    }
    pub async fn rules(&self) -> Result<Vec<Rule>> {
        sqlx::query_as!(
            Rule,
            "SELECT * FROM rules WHERE site_id=$1 ORDER BY id",
            self.id
        )
        .fetch_all(&self.db.pool)
        .await
    }
}
