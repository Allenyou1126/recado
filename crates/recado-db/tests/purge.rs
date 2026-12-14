use recado_db::{Database, comments::Change};
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = false)]
async fn purging_retains_only_required_references_and_site_wide_opt_out(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    let user = db
        .identity("https://example.test", "test", "Owner")
        .await
        .unwrap();
    let id = db.create_site(user.id, "Purge").await.unwrap().id;
    let site = db.site(id);
    let root:Uuid=sqlx::query_scalar("INSERT INTO comments (site_id,status,author_name,content,email,normalized_email,ip,user_agent,page_id,deleted_at) VALUES ($1,'published','Alice','original','a@x.test','a@x.test','192.0.2.1','UA','page',now()) RETURNING id").bind(id).fetch_one(&pool).await.unwrap();
    let reply:Uuid=sqlx::query_scalar("INSERT INTO comments (site_id,status,author_name,content,root_id,reply_to_id,page_id) VALUES ($1,'published','Bob','hello',$2,$2,'page') RETURNING id").bind(id).bind(root).fetch_one(&pool).await.unwrap();
    sqlx::query("INSERT INTO unsubscriptions VALUES ($1,'a@x.test',$2), ($1,'b@x.test',NULL)")
        .bind(id)
        .bind(root)
        .execute(&pool)
        .await
        .unwrap();
    site.change(user.id, root, Change::Purge).await.unwrap();
    let marker = site.discussion(root).await.unwrap().comment;
    assert!(
        marker.purged && marker.content.is_none() && marker.email.is_none() && marker.ip.is_none()
    );
    assert!(site.discussion(reply).await.unwrap().target_unavailable);
    // Links in old mail should work idempotently without resurrecting addresses.
    site.unsubscribe("a@x.test", Some(root)).await.unwrap();
    let optouts: Vec<String> = sqlx::query_scalar("SELECT normalized_email FROM unsubscriptions")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(optouts, ["b@x.test"]);
    assert!(site.change(user.id, root, Change::Restore).await.is_err());
    site.change(user.id, reply, Change::Delete).await.unwrap();
    site.change(user.id, reply, Change::Purge).await.unwrap();
    site.unsubscribe("a@x.test", Some(root)).await.unwrap();
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM comments")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}
