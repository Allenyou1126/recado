use sqlx::{ConnectOptions, PgPool};

#[sqlx::test(migrations = false)]
async fn public_and_admin_http(pool: PgPool) {
    // The real binary migrates a test-only database, then serves real HTTP requests.
    let result = std::process::Command::new("node")
        .args(["--test", "--test-concurrency=1", "../../tests/*.test.mjs"])
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .env("RECADO_TEST_BIN", env!("CARGO_BIN_EXE_recado"))
        .output()
        .unwrap();
    assert!(
        result.status.success(),
        "{}{}",
        String::from_utf8_lossy(&result.stdout),
        String::from_utf8_lossy(&result.stderr)
    );
}
