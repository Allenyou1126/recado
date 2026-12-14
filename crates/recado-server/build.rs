use std::{env, fs, path::Path};

fn collect(dir: &Path, base: &Path, entries: &mut Vec<String>) {
    for entry in fs::read_dir(dir).expect("read SPA assets") {
        let path = entry.unwrap().path();
        if path.is_symlink() {
            continue;
        }
        if path.is_dir() {
            collect(&path, base, entries);
            continue;
        }
        let name = path
            .strip_prefix(base)
            .unwrap()
            .to_str()
            .unwrap()
            .replace('\\', "/");
        if name != "index.html" && !name.starts_with("assets/") {
            continue;
        }
        let mime = match path.extension().and_then(|s| s.to_str()) {
            Some("html") => "text/html; charset=utf-8",
            Some("js") => "text/javascript; charset=utf-8",
            Some("css") => "text/css; charset=utf-8",
            Some("woff2") => "font/woff2",
            Some("svg") => "image/svg+xml",
            _ => continue,
        };
        entries.push(format!(
            "{name:?} => Some(({mime:?},include_bytes!({:?}))),",
            path.canonicalize().unwrap()
        ));
    }
}
fn main() {
    let root = Path::new("../../apps/admin/build/client");
    println!("cargo:rerun-if-changed={}", root.display());
    let mut entries = Vec::new();
    if root.join("index.html").exists() {
        collect(root, root, &mut entries);
    } else if env::var("PROFILE").unwrap() == "release" {
        panic!("Build the embedded SPA first: pnpm --filter @recado/admin build");
    }
    entries.sort();
    let file = Path::new(&env::var_os("OUT_DIR").unwrap()).join("spa.rs");
    fs::write(
        file,
        format!("match path {{ {} _ => None }}", entries.join("\n")),
    )
    .unwrap();
}
