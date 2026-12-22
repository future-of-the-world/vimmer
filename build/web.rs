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

#[path = "assets.rs"]
mod assets;

const TARGET: &str = "wasm32-unknown-unknown";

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

// Use separate locks/artifacts, and do not inherit native compiler flags or Clippy's wrapper.
fn web_cargo(cache: &Path) -> Command {
    let mut cargo = Command::new(env::var_os("CARGO").unwrap());
    cargo
        .args(["build", "--locked", "--target", TARGET, "--target-dir"])
        .arg(cache)
        .env("CARGO_BUILD_BUILD_DIR", cache)
        .env_remove("CARGO_ENCODED_RUSTFLAGS")
        .env_remove("RUSTC_WORKSPACE_WRAPPER");
    cargo
}

fn bindgen(input: &Path, bundle: &Path, name: &str) -> io::Result<()> {
    run(
        Command::new("wasm-bindgen")
            .args([
                "--target",
                "web",
                "--no-typescript",
                "--remove-name-section",
                "--out-name",
                name,
                "--out-dir",
            ])
            .arg(bundle)
            .arg(input),
        "could not package the Wasm build",
    )
}

pub fn build(out: &Path) -> io::Result<()> {
    let mut timestamp = SystemTime::UNIX_EPOCH;
    for input in [
        "Cargo.toml",
        "Cargo.lock",
        "build.rs",
        "build",
        "src",
        "crates",
        "assets",
        "web",
        "deploy/origins.json",
    ] {
        println!("cargo:rerun-if-changed={input}");
        timestamp = timestamp.max(newest(Path::new(input))?);
    }
    let ton_vars = [
        "VIMMER_TON_VIMMERS_ADDRESS",
        "VIMMER_TON_NETWORK",
        "VIMMER_TON_RPC",
        "VIMMER_TON_COLLECTION_CODE_HASH",
    ];
    for var in ton_vars {
        println!("cargo:rerun-if-env-changed={var}");
    }
    // Canvas-only development builds need neither Node nor a TON contract.
    let ton_mode = ton_vars
        .iter()
        .any(|var| env::var_os(var).is_some())
        .then_some("live");
    if ton_mode.is_some() {
        for input in [
            "ton/package.json",
            "ton/package-lock.json",
            "ton/build-vimmers.mjs",
            "ton/network.mjs",
            "ton/vimmers-buffer.mjs",
            "ton/vimmers-live.mjs",
            "ton/client.mjs",
            "ton/core-collection.mjs",
            "ton/core-item.mjs",
            "ton/core-controller.mjs",
            "ton/core-release.mjs",
            "ton/core-verify.mjs",
            "ton/mint-history.mjs",
            "ton/core-pricing.mjs",
            "ton/core-validator.mjs",
            "ton/contracts/nft",
            "ton/vimmers-reader.mjs",
            "ton/vimmers-wallet.mjs",
        ] {
            println!("cargo:rerun-if-changed={input}");
            timestamp = timestamp.max(newest(Path::new(input))?);
        }
    }
    check_bindgen()?;
    let target_dir = target_dir(out)?;
    let cache = target_dir.join("web-cargo");
    fs::create_dir_all(&cache)?;
    // The nested Wasm output path is shared across feature sets. Keep the
    // compiler, bindgen and publication in one critical section.
    let bundle_lock = fs::File::create(cache.join("bundle.lock"))?;
    bundle_lock.lock()?;
    let mut cargo = web_cargo(&cache);
    cargo.args([
        "--bin",
        "vimmer",
        "--profile",
        "wasm-release",
        "--no-default-features",
    ]);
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

    run(
        web_cargo(&cache).args([
            "-p",
            "vimmer-script",
            "--lib",
            "--profile",
            "preview-release",
            "--features",
            "preview-wasm",
        ]),
        "could not build the standalone picture engine",
    )?;

    let bundle = out.join("web");
    fs::create_dir_all(&bundle)?;
    let compiled = cache.join(TARGET);
    bindgen(
        &compiled.join("wasm-release/vimmer.wasm"),
        &bundle,
        "vimmer",
    )?;
    bindgen(
        &compiled.join("preview-release/vimmer_script.wasm"),
        &bundle,
        "vimmer_preview_engine",
    )?;
    if ton_mode.is_some() {
        run(
            Command::new("node")
                .arg("ton/build-vimmers.mjs")
                .arg(bundle.join("vimmers/ton-live.mjs")),
            "install the wallet build dependencies with npm ci --prefix ton",
        )?;
    }
    // The site environment follows the TON network: testnet publishes the .dev sites, mainnet .fun.
    let network = env::var("VIMMER_TON_NETWORK").unwrap_or_else(|_| "testnet".into());
    let assets = assets::prepare(
        &bundle,
        features.iter().any(|f| f == "doom"),
        ton_mode,
        &network,
    )?;
    let public = target_dir.join("web");
    fs::create_dir_all(&public)?;
    let brotli = Command::new("brotli")
        .arg("--version")
        .output()
        .is_ok_and(|o| o.status.success());
    // New immutable assets are published first; never remove older hashes here.
    for name in &assets.files {
        fs::create_dir_all(public.join(name).parent().unwrap())?;
        let raw = bundle.join(name);
        let gz = format!("{name}.gz");
        let br = format!("{name}.br");
        let mut variants = vec![name.as_str()];
        // The IWAD is already zlib-compressed; don't wrap it in HTTP compression.
        if !name.ends_with(".zlib") {
            let mut encoder =
                GzEncoder::new(fs::File::create(bundle.join(&gz))?, Compression::best());
            io::copy(&mut fs::File::open(&raw)?, &mut encoder)?;
            encoder.finish()?;
            variants.push(&gz);
            if brotli {
                run(
                    Command::new("brotli")
                        .args(["-q", "6", "-f", "-n", "-o"])
                        .arg(bundle.join(&br))
                        .arg(&raw),
                    "could not compress web asset",
                )?;
                variants.push(&br);
            } else if !name.starts_with("_immutable/") && public.join(&br).try_exists()? {
                fs::remove_file(public.join(&br))?;
            }
        }
        // Install encoded representations before publishing each canonical URL.
        for file in variants.into_iter().rev() {
            let dest = public.join(file);
            let tmp = dest.with_extension(format!("{}.tmp", std::process::id()));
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
    // Old builds published these fixed URLs. Don't include stale duplicate
    // payloads in new static uploads. Never remove previous immutable URLs.
    // Remove retired route trees, including their compression sidecars.
    // No current or immutable assets live under these paths.
    for name in ["play", "guides", "collection"] {
        let retired = public.join(name);
        if retired.try_exists()? {
            fs::remove_dir_all(retired)?;
        }
    }
    for name in assets.legacy_paths.into_iter().chain([
        "docs/index.html",
        "docs/guides/index.html",
        "vimmers/tonconnect-manifest.json",
    ]) {
        for suffix in ["", ".gz", ".br"] {
            let file = public.join(format!("{name}{suffix}"));
            if file.try_exists()? {
                fs::remove_file(file)?;
            }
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
