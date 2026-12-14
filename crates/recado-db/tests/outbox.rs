use recado_core::Moderation;
use recado_db::{
    Database, Status,
    comments::{Change, Draft, Edit, Submission},
    jobs::Outcome,
};
use sqlx::PgPool;
use uuid::Uuid;

async fn setup(pool: PgPool) -> (Database, Uuid, Uuid) {
    let db = Database::init(pool.clone()).await.unwrap();
    let owner = db
        .identity("https://issuer.test", "one", "Owner")
        .await
        .unwrap()
        .id;
    let site = db.create_site(owner, "测试博客").await.unwrap().id;
    db.site(site)
        .put_secret(owner, "smtp", b"test-ciphertext")
        .await
        .unwrap();
    (db, site, owner)
}

async fn post(db: &Database, site: Uuid, parent: Option<Uuid>, email: &str, pending: bool) -> Uuid {
    let draft = Draft {
        page_id: "one".into(),
        reply_to_id: parent,
        url: None,
        name: "Guest".into(),
        email: Some(email.into()),
        website: None,
        ip: "192.0.2.2".parse().unwrap(),
        user_agent: None,
        content: format!("私密原文 {}", Uuid::now_v7()),
    };
    match db
        .site(site)
        .submit(
            draft,
            Moderation::Direct,
            pending.then_some(Status::Pending),
        )
        .await
        .unwrap()
    {
        Submission::Accepted(row) => row.id,
        Submission::Duplicate => panic!(),
    }
}

#[sqlx::test(migrations = false)]
async fn notify_once_only_when_first_visible_and_recheck_before_dispatch(pool: PgPool) {
    let (db, site, owner) = setup(pool).await;
    let scope = db.site(site);
    let a = post(&db, site, None, "A@example.org", false).await;
    let b = post(&db, site, Some(a), "b@example.org", true).await;
    assert!(db.claim().await.unwrap().is_none());
    scope
        .change(owner, b, Change::Moderate(Status::Published))
        .await
        .unwrap();
    let job = db.claim().await.unwrap().unwrap();
    assert!(!job.target.contains('@'));
    assert!(!job.payload.to_string().contains("私密原文"));
    let message = scope.email_for(&job).await.unwrap().unwrap();
    assert_eq!(message.recipient, "A@example.org");
    assert_eq!(message.parent_id, Some(a));
    scope.unsubscribe("a@example.org", Some(a)).await.unwrap();
    assert!(scope.email_for(&job).await.unwrap().is_none());
    db.finish(&job, Outcome::Delivered).await.unwrap();
    scope
        .change(owner, b, Change::Moderate(Status::Hidden))
        .await
        .unwrap();
    scope
        .change(owner, b, Change::Moderate(Status::Published))
        .await
        .unwrap();
    post(&db, site, Some(a), "d@example.org", false).await;
    post(&db, site, Some(b), "B@example.org", false).await;
    assert!(db.claim().await.unwrap().is_none());
    post(&db, site, Some(b), "c@example.org", false).await;
    let direct = db.claim().await.unwrap().unwrap();
    assert_eq!(
        scope.email_for(&direct).await.unwrap().unwrap().recipient,
        "b@example.org"
    );
    scope
        .change(
            owner,
            b,
            Change::Edit(Edit {
                content: "改后".into(),
                name: "B".into(),
                email: Some("new@example.org".into()),
                website: None,
            }),
        )
        .await
        .unwrap();
    assert!(scope.email_for(&direct).await.unwrap().is_none());
    scope.unsubscribe("a@example.org", None).await.unwrap();
    let later = post(&db, site, None, "A@example.org", false).await;
    post(&db, site, Some(later), "z@example.org", false).await;
    assert!(db.claim().await.unwrap().is_none());
}

#[sqlx::test(migrations = false)]
async fn admin_preference_and_visitor_share_one_envelope(pool: PgPool) {
    let (db, site, owner) = setup(pool.clone()).await;
    let scope = db.site(site);
    let a = post(&db, site, None, "admin@example.org", false).await;
    let address = db.bind_email(owner, "admin@example.org").await.unwrap();
    scope
        .preferences(owner, true, Some(address.id))
        .await
        .unwrap();
    post(&db, site, Some(a), "other@example.org", false).await;
    let job = db.claim().await.unwrap().unwrap();
    assert!(db.claim().await.unwrap().is_none());
    assert_eq!(
        scope.email_for(&job).await.unwrap().unwrap().recipient,
        "admin@example.org"
    );
    scope.unsubscribe("admin@example.org", None).await.unwrap();
    assert!(scope.email_for(&job).await.unwrap().is_some());
    scope.preferences(owner, false, None).await.unwrap();
    assert!(scope.email_for(&job).await.unwrap().is_none());
    scope
        .preferences(owner, true, Some(address.id))
        .await
        .unwrap();
    let pending = post(&db, site, Some(a), "another@example.org", true).await;
    let review = db.claim().await.unwrap().unwrap();
    assert_eq!(
        scope.email_for(&review).await.unwrap().unwrap().kind,
        "pending"
    );
    scope
        .change(owner, pending, Change::Moderate(Status::Published))
        .await
        .unwrap();
    assert!(scope.email_for(&review).await.unwrap().is_none());
    assert!(db.claim().await.unwrap().is_none());
    assert!(scope.delete(owner, "测试博客").await.unwrap());
    assert_eq!(
        sqlx::query_scalar::<_, i64>("select count(*) from jobs")
            .fetch_one(&pool)
            .await
            .unwrap(),
        0
    );
}

