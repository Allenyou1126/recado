use recado_db::{Database, Role};
use sqlx::PgPool;
use uuid::Uuid;

#[sqlx::test(migrations = false)]
async fn maintenance_is_compatible_with_site_foreign_key_checks(pool: PgPool) {
    use recado_db::privacy::{PrivacyAction, PrivacyRequest};
    let db = Database::init(pool.clone()).await.unwrap();
    let user = db
        .identity("https://example.test", "alice", "Alice")
        .await
        .unwrap();
    let site = db.create_site(user.id, "site").await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    // An in-flight moderation transaction enqueuing a webhook holds this lock.
    sqlx::query("SELECT id FROM sites WHERE id=$1 FOR KEY SHARE")
        .bind(site.id)
        .execute(&mut *tx)
        .await
        .unwrap();
    let scope = db.site(site.id);
    let preview = scope.privacy(
        user.id,
        PrivacyRequest {
            action: PrivacyAction::Clear,
            device: true,
            location: true,
            token: None,
            confirmation: None,
        },
    );
    let preview = tokio::time::timeout(std::time::Duration::from_secs(2), preview)
        .await
        .expect("must not wait for FK locks")
        .unwrap();
    let apply = scope.privacy(
        user.id,
        PrivacyRequest {
            action: PrivacyAction::Clear,
            device: true,
            location: true,
            token: preview.token,
            confirmation: Some("site".into()),
        },
    );
    tokio::time::timeout(std::time::Duration::from_secs(2), apply)
        .await
        .expect("must not wait for FK locks")
        .unwrap();
    tx.rollback().await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn migrations_are_repeatable_and_site_boundaries_survive_removal(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    Database::init(pool.clone()).await.unwrap();
    let a = db
        .identity("https://issuer.test", "a", "Alice")
        .await
        .unwrap();
    let b = db
        .identity("https://issuer.test", "b", "Bob")
        .await
        .unwrap();
    assert_eq!(
        db.identity("https://issuer.test", "a", "Renamed")
            .await
            .unwrap()
            .id,
        a.id
    );
    assert_ne!(
        db.identity("https://other.test", "a", "Alice")
            .await
            .unwrap()
            .id,
        a.id
    );
    let blog = db.create_site(a.id, "Blog").await.unwrap();
    let docs = db.create_site(a.id, "Docs").await.unwrap();
    assert_eq!(blog.id.get_version_num(), 7);
    assert_eq!(
        db.site(blog.id).role(a.id).await.unwrap(),
        Some(Role::Owner)
    );
    assert_eq!(db.site(blog.id).role(b.id).await.unwrap(), None);
    assert!(
        sqlx::query("insert into site_members(site_id,user_id,role) values($1,$2,'owner')")
            .bind(blog.id)
            .bind(b.id)
            .execute(&pool)
            .await
            .is_err()
    );
    let root = insert(&pool, blog.id, "/", None, None).await.unwrap();
    let second = insert(&pool, blog.id, "/", Some(root), Some(root))
        .await
        .unwrap();
    insert(&pool, blog.id, "/", Some(root), Some(second))
        .await
        .unwrap();
    assert!(
        insert(&pool, docs.id, "/", Some(root), Some(root))
            .await
            .is_err()
    );
    assert!(
        insert(&pool, blog.id, "/2", Some(root), Some(root))
            .await
            .is_err()
    );
    assert!(
        insert(&pool, blog.id, "/", Some(second), Some(second))
            .await
            .is_err()
    );
    let unrelated = insert(&pool, blog.id, "/", None, None).await.unwrap();
    assert!(
        insert(&pool, blog.id, "/", Some(root), Some(unrelated))
            .await
            .is_err()
    );
    insert(&pool, docs.id, "/", None, None).await.unwrap();
    assert!(!db.site(blog.id).delete(b.id, "Blog").await.unwrap());
    assert!(!db.site(blog.id).delete(a.id, "Docs").await.unwrap());
    assert!(db.site(blog.id).delete(a.id, "Blog").await.unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, Uuid>("select site_id from comments")
            .fetch_all(&pool)
            .await
            .unwrap(),
        [docs.id]
    );
    assert_eq!(
        db.site(docs.id).role(a.id).await.unwrap(),
        Some(Role::Owner)
    );
}

async fn insert(
    pool: &PgPool,
    site: Uuid,
    page: &str,
    root: Option<Uuid>,
    target: Option<Uuid>,
) -> sqlx::Result<Uuid> {
    sqlx::query_scalar("insert into comments(site_id,page_id,author_name,content,root_id,reply_to_id) values($1,$2,'guest','test',$3,$4) returning id")
 .bind(site).bind(page).bind(root).bind(target).fetch_one(pool).await
}

#[sqlx::test(migrations = false)]
async fn one_owner_even_after_transaction_and_unique_bindings(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    let a = db.identity("idp", "1", "one").await.unwrap();
    let b = db.identity("idp", "2", "two").await.unwrap();
    let s = db.create_site(a.id, "Blog").await.unwrap();
    assert!(
        sqlx::query("delete from site_members where site_id=$1")
            .bind(s.id)
            .execute(&pool)
            .await
            .is_err()
    );
    db.bind_email(a.id, "  A+tag@Example.test ").await.unwrap();
    assert!(db.bind_email(b.id, "a+tag@example.test").await.is_err());
    db.bind_email(b.id, "a@example.test").await.unwrap();
}
