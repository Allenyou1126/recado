use recado_core::Moderation;
use recado_db::{
    Database, Status,
    comments::{Change, Draft, Edit, Submission},
};
use serde_json::{Value, json};
use sqlx::{ConnectOptions, PgPool};
use std::{
    io::Write,
    process::{Command, Output, Stdio},
};
use uuid::Uuid;

fn pipe(mut cmd: Command, input: &Value) -> Output {
    let mut child = cmd
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(&serde_json::to_vec(input).unwrap())
        .unwrap();
    child.wait_with_output().unwrap()
}
fn cli(pool: &PgPool, site: Uuid, action: &str, flags: &[&str], input: &Value, ok: bool) -> Value {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_recado"));
    cmd.env_clear()
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .args([action, "--site", &site.to_string()])
        .args(flags);
    let output = pipe(cmd, input);
    assert_eq!(
        output.status.success(),
        ok,
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    if action == "export" {
        assert!(String::from_utf8_lossy(&output.stderr).contains("邮箱"))
    }
    serde_json::from_slice(&output.stdout).expect("one machine-readable JSON document")
}
fn waline() -> Value {
    let mut cmd = Command::new("node");
    cmd.args([
        "../../tools/waline-migration/cli.mjs",
        "--source",
        "original-blog",
        "--include-network",
        "--map",
        "../../tools/waline-migration/test/map.json",
    ]);
    let mut comments = vec![];
    for (id, pid, content, status) in [
        (3, Some(2), "[@Bob](#2): **Hi**", "approved"),
        (1, None, "first", "approved"),
        (2, Some(1), "second", "approved"),
        (4, None, "hold", "waiting"),
        (5, None, "junk", "spam"),
    ] {
        comments.push(json!({"objectId":id,"pid":pid,"rid":pid.map(|_|1),"url":"/old/","insertedAt":"2025-05-02T13:05:03+08:00","status":status,"nick":"Bob","mail":"a@example.org","ip":"192.0.2.5","ua":"Example Browser","comment":content}));
    }
    let result = pipe(
        cmd,
        &json!({"type":"waline","version":1,"data":{"Comment":comments}}),
    );
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    serde_json::from_slice(&result.stdout).unwrap()
}
async fn count(pool: &PgPool, table: &str) -> i64 {
    sqlx::query_scalar(&format!("SELECT count(*) FROM {table}"))
        .fetch_one(pool)
        .await
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn waline_to_two_sites_without_notifications_or_data_loss(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    let owner = db
        .identity("https://provider.test", "123", "Owner")
        .await
        .unwrap()
        .id;
    let site = db.create_site(owner, "原站").await.unwrap().id;
    let scope = db.site(site);
    scope
        .put_secret(owner, "smtp", b"do-not-export")
        .await
        .unwrap();
    scope
        .add_rule(owner, "keyword", "blocked", "review")
        .await
        .unwrap();
    let file = waline();
    let preview = cli(&pool, site, "import", &["--dry-run"], &file, true);
    assert_eq!(preview["added"], 5);
    assert_eq!(preview["pages"]["post-1"], 5);
    assert_eq!(count(&pool, "comments").await, 0);
    assert_eq!(count(&pool, "import_ids").await, 0);
    let report = cli(&pool, site, "import", &[], &file, true);
    assert_eq!(report["added"], 5);
    assert_eq!(
        report["statuses"],
        json!({"published":3,"pending":1,"spam":1})
    );
    let rows = scope.counts(&["post-1".into()]).await.unwrap();
    assert_eq!((rows[0].root_count, rows[0].total_count), (1, 3));
    let (root, reply, leaf): (Uuid, Uuid, Uuid) =
        sqlx::query_as("SELECT root_id,reply_to_id,id FROM comments WHERE content='@Bob: **Hi**'")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_ne!(root, reply);
    assert_eq!(
        scope.discussion(reply).await.unwrap().comment.reply_to_id,
        Some(root)
    );
    assert!(
        !scope
            .discussion(leaf)
            .await
            .unwrap()
            .comment
            .notify_on_reply
    );
    scope
        .change(
            owner,
            root,
            Change::Edit(Edit {
                content: "edited locally".into(),
                name: "Bob".into(),
                email: Some("a@example.org".into()),
                website: None,
            }),
        )
        .await
        .unwrap();
    let repeated = cli(&pool, site, "import", &[], &file, true);
    assert_eq!(repeated["added"], 0);
    assert_eq!(repeated["skipped"], 5);
    assert_eq!(
        scope
            .discussion(root)
            .await
            .unwrap()
            .comment
            .content
            .as_deref(),
        Some("edited locally")
    );
    scope.unsubscribe("later@example.org", None).await.unwrap();
    scope
        .unsubscribe("b@example.org", Some(leaf))
        .await
        .unwrap();
    let simple = cli(&pool, site, "export", &[], &Value::Null, true);
    assert_eq!(simple["comments"].as_array().unwrap().len(), 4);
    for s in [
        "Example Browser",
        "192.0.2.5",
        "do-not-export",
        "blocked",
        "junk",
    ] {
        assert!(!simple.to_string().contains(s))
    }
    let mut full = cli(
        &pool,
        site,
        "export",
        &[
            "--include-network",
            "--include-spam",
            "--include-deleted",
            "--include-settings",
            "--include-rules",
        ],
        &Value::Null,
        true,
    );
    assert_eq!(full["comments"][0]["ip"], "192.0.2.5");
    assert_eq!(full["comments"][0]["createdAt"], "2025-05-02T05:05:03Z");
    assert!(!full.to_string().contains("do-not-export"));
    let site2 = db.create_site(owner, "副本").await.unwrap().id;
    let target = db.site(site2);
    target.put_secret(owner, "smtp", b"fixture").await.unwrap();
    cli(
        &pool,
        site2,
        "import",
        &["--include-rules", "--include-settings"],
        &full,
        true,
    );
    assert_eq!(target.rules().await.unwrap().len(), 1);
    full["unsubscriptions"]
        .as_array_mut()
        .unwrap()
        .push(json!({"email":"next@example.org","commentId":null}));
    assert_eq!(cli(&pool, site2, "import", &[], &full, true)["skipped"], 5);
    assert_eq!(count(&pool, "unsubscriptions").await, 5);
    assert_eq!(count(&pool, "jobs").await, 0);
    let post = |reply_to_id, email: &str| Draft {
        page_id: "post-1".into(),
        reply_to_id,
        email: Some(email.into()),
        name: "访客".into(),
        content: "新评论".into(),
        website: None,
        url: None,
        ip: "192.0.2.9".parse().unwrap(),
        user_agent: None,
    };
    let Submission::Accepted(first) = target
        .submit(post(None, "later@example.org"), Moderation::Direct, None)
        .await
        .unwrap()
    else {
        panic!()
    };
    target
        .submit(
            post(Some(first.id), "person@example.org"),
            Moderation::Direct,
            None,
        )
        .await
        .unwrap();
    assert_eq!(count(&pool, "jobs").await, 0);
    scope.change(owner, leaf, Change::Delete).await.unwrap();
    scope.change(owner, leaf, Change::Purge).await.unwrap();
    assert_eq!(cli(&pool, site, "import", &[], &file, true)["added"], 0);
    assert!(scope.discussion(leaf).await.is_err());
    for id in [reply, root] {
        scope.change(owner, id, Change::Delete).await.unwrap();
        scope.change(owner, id, Change::Purge).await.unwrap();
    }
    let after_purge = cli(&pool, site, "import", &[], &file, true);
    assert_eq!(after_purge["skipped"], 5);
    assert_eq!(after_purge["added"], 0);
}

#[sqlx::test(migrations = false)]
async fn strict_atomicity_tolerance_and_exception_reports(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    let user = db.identity("idp", "1", "Owner").await.unwrap();
    let id = db.create_site(user.id, "Site").await.unwrap().id;
    let mut file = waline();
    file["comments"][2]["pageId"] = json!("different-page");
    file["comments"][3]["author"]["website"] = json!("javascript:invalid");
    let result = cli(&pool, id, "import", &[], &file, false);
    assert_eq!(result["errors"].as_array().unwrap().len(), 3);
    assert_eq!(count(&pool, "comments").await, 0);
    let report = cli(&pool, id, "import", &["--tolerant"], &file, true);
    assert_eq!(report["added"], 2);
    assert_eq!(report["total"], 5);
    assert_eq!(report["errors"].as_array().unwrap().len(), 3);
    assert_eq!(count(&pool, "comments").await, 2);
    let scope = db.site(id);
    let key: Uuid = sqlx::query_scalar("SELECT id FROM comments WHERE status='published'")
        .fetch_one(&pool)
        .await
        .unwrap();
    scope
        .change(user.id, key, Change::Moderate(Status::Hidden))
        .await
        .unwrap();
    let mut repeat = waline();
    repeat["comments"][1]["pageId"] = json!("changed-key");
    let conflict = cli(&pool, id, "import", &[], &repeat, false);
    assert!(conflict.to_string().contains("mapping-conflict"));
    assert_eq!(count(&pool, "comments").await, 2);
}

#[sqlx::test(migrations = false)]
async fn referenced_tombstones_are_anonymous_and_remain_linked(pool: PgPool) {
    let db = Database::init(pool.clone()).await.unwrap();
    let user = db.identity("idp", "1", "Owner").await.unwrap();
    let id = db.create_site(user.id, "One").await.unwrap().id;
    let target = db.create_site(user.id, "Two").await.unwrap().id;
    let mut file = waline();
    file["comments"][1]["deletedAt"] = json!("2026-01-01T01:00:00Z");
    cli(&pool, id, "import", &[], &file, true);
    let exchange = cli(&pool, id, "export", &[], &Value::Null, true);
    let marker = exchange["comments"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["purged"] == true)
        .unwrap();
    assert!(marker["author"].is_null() && marker["content"].is_null());
    cli(&pool, target, "import", &[], &exchange, true);
    let counts = db.site(target).counts(&["post-1".into()]).await.unwrap();
    assert_eq!((counts[0].root_count, counts[0].total_count), (0, 2));
    let mut corrupt = waline();
    corrupt["comments"][2]["replyToId"] = json!("3");
    corrupt["comments"][4]["id"] = json!("4");
    let failure = cli(&pool, target, "import", &["--dry-run"], &corrupt, false);
    assert_eq!(failure["errors"].as_array().unwrap().len(), 4);
    assert_eq!(failure["committed"], false);
}
