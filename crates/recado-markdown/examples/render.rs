use recado_markdown::{Format, Renderer};
fn main() -> Result<(), Box<dyn std::error::Error>> {
    let source = std::io::read_to_string(std::io::stdin())?;
    let renderer = Renderer::new(0);
    println!(
        "{}",
        serde_json::json!({"mdast":renderer.render(&source,Format::Mdast)?,"hast":renderer.render(&source,Format::Hast)?})
    );
    Ok(())
}
