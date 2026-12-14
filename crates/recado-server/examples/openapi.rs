fn main() -> anyhow::Result<()> {
    let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../openapi");
    std::fs::create_dir_all(&dir)?;
    for (name, doc) in recado_server::contract::documents() {
        std::fs::write(
            dir.join(format!("{name}.json")),
            format!("{}\n", serde_json::to_string_pretty(&doc)?),
        )?;
    }
    Ok(())
}
