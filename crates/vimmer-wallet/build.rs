fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    // Recognition is needed even in read-only builds without Node.
    let path = "../../ton/protocol/contract-releases.mjs";
    println!("cargo::rerun-if-changed={path}");
    let pins = std::fs::read_to_string(path).expect("missing Collection releases");
    for (name, variable) in [
        ("collectionHash", "VIMMER_COLLECTION_HASH"),
        ("originalCollectionHash", "VIMMER_ORIGINAL_COLLECTION_HASH"),
    ] {
        let prefix = format!("export const {name} = '");
        let hash = pins
            .lines()
            .find_map(|line| line.strip_prefix(&prefix)?.strip_suffix("';"))
            .expect("missing Collection pin");
        assert!(hash.len() == 64 && hash.bytes().all(|c| c.is_ascii_hexdigit()));
        println!("cargo::rustc-env={variable}={hash}");
    }
    compile_mint_contracts();
    #[cfg(feature = "sandbox")]
    sandbox::link();
}

// Keep ordinary wallet builds usable without Node. Deployment needs the TON
// build dependencies once, not a JS runtime or a checkout on the user's machine.
fn compile_mint_contracts() {
    use std::{env, fs, path::Path, process::Command};
    let out = Path::new(&env::var_os("OUT_DIR").unwrap()).join("mint-contracts.json");
    let ton = Path::new("../../ton");
    let compiler = ton.join("node_modules/@ton/tolk-js/package.json");
    println!("cargo::rerun-if-changed={}", compiler.display());
    println!("cargo::rustc-check-cfg=cfg(wallet_contracts)");
    if !compiler.exists() {
        println!(
            "cargo::warning=Testnet deployment disabled; run npm ci --prefix ton and rebuild to enable it"
        );
        fs::write(out, "{}").unwrap();
        return;
    }
    println!("cargo::rustc-cfg=wallet_contracts");
    for input in [
        "../deploy/origins.json",
        "build/build-wallet-contracts.mjs",
        "contracts/nft",
        "protocol/contract-releases.mjs",
        "protocol/collection-registry.mjs",
        "protocol/mint-pricing.mjs",
        "cli/testnet.mjs",
        "package-lock.json",
    ] {
        println!("cargo::rerun-if-changed={}", ton.join(input).display());
    }
    assert!(
        Command::new("node")
            .current_dir(ton)
            .arg("build/build-wallet-contracts.mjs")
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

    const RELEASE: &str = "v2026.12";

    pub fn link() {
        let target = env::var("TARGET").unwrap();
        let (suffix, emulator, tonlib) = match target.as_str() {
            "aarch64-apple-darwin" => (
                "mac-arm64.dylib",
                "2465ece132d653305bdc516ea2092c6737934ca59af08ab8799c0488b0c5b6aa",
                "2684a1ddde9fc21be9cc8f395ae2452889cd4b501d2e6e78c3f2f7f925619b96",
            ),
            "aarch64-unknown-linux-gnu" => (
                "linux-arm64.so",
                "72f5441146859699309fdc50fb4be262ef84c0e055c3a1424241e72a93a6933b",
                "554ac16063aec4444091dba3467d038092d74e2be7b3050efbee0b89ac33f649",
            ),
            "x86_64-unknown-linux-gnu" => (
                "linux-x86_64.so",
                "2b9a43c9d03e844ebb59e1049c202b895aba15428f303cbf117b5a48d5d90807",
                "1292abe9429145c29c3089c5273e24fea5240c0914263e8ad85686db44430a19",
            ),
            _ => {
                panic!("TON sandbox requires macOS arm64 or glibc Linux arm64/x86-64, not {target}")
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
            .join(format!("{RELEASE}-{target}"));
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
        let url =
            format!("https://github.com/ton-blockchain/ton/releases/download/{RELEASE}/{asset}");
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
