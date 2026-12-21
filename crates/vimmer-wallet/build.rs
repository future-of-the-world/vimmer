fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    compile_core();
    #[cfg(feature = "sandbox")]
    sandbox::link();
}

// Keep ordinary wallet builds usable without Node. Deployment needs the TON
// build dependencies once, not a JS runtime or a checkout on the user's machine.
fn compile_core() {
    use std::{env, fs, path::Path, process::Command};
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("core.json");
    let ton = Path::new("../../ton");
    let compiler = ton.join("node_modules/@ton/tolk-js/package.json");
    println!("cargo::rerun-if-changed={}", compiler.display());
    println!("cargo::rustc-check-cfg=cfg(wallet_core)");
    if !compiler.exists() {
        println!(
            "cargo::warning=Testnet deployment disabled; run npm ci --prefix ton and rebuild to enable it"
        );
        fs::write(out, "{}").unwrap();
        return;
    }
    println!("cargo::rustc-cfg=wallet_core");
    for input in [
        "build-wallet-core.mjs",
        "contracts/nft",
        "core-release.mjs",
        "core-collection.mjs",
        "core-pricing.mjs",
        "testnet.mjs",
        "package-lock.json",
    ] {
        println!("cargo::rerun-if-changed={}", ton.join(input).display());
    }
    assert!(
        Command::new("node")
            .current_dir(ton)
            .arg("build-wallet-core.mjs")
            .arg(out)
            .status()
            .expect("cannot run TON compiler")
            .success(),
        "failed to compile TON release"
    );
}

// tonlib-sys's shared-tonlib mode avoids cloning and compiling the C++ node.
// Use matching, checksum-pinned TON release assets only for the sandbox feature.
#[cfg(feature = "sandbox")]
mod sandbox {
    use sha2::{Digest, Sha256};
    use std::{
        env, fs,
        path::{Path, PathBuf},
        process::Command,
    };

    const RELEASE: &str = "https://github.com/ton-blockchain/ton/releases/download/v2026.11";

    pub fn link() {
        let target = env::var("TARGET").unwrap();
        let (suffix, emulator, tonlib) = match target.as_str() {
            "aarch64-apple-darwin" => (
                "mac-arm64.dylib",
                "881e30c690018ba069aaaeb8a6118dc80d1ac4b0d9df4a6b623c088407489c5a",
                "47f155e9f07fde5d210a13241e0a755e9812114dc7e46ebd6e30c6704e611a50",
            ),
            "x86_64-apple-darwin" => (
                "mac-x86-64.dylib",
                "9987d0394cd344b966a2f95377567ee9b1f94636fa082e8634aa842cfbcc46a6",
                "e33af5e148e2161e790757b1dd460f7531f5c02ae8e6a42877cce835dadcc562",
            ),
            "aarch64-unknown-linux-gnu" => (
                "linux-arm64.so",
                "4d2ee22b053a5c5a879500447e102dc83b515945d879b9358ee9d692c7fbfe9c",
                "4d4d78c02bf03d92891d2b7e2793a22a537ecfaf23441f7dab603fb67bc0c2f0",
            ),
            "x86_64-unknown-linux-gnu" => (
                "linux-x86_64.so",
                "080b6087c52f090ab4929456ccd8f41c1ab7fbd1c1760e2a132c628c78d24322",
                "1d6254a9101b89893f02241fbde2487eff16d73c37592614f94404ec854a0e27",
            ),
            _ => {
                panic!("TON sandbox requires macOS or glibc Linux on arm64 or x86-64, not {target}")
            }
        };
        // Test and Clippy use different OUT_DIR hashes. Share verified libraries
        // under this Cargo build directory, not a machine-wide installation.
        let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
        let dir = out
            .ancestors()
            .find(|p| p.file_name().is_some_and(|n| n == "build"))
            .expect("unexpected Cargo OUT_DIR")
            .join("vimmer-wallet-native")
            .join(format!("v2026.11-{target}"));
        fs::create_dir_all(&dir).unwrap();
        let mac = target.ends_with("darwin");
        let ext = if mac { "dylib" } else { "so" };
        let client = dir.join(format!("libtonlibjson.{ext}"));
        install(
            &dir.join(format!("libemulator.{ext}")),
            &format!("libemulator-{suffix}"),
            emulator,
        );
        install(&client, &format!("tonlibjson-{suffix}"), tonlib);
        // The dynamic loader uses TON's versioned install name, not its release filename.
        let alias = dir.join(if mac {
            "libtonlibjson.0.5.dylib"
        } else {
            "libtonlibjson.so.0.5"
        });
        println!("cargo::rerun-if-changed={}", alias.display());
        if !verified(&alias, tonlib) {
            if alias.exists() {
                fs::remove_file(&alias).unwrap();
            }
            fs::hard_link(client, alias).unwrap();
        }
        println!("cargo::rustc-link-search=native={}", dir.display());
        println!("cargo::rustc-link-lib=dylib=emulator");
        println!("cargo::rustc-link-arg=-Wl,-rpath,{}", dir.display());
    }

    fn verified(path: &Path, expected: &str) -> bool {
        fs::read(path).is_ok_and(|bytes| format!("{:x}", Sha256::digest(bytes)) == expected)
    }

    fn install(path: &Path, asset: &str, expected: &str) {
        println!("cargo::rerun-if-changed={}", path.display());
        if verified(path, expected) {
            return;
        }
        let url = format!("{RELEASE}/{asset}");
        assert!(
            env::var("CARGO_NET_OFFLINE").as_deref() != Ok("true"),
            "Missing sandbox library: install {url} at {}",
            path.display()
        );
        let output = Command::new("curl")
            .args([
                "-q",
                "-fsSL",
                "--proto",
                "=https",
                "--connect-timeout",
                "10",
                "--retry-all-errors",
                "--retry",
                "2",
                "--max-time",
                "90",
                &url,
            ])
            .output()
            .expect("curl is required for initial TON sandbox setup");
        assert!(
            output.status.success(),
            "Cannot fetch {url}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            format!("{:x}", Sha256::digest(&output.stdout)),
            expected,
            "Invalid SHA-256 for {url}"
        );
        let temp = path.with_extension("download");
        fs::write(&temp, output.stdout).unwrap();
        fs::rename(temp, path).unwrap();
    }
}
