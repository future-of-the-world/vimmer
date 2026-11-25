//! Generate the web catalog from the same JSON directory desktop discovers at runtime.
use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    let directory = PathBuf::from(env::var_os("CARGO_MANIFEST_DIR").unwrap()).join("assets/levels");
    println!("cargo:rerun-if-changed={}", directory.display());
    let mut paths = fs::read_dir(directory)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<io::Result<Vec<_>>>()?;
    paths.retain(|path| path.extension().is_some_and(|ext| ext == "json"));
    paths.sort();
    let mut catalog = String::from("&[\n");
    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
        catalog.push_str(&format!(
            "    ({:?}, include_str!({:?})),\n",
            path.file_name().unwrap().to_str().unwrap(),
            path.to_str().unwrap(),
        ));
    }
    catalog.push_str("]\n");
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("level_catalog.rs"),
        catalog,
    )
}
