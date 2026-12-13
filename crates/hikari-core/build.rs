//! Lists the built-in themes and dashboards: every `*.toml` in `data/themes`
//! and `data/dashboards` is compiled in, so adding or removing one is only a
//! matter of adding or removing its file.

use std::fmt::Write;
use std::path::Path;

fn list(dir: &str, first: Option<&str>) -> String {
    println!("cargo:rerun-if-changed={dir}");
    let mut ids: Vec<String> = std::fs::read_dir(dir)
        .unwrap_or_else(|e| panic!("{dir}: {e}"))
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e == "toml"))
        .filter_map(|p| p.file_stem().and_then(|s| s.to_str()).map(str::to_string))
        .collect();
    ids.sort_by_key(|id| (Some(id.as_str()) != first, id.clone()));
    let mut out = String::from("&[\n");
    for id in ids {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(dir).join(format!("{id}.toml"));
        writeln!(out, "    ({id:?}, include_str!({:?})),", path.display().to_string()).unwrap();
    }
    out + "]"
}

fn main() {
    let out = std::env::var("OUT_DIR").expect("cargo sets OUT_DIR");
    let code = format!(
        "/// The built-in themes, the default first: `(id, TOML)`.\npub const BUILT_IN_THEMES: &[(&str, &str)] = {};\n\n\
         /// The built-in dashboards: `(id, TOML)`.\npub const BUILT_IN_DASHBOARDS: &[(&str, &str)] = {};\n",
        list("data/themes", Some("hikari")),
        list("data/dashboards", None),
    );
    std::fs::write(Path::new(&out).join("built_in.rs"), code).expect("write built_in.rs");
}
