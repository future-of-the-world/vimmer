//! Generate the web catalog from the same JSON directory desktop discovers at runtime.
use std::{env, fs, io, path::PathBuf};

fn main() -> io::Result<()> {
    if env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32") {
        println!("cargo:rerun-if-env-changed=VIMMER_WEB_DIR");
        println!("cargo:rerun-if-env-changed=CARGO_TARGET_DIR");
        let web = env::var_os("VIMMER_WEB_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| {
                PathBuf::from(env::var_os("CARGO_TARGET_DIR").unwrap_or_else(|| "target".into()))
                    .join("web")
            });
        for name in ["index.html.gz", "vimmer.js.gz", "vimmer_bg.wasm.gz"] {
            let asset = web.join(name);
            println!("cargo:rerun-if-changed={}", asset.display());
            if !asset.is_file() {
                return Err(io::Error::new(
                    io::ErrorKind::NotFound,
                    format!(
                        "missing {}: build embedded assets first with ./bin/build-web.sh",
                        asset.display()
                    ),
                ));
            }
        }
        println!(
            "cargo:rustc-env=VIMMER_WEB_DIR={}",
            web.canonicalize()?.display()
        );
    }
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
