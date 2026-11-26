//! Build the web edition before compiling the native executable. Never called from a Wasm build.
use flate2::{Compression, write::GzEncoder};
use std::{
    env, fs,
    hash::{DefaultHasher, Hash, Hasher},
    io,
    path::Path,
    process::Command,
    time::SystemTime,
};

const TARGET: &str = "wasm32-unknown-unknown";
const ASSETS: [&str; 3] = ["index.html", "vimmer.js", "vimmer_bg.wasm"];

fn run(command: &mut Command, hint: &str) -> io::Result<()> {
    let status = command
        .status()
        .map_err(|e| io::Error::other(format!("{command:?}: {e}; {hint}")))?;
    if !status.success() {
        return Err(io::Error::other(format!(
            "{command:?} exited with {status}; {hint}"
        )));
    }
    Ok(())
}

fn check_bindgen() -> io::Result<()> {
    let lock = fs::read_to_string("Cargo.lock")?;
    let version = lock
        .lines()
        .skip_while(|line| *line != "name = \"wasm-bindgen\"")
        .nth(1)
        .and_then(|line| line.strip_prefix("version = \""))
        .and_then(|s| s.strip_suffix('"'))
        .ok_or_else(|| io::Error::other("wasm-bindgen version not found in Cargo.lock"))?;
    if !Command::new("wasm-bindgen")
        .arg("--version")
        .output()
        .is_ok_and(|o| {
            o.status.success()
                && String::from_utf8_lossy(&o.stdout).trim() == format!("wasm-bindgen {version}")
        })
    {
        return Err(io::Error::other(format!(
            "install the matching tool: cargo install wasm-bindgen-cli --version {version} --locked"
        )));
    }
    Ok(())
}

// OUT_DIR is within <target-dir>/[<target-triple>/]<profile>/build/.../out.
// Derive the actual directory so --target-dir and configured profiles work too.
fn target_dir(out: &Path) -> io::Result<&Path> {
    let base = out
        .ancestors()
        .find(|p| p.file_name().is_some_and(|n| n == "build"))
        .and_then(Path::parent)
        .and_then(Path::parent)
        .ok_or_else(|| io::Error::other("unexpected Cargo OUT_DIR"))?;
    if base.file_name() == env::var_os("TARGET").as_deref() {
        Ok(base.parent().unwrap())
    } else {
        Ok(base)
    }
}

// Cargo checks watched paths against the *start* of the build script. Publish
// files with their source timestamp, not a future timestamp that would keep
// running the build on every invocation. Include nested source directories.
fn newest(path: &Path) -> io::Result<SystemTime> {
    let meta = fs::symlink_metadata(path)?;
    let mut time = meta.modified()?;
    if meta.is_dir() {
        for entry in fs::read_dir(path)? {
            time = time.max(newest(&entry?.path())?);
        }
    }
    Ok(time)
}

pub fn build(out: &Path) -> io::Result<()> {
    let mut timestamp = SystemTime::UNIX_EPOCH;
    for input in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "build/web.rs",
        "src",
        "assets",
        "web/index.html",
    ] {
        println!("cargo:rerun-if-changed={input}");
        timestamp = timestamp.max(newest(Path::new(input))?);
    }
    check_bindgen()?;
    let target_dir = target_dir(out)?;
    let cache = target_dir.join("web-cargo");
    fs::create_dir_all(&cache)?;
    // The nested Wasm output path is shared across feature sets. Keep the
    // compiler, bindgen and publication in one critical section.
    let bundle_lock = fs::File::create(cache.join("bundle.lock"))?;
    bundle_lock.lock()?;
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    cargo
        .args([
            "build",
            "--locked",
            "--bin",
            "vimmer",
            "--target",
            TARGET,
            "--profile",
            "wasm-release",
            "--no-default-features",
            "--target-dir",
        ])
        .arg(&cache);
    // Use separate locks/artifacts, and don't pass native-only compiler flags or Clippy's wrapper to rustc.
    cargo
        .env("CARGO_BUILD_BUILD_DIR", &cache)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC_WORKSPACE_WRAPPER");
    let mut features: Vec<_> = env::vars_os()
        .filter_map(|(key, _)| {
            key.to_str()?
                .strip_prefix("CARGO_FEATURE_")
                .map(|s| s.to_ascii_lowercase().replace('_', "-"))
        })
        .collect();
    features.sort();
    if !features.is_empty() {
        cargo.arg("--features").arg(features.join(","));
    }
    run(
        &mut cargo,
        "for a missing Wasm target, run: rustup target add wasm32-unknown-unknown",
    )?;

    let bundle = out.join("web");
    fs::create_dir_all(&bundle)?;
    run(
        Command::new("wasm-bindgen")
            .args([
                "--target",
                "web",
                "--no-typescript",
                "--out-name",
                "vimmer",
                "--out-dir",
            ])
            .arg(&bundle)
            .arg(cache.join(TARGET).join("wasm-release/vimmer.wasm")),
        "could not package the Wasm build",
    )?;
    fs::copy("web/index.html", bundle.join("index.html"))?;
    let public = target_dir.join("web");
    fs::create_dir_all(&public)?;
    let brotli = Command::new("brotli")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    for name in ASSETS {
        let raw = bundle.join(name);
        let gz = format!("{name}.gz");
        let mut encoder = GzEncoder::new(fs::File::create(bundle.join(&gz))?, Compression::best());
        io::copy(&mut fs::File::open(&raw)?, &mut encoder)?;
        encoder.finish()?;
        let br = format!("{name}.br");
        let mut files = vec![name, gz.as_str()];
        if brotli {
            run(
                Command::new("brotli")
                    .args(["-q", "6", "-f", "-n", "-o"])
                    .arg(bundle.join(&br))
                    .arg(&raw),
                "could not compress web asset",
            )?;
            files.push(&br);
        } else if public.join(&br).try_exists()? {
            fs::remove_file(public.join(&br))?;
        }
        for file in files {
            let dest = public.join(file);
            let tmp = public.join(format!(".{file}.{}.tmp", std::process::id()));
            fs::copy(bundle.join(file), &tmp)?;
            fs::File::options()
                .write(true)
                .open(&tmp)?
                .set_modified(timestamp)?;
            fs::rename(tmp, &dest)?;
            // Recover deleted static output, and republish if another feature build replaced it.
            println!("cargo:rerun-if-changed={}", dest.display());
        }
    }
    // Switching back to an already cached feature set must republish that
    // set's site even when both builds have exactly the same source timestamps.
    let markers = cache.join("published");
    fs::create_dir_all(&markers)?;
    let mut id = DefaultHasher::new();
    out.hash(&mut id);
    let marker = markers.join(format!("{:x}", id.finish()));
    for entry in fs::read_dir(&markers)? {
        let path = entry?.path();
        if path != marker {
            fs::remove_file(path)?;
        }
    }
    fs::File::create(&marker)?.set_modified(timestamp)?;
    println!("cargo:rerun-if-changed={}", marker.display());
    // Embed the private bundle: concurrent builds cannot change this binary's assets.
    println!("cargo:rustc-env=VIMMER_WEB_DIR={}", bundle.display());
    Ok(())
}
