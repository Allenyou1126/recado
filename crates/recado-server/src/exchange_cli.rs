use anyhow::{Context, ensure};
use recado_db::{
    Database,
    exchange::{Document, Options},
};
use std::{
    env,
    fs::{File, OpenOptions},
    io::{self, BufReader, Write},
};
use uuid::Uuid;

fn output(path: Option<String>) -> io::Result<Box<dyn Write>> {
    match path {
        Some(file) if file != "-" => {
            let mut opts = OpenOptions::new();
            opts.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            Ok(Box::new(opts.open(file)?))
        }
        _ => Ok(Box::new(io::stdout().lock())),
    }
}

pub async fn run() -> anyhow::Result<()> {
    let mut args = env::args().skip(1);
    let import = args.next().as_deref() == Some("import");
    let mut site = None;
    let mut file = None;
    let mut opts = Options::default();
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--site" if site.is_none() => {
                site = Some(
                    args.next()
                        .context("--site requires a UUID")?
                        .parse::<Uuid>()?,
                )
            }
            "--input" if import && file.is_none() => {
                file = Some(args.next().context("--input requires a path")?)
            }
            "--output" if !import && file.is_none() => {
                file = Some(args.next().context("--output requires a path")?)
            }
            "--dry-run" if import => opts.dry_run = true,
            "--tolerant" if import => opts.tolerant = true,
            "--include-settings" => opts.include_settings = true,
            "--include-rules" => opts.include_rules = true,
            "--include-network" if !import => opts.include_network = true,
            "--include-deleted" if !import => opts.include_deleted = true,
            "--include-spam" if !import => opts.include_spam = true,
            _ => anyhow::bail!("unknown or duplicated option: {flag}"),
        }
    }
    let site = site.context("--site UUID is required")?;
    let pool = sqlx::postgres::PgPoolOptions::new()
        .max_connections(2)
        .connect(&env::var("DATABASE_URL")?)
        .await?;
    let db = Database::existing(pool);
    let db = if import {
        db.with_lookups(recado_db::client_info::Databases::from_env().map_err(anyhow::Error::msg)?)
    } else {
        db
    };
    let scope = db.site(site);
    if import {
        let reader: Box<dyn io::Read> = match file {
            Some(path) if path != "-" => Box::new(File::open(path)?),
            _ => Box::new(io::stdin().lock()),
        };
        let doc: Document = serde_json::from_reader(BufReader::new(reader)).map_err(|e| {
            anyhow::anyhow!("invalid exchange document at {}:{}", e.line(), e.column())
        })?;
        let report = scope.import(None, doc, opts).await?;
        println!("{}", serde_json::to_string(&report)?);
        ensure!(
            opts.tolerant || report.errors.is_empty(),
            "invalid rows; no changes committed"
        );
    } else {
        eprintln!("注意：导出包含访客邮箱和退订地址，请妥善保管，不要公开分享。");
        let doc = scope.export(None, opts).await?;
        let mut writer = io::BufWriter::new(output(file)?);
        serde_json::to_writer(&mut writer, &doc)?;
        writeln!(writer)?;
        writer.flush()?;
    }
    Ok(())
}
