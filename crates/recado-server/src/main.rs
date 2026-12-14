mod exchange_cli;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .init();
    match std::env::args().nth(1).as_deref() {
        Some("--version") => {
            println!("recado {}", env!("CARGO_PKG_VERSION"));
            return Ok(());
        }
        None | Some("serve") => (),
        Some("export" | "import") => return exchange_cli::run().await,
        _ => anyhow::bail!(
            "usage: recado [serve | --version | export --site UUID | import --site UUID [--dry-run] [--tolerant]]"
        ),
    }
    let db = recado_server::connect().await?;
    let router = recado_server::router(db).await?;
    let addr = std::env::var("RECADO_BIND").unwrap_or_else(|_| "127.0.0.1:3000".into());
    let listener = tokio::net::TcpListener::bind(addr).await?;
    println!("Listening on {}", listener.local_addr()?);
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async {
        let _ = tokio::signal::ctrl_c().await;
    })
    .await?;
    Ok(())
}