#[sqlx::test(migrations = false)]
async fn lease_fencing_bounded_backoff_and_manual_retry(pool: PgPool) {
    let (db, site, owner) = setup(pool.clone()).await;
    let a = post(&db, site, None, "a@example.org", false).await;
    post(&db, site, Some(a), "b@example.org", false).await;
    let (left, right) = tokio::join!(db.claim(), db.claim());
    let mut jobs = vec![left.unwrap(), right.unwrap()].into_iter().flatten();
    let first = jobs.next().unwrap();
    assert!(jobs.next().is_none());
    let expire = || sqlx::query("UPDATE jobs SET due_at=now()-interval '1 second'").execute(&pool);
    expire().await.unwrap();
    let second = db.claim().await.unwrap().unwrap();
    assert_ne!(first.lease_id, second.lease_id);
    assert!(!db.finish(&first, Outcome::Delivered).await.unwrap());
    assert!(
        db.finish(&second, Outcome::Permanent("invalid"))
            .await
            .unwrap()
    );
    assert_eq!(db.site(site).failures().await.unwrap().len(), 1);
    assert!(!db.site(site).retry(Uuid::now_v7(), first.id).await.unwrap());
    assert!(db.site(site).retry(owner, first.id).await.unwrap());
    for delay in [30, 120, 600, 3600, 21600] {
        let job = db.claim().await.unwrap().unwrap();
        db.finish(&job, Outcome::Temporary("transient"))
            .await
            .unwrap();
        let left = sqlx::query_scalar::<_, f64>(
            "select extract(epoch from due_at-now())::float8 from jobs",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert!(
            (delay as f64 - 2.0..=delay as f64 * 1.11).contains(&left),
            "{delay}: {left}"
        );
        assert!(db.claim().await.unwrap().is_none());
        expire().await.unwrap();
    }
    let last = db.claim().await.unwrap().unwrap();
    assert_eq!(last.attempts, 6);
    db.finish(&last, Outcome::Temporary("transient"))
        .await
        .unwrap();
    expire().await.unwrap();
    assert!(db.claim().await.unwrap().is_none());
    assert_eq!(db.site(site).failures().await.unwrap().len(), 1);
}

#[sqlx::test(migrations = false)]
async fn overdue_cleanup_removes_private_data_and_stale_mail(pool: PgPool) {
    let (db, site, owner) = setup(pool.clone()).await;
    let root = post(&db, site, None, "guest@example.org", false).await;
    let reply = post(&db, site, Some(root), "other@example.org", false).await;
    db.site(site)
        .change(owner, root, Change::Delete)
        .await
        .unwrap();
    db.cleanup().await.unwrap();
    assert!(!db.site(site).discussion(root).await.unwrap().comment.purged);
    sqlx::query("UPDATE comments SET deleted_at=now()-interval '31 days' WHERE id=$1")
        .bind(root)
        .execute(&pool)
        .await
        .unwrap();
    db.cleanup().await.unwrap();
    let c = db.site(site).discussion(root).await.unwrap().comment;
    assert!(c.purged && c.content.is_none() && c.email.is_none());
    assert!(db.site(site).discussion(reply).await.is_ok());
    assert!(db.claim().await.unwrap().is_none());
}

#[sqlx::test(migrations = false)]
async fn replacing_smtp_fences_an_already_resolved_transport(pool: PgPool) {
    let (db, site, owner) = setup(pool).await;
    let scope = db.site(site);
    let root = post(&db, site, None, "a@example.org", false).await;
    post(&db, site, Some(root), "b@example.org", false).await;
    let first = db.claim().await.unwrap().unwrap();
    let old = scope.secret("smtp").await.unwrap().unwrap();
    assert_eq!(old, b"test-ciphertext");
    // Change the site after the worker has resolved its old transport and
    // before the final authorization query just ahead of network delivery.
    scope
        .put_secret(owner, "smtp", b"replacement")
        .await
        .unwrap();
    assert!(scope.email_for(&first).await.unwrap().is_none());
    assert!(!db.finish(&first, Outcome::Delivered).await.unwrap());
    let next = db.claim().await.unwrap().unwrap();
    assert_eq!(first.id, next.id);
    assert_ne!(first.lease_id, next.lease_id);
    assert_eq!(scope.secret("smtp").await.unwrap().unwrap(), b"replacement");
    assert_eq!(
        scope.email_for(&next).await.unwrap().unwrap().recipient,
        "a@example.org"
    );
}

#[sqlx::test(migrations = false)]
async fn approving_a_reply_in_a_hidden_thread_notifies_once_when_visible(pool: PgPool) {
    let (db, site, owner) = setup(pool.clone()).await;
    let scope = db.site(site);
    let root = post(&db, site, None, "a@example.org", false).await;
    let reply = post(&db, site, Some(root), "b@example.org", true).await;
    scope
        .change(owner, root, Change::Moderate(Status::Hidden))
        .await
        .unwrap();
    scope
        .change(owner, reply, Change::Moderate(Status::Published))
        .await
        .unwrap();
    assert!(db.claim().await.unwrap().is_none());
    assert!(
        sqlx::query_scalar::<_, bool>("SELECT published_at IS NULL FROM comments WHERE id=$1")
            .bind(reply)
            .fetch_one(&pool)
            .await
            .unwrap()
    );
    scope
        .change(owner, root, Change::Moderate(Status::Published))
        .await
        .unwrap();
    let job = db.claim().await.unwrap().unwrap();
    assert_eq!(
        scope.email_for(&job).await.unwrap().unwrap().parent_id,
        Some(root)
    );
    db.finish(&job, Outcome::Delivered).await.unwrap();
    scope
        .change(owner, root, Change::Moderate(Status::Hidden))
        .await
        .unwrap();
    scope
        .change(owner, root, Change::Moderate(Status::Published))
        .await
        .unwrap();
    assert!(db.claim().await.unwrap().is_none());
}
