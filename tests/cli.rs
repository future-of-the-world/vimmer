use std::{
    io::{Cursor, Write},
    process::{Command, Output, Stdio},
};
fn run(args: &[&str], input: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_vimmer"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}
fn success(o: Output) -> Vec<u8> {
    assert!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr));
    o.stdout
}
#[test]
fn help_aliases() {
    for cmd in [
        &[][..],
        &["serve"],
        &["wallet"],
        &["wallet", "create"],
        &["wallet", "info"],
        &["wallet", "history"],
        &["wallet", "transaction"],
        &["wallet", "trace"],
        &["wallet", "contract"],
        &["wallet", "get"],
        &["wallet", "import"],
        &["wallet", "alice"],
        &["wallet", "alice", "address"],
        &["wallet", "alice", "balance"],
        &["wallet", "alice", "qr"],
        &["wallet", "alice", "info"],
        &["wallet", "alice", "history"],
        &["collection"],
        &["collection", "add"],
        &["collection", "genesis", "info"],
        &["collection", "genesis", "upgrade"],
        &["collection", "--name", "genesis", "upgrade"],
        &["wallet", "alice", "deploy"],
        &["wallet", "alice", "send"],
        &["wallet", "alice", "sign"],
        &["wallet", "verify"],
        &["wallet", "alice", "quantum"],
        &["wallet", "alice", "quantum", "register"],
        &["wallet", "verify", "quantum"],
        &["convert"],
        &["vma"],
        &["vms"],
        &["vms", "fmt"],
        &["vma", "dump"],
    ] {
        let a = success(run(&[cmd, &["-h"]].concat(), &[]));
        let b = success(run(&[cmd, &["--help"]].concat(), &[]));
        let topic = run(&[&["help"][..], cmd].concat(), &[]);
        assert!(topic.stderr.is_empty());
        assert_eq!(a, b);
        assert_eq!(a, success(topic));
        assert!(String::from_utf8(a).unwrap().contains("\nUsage:\n"));
    }
}

#[test]
fn collection_registry_is_independent_of_the_wallet_vault() {
    let dir = std::env::temp_dir().join(format!("vimmer-collections-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".vimmer")).unwrap();
    let address =
        vimmer_wallet::explorer::TonAddress::new(0, [9; 32].into()).to_base64(false, true, true);
    let path = dir.join(".vimmer/collections.json");
    let entries = serde_json::json!({
        "collections": [{"name": "genesis", "network": "testnet", "address": address}]
    });
    std::fs::write(&path, entries.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vimmer"))
            .arg("collection")
            .args(args)
            .env("HOME", &dir)
            .env("VIMMER_WALLET_VAULT", "")
            .output()
            .unwrap()
    };
    assert_eq!(success(run(&[])), success(run(&["list"])));
    assert_eq!(
        success(run(&["genesis", "address"])),
        format!("{address}\n").as_bytes()
    );
    assert!(!run(&["add", "duplicate", &address]).status.success());
    assert!(!run(&["add", "broken", "bad-address"]).status.success());
    success(run(&["rename", "genesis", "originals"]));
    assert!(!run(&["genesis", "address"]).status.success());
    assert_eq!(
        success(run(&["originals", "address"])),
        format!("{address}\n").as_bytes()
    );
    let mut name = "originals";
    for reserved in ["list", "add", "rename", "upgrade", "remove"] {
        success(run(&["rename", name, reserved]));
        name = reserved;
        assert_eq!(
            success(run(&["--name", name, "address"])),
            format!("{address}\n").as_bytes()
        );
        assert!(!run(&[name, "address"]).status.success());
    }
    assert_eq!(success(run(&[])), success(run(&["list"])));
    assert!(!run(&["--name"]).status.success());
    success(run(&["remove", "remove"]));
    assert!(!run(&["--name", "remove", "address"]).status.success());
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn collection_upgrade_validates_arguments_before_the_network() {
    let dir = std::env::temp_dir().join(format!("vimmer-upgrade-{}", std::process::id()));
    std::fs::create_dir_all(dir.join(".vimmer")).unwrap();
    let address =
        vimmer_wallet::explorer::TonAddress::new(0, [11; 32].into()).to_base64(false, true, true);
    std::fs::write(
        dir.join(".vimmer/collections.json"),
        serde_json::json!({
            "collections": [{"name": "genesis", "network": "testnet", "address": address}]
        })
        .to_string(),
    )
    .unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vimmer"))
            .arg("collection")
            .args(args)
            .env("HOME", &dir)
            .env_remove("VIMMER_WALLET_VAULT")
            .output()
            .unwrap()
    };
    let fails_with = |args: &[&str], message: &str| {
        let output = run(args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && output.stdout.is_empty() && error.contains(message),
            "{args:?}: {error}"
        );
    };
    fails_with(&["upgrade"], "select a collection");
    fails_with(&["genesis", "upgrade"], "requires a component");
    fails_with(&["--name", "genesis", "upgrade"], "requires a component");
    fails_with(&["genesis", "upgrade", "pricing"], "unknown component");
    fails_with(
        &[
            "--name",
            "genesis",
            "upgrade",
            "validator",
            "--release",
            "2",
        ],
        "takes no arguments",
    );
    // The vault is checked before any chain request.
    fails_with(&["genesis", "upgrade", "validator"], "Vault not found");
    for (args, usage) in [
        (
            &["genesis", "upgrade", "--help"][..],
            "Usage:\n  vimmer collection NAME upgrade validator\n",
        ),
        (
            &["--name", "genesis", "upgrade", "-h"],
            "Usage:\n  vimmer collection --name NAME upgrade validator\n",
        ),
        (
            &["upgrade", "--help"],
            "Usage:\n  vimmer collection NAME upgrade validator\n",
        ),
    ] {
        let help = String::from_utf8(success(run(args))).unwrap();
        assert!(help.contains(usage), "{args:?}: {help}");
        for step in ["Deploy", "Switch", "Inherit", "Repeat the same command"] {
            assert!(help.contains(step), "{args:?}: {step}");
        }
    }
    assert!(
        !run(&["--name", "bad name", "upgrade", "--help"])
            .status
            .success()
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn wallet_uses_selected_vault_and_aligns_public_accounts() {
    use vimmer_wallet::{Network, Recovery, Vault};
    let dir = std::env::temp_dir().join(format!("vimmer-wallet-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let path = dir.join("selected.vault");
    let run_wallet = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_vimmer"))
            .arg("wallet")
            .args(args)
            .env("HOME", &dir)
            .env("VIMMER_WALLET_VAULT", &path)
            .output()
            .unwrap()
    };
    assert!(!run_wallet(&[]).status.success());
    assert!(!run_wallet(&["init"]).status.success()); // Secrets require a terminal.
    assert!(!path.exists());
    Vault::init(&path, "fixture").unwrap();
    let mut vault = Vault::unlock(&path, "fixture").unwrap();
    vault
        .accounts
        .import("main", Network::Mainnet, Recovery::generate().unwrap())
        .unwrap();
    vault
        .accounts
        .counterpart("longer-test", Network::Testnet, "main")
        .unwrap();
    let main = vault.accounts.get("main").unwrap().address.clone();
    let test = vault.accounts.get("longer-test").unwrap().address.clone();
    vault.save("fixture").unwrap();
    let fails_with = |args: &[&str], message: &str| {
        let output = run_wallet(args);
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(
            !output.status.success() && error.contains(message),
            "{args:?}: {error}"
        );
    };
    fails_with(&["--sync", "--sync"], "Duplicate option --sync");
    fails_with(
        &["main", "balance", "--verbose", "--verbose"],
        "Duplicate option --verbose",
    );
    fails_with(&["main", "info", "--sync", "--json"], "Unexpected argument");
    let deploy = [
        "longer-test",
        "deploy",
        "genesis",
        "--treasury",
        "main",
        "--mint-price",
        "0.1",
    ];
    fails_with(&deploy, "expected deploy");
    fails_with(&[&deploy[..], &["TON"]].concat(), "expected deploy");
    fails_with(
        &[&deploy[..], &["GRAM"]].concat(),
        "cannot transfer between networks",
    );
    fails_with(
        &[
            "main",
            "deploy",
            "genesis",
            "--mint-price",
            "1",
            "GRAM",
            "--treasury",
            "main",
        ],
        "testnet wallet",
    );
    fails_with(
        &[
            "longer-test",
            "deploy",
            "genesis",
            "--treasury",
            "longer-test",
            "--mint-price",
            "0.01",
            "GRAM",
        ],
        "minimum mint price",
    );
    for op in ["history", "info"] {
        fails_with(
            &["main", op, "--testnet"],
            "cannot change a named account's network",
        );
        fails_with(&[op, "main"], &format!("vimmer wallet NAME {op}"));
    }
    for args in [
        &["address", "main"][..],
        &["sign", "main", "hello"],
        &["send", "main", "1", "GRAM", "longer-test"],
        &["main", "send", "1", "GRAM", "to", "longer-test"],
        &["quantum", "register", "main"],
        &["quantum", "verify", "main"],
    ] {
        fails_with(args, "Invalid wallet command");
    }
    let expected = format!(
        "NAME         NETWORK  ADDRESS\nmain         mainnet  {main}\nlonger-test  testnet  {test}\n"
    );
    assert_eq!(success(run_wallet(&["list"])), expected.as_bytes());
    assert_eq!(
        success(run_wallet(&["main", "address"])),
        format!("{main}\n").as_bytes()
    );
    assert!(success(run_wallet(&["main", "qr"])).len() > 100);
    let vault = Vault::unlock(&path, "fixture").unwrap();
    let signature = vault.accounts.sign_text("main", "hello").unwrap();
    drop(vault);
    assert_eq!(
        success(run_wallet(&["verify", "main", "hello", &signature])),
        b"Valid signature\n"
    );
    assert!(
        !run_wallet(&["verify", "longer-test", "hello", &signature])
            .status
            .success()
    );
    fails_with(&["main", "sign", "hello"], "interactive terminal");
    fails_with(
        &["main", "send", "1", "GRAM", "longer-test"],
        "cannot transfer between networks",
    );
    assert!(
        !run_wallet(&["main", "send", "0", "GRAM", "main"])
            .status
            .success()
    );
    for args in [
        ["main", "quantum", "register"],
        ["verify", "quantum", "main"],
    ] {
        let result = run_wallet(&args);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("interactive terminal"));
    }
    assert!(!run_wallet(&["export", "main"]).status.success());
    fails_with(&["init"], "Vault already exists");
    fails_with(&["password"], "interactive terminal");
    fails_with(&["--name"], "--name requires a name");
    assert_eq!(
        success(run_wallet(&["--name", "main", "address"])),
        format!("{main}\n").as_bytes()
    );

    let mut name = "main";
    for next in ["init", "password", "info", "list", "verify"] {
        let mut vault = Vault::unlock(&path, "fixture").unwrap();
        vault.accounts.rename(name, next).unwrap();
        vault.save("fixture").unwrap();
        name = next;
        assert_eq!(
            success(run_wallet(&["--name", name, "address"])),
            format!("{main}\n").as_bytes()
        );
    }
    fails_with(&["verify", "address"], "Invalid verification arguments");
    fails_with(
        &["--name", "verify", "deploy"],
        "vimmer wallet --name verify deploy --help",
    );
    let help = String::from_utf8(success(run_wallet(&[
        "--name", "verify", "address", "--help",
    ])))
    .unwrap();
    assert!(help.contains("vimmer wallet --name NAME address"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn structured_help_and_diagnostics_are_actionable() {
    let help = String::from_utf8(success(run(&["wallet", "--help"], &[]))).unwrap();
    for section in [
        "Account operations:",
        "Defaults:",
        "Networks:",
        "Vault:",
        "Security:",
    ] {
        assert!(help.contains(section), "{section}");
    }
    assert!(help.contains("VIMMER_WALLET_VAULT") && help.contains("try passwords offline"));
    assert!(help.contains("--sync") && help.contains("--verbose") && help.contains("background"));
    for (args, reason, action) in [
        (
            &["wallet", "alice", "send", "10", "GRAM"][..],
            "Missing destination",
            "send AMOUNT GRAM DESTINATION",
        ),
        (
            &["wallet", "alice", "history", "--limit", "0"],
            "Invalid value for --limit",
            "vimmer wallet alice history --help",
        ),
        (
            &["convert", "/nonexistent-vimmer-missing/invalid.png"],
            "Cannot open input file",
            "Check the filename",
        ),
    ] {
        let out = run(args, &[]);
        assert!(!out.status.success() && out.stdout.is_empty());
        let message = String::from_utf8(out.stderr).unwrap();
        assert!(
            message.starts_with("Error: ") && message.contains(reason) && message.contains(action),
            "{message}"
        );
    }
}

#[test]
fn help_separates_desktop_controls_and_developer_flags() {
    let root = String::from_utf8(success(run(&["--help"], &[]))).unwrap();
    for heading in ["Commands:", "Desktop options:", "Help:", "Examples:"] {
        assert!(root.contains(heading));
    }
    assert_eq!(root.as_bytes(), success(run(&["--mute", "--help"], &[])));
    assert!(root.contains("help controls") && root.contains("help smoke"));
    assert!(!root.contains("h j k l") && !root.contains("--smoke-test"));

    let controls = String::from_utf8(success(run(&["help", "controls"], &[]))).unwrap();
    assert!(controls.contains("h j k l") && controls.contains("Cmd/Ctrl+V"));
    assert!(controls.contains("clear Canvas ink"));
    assert!(controls.contains("Finish Canvas playback without the animation"));
    let smoke = String::from_utf8(success(run(&["help", "smoke"], &[]))).unwrap();
    assert!(smoke.contains("--smoke-test") && smoke.contains("--smoke-ink-offscreen"));
    assert!(smoke.contains("--smoke-canvas") && smoke.contains("Check Canvas drawing"));
    assert!(smoke.contains("Check Levels and Canvas return via Esc"));
    #[cfg(feature = "canvas-grid-trial")]
    assert!(smoke.contains("--perf-compact-canvas-grid") && smoke.contains("compact Canvas grid"));
    #[cfg(feature = "settled-payload-trial")]
    assert!(smoke.contains("--perf-compact-settled-payload"));
}

#[test]
fn help_explains_file_handling_and_compile_budget() {
    let fmt = String::from_utf8(success(run(&["help", "vms", "fmt"], &[]))).unwrap();
    assert!(fmt.contains("A single named input is modified in place."));
    assert!(fmt.contains("vimmer vms fmt art.vms -"));

    let compile = String::from_utf8(success(run(&["help", "convert"], &[]))).unwrap();
    assert!(compile.contains("Binary output must go to a file or pipe"));
    assert!(compile.contains("--max-moves <N>"));
    assert!(compile.contains(&format!(
        "Default: {} moves",
        vimmer_script::DEFAULT_COMPILE_MOVES
    )));
}

#[test]
fn invalid_cli_usage_points_to_the_relevant_help_page() {
    for (args, problem, hint) in [
        (&["vms"][..], "requires a subcommand", "vimmer vms --help"),
        (
            &["wallet", "create", "a", "--bogus"],
            "specify --mainnet or --testnet",
            "vimmer wallet --help",
        ),
        (
            &["wallet", "create", "a", "--mainnet", "--testnet"],
            "invalid account options",
            "vimmer wallet --help",
        ),
        (&["--bogus"], "Unknown option: --bogus", "vimmer --help"),
        (
            &["serve", "--port", "invalid"],
            "--port requires",
            "vimmer serve --help",
        ),
        (
            &["convert", "--fit"],
            "--fit requires a value",
            "vimmer convert --help",
        ),
        (
            &["convert", "--format", "csv"],
            "unknown option: --format",
            "vimmer convert --help",
        ),
        (
            &["vma", "bogus"],
            "unknown subcommand: bogus",
            "vimmer vma --help",
        ),
        (
            &["serve", "--bogus"],
            "unknown option: --bogus",
            "vimmer serve --help",
        ),
        (
            &["convert", "--bogus"],
            "unknown option: --bogus",
            "vimmer convert --help",
        ),
        (
            &["convert", "--from", "vms", "--bogus"],
            "unknown option: --bogus",
            "vimmer convert --help",
        ),
        (
            &["help", "vms", "bogus"],
            "unknown help topic: bogus",
            "vimmer vms --help",
        ),
        (
            &["help", "bogus"],
            "unknown help topic: bogus",
            "vimmer --help",
        ),
    ] {
        let out = run(args, &[]);
        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(
            stderr.contains(problem) && stderr.contains(hint),
            "{stderr}"
        );
    }
}

#[test]
fn pipe_geometry_and_formats() {
    let im = image::GrayImage::from_raw(4, 2, vec![0, 255, 255, 0, 255, 255, 255, 255]).unwrap();
    for fmt in [
        image::ImageFormat::Png,
        image::ImageFormat::Jpeg,
        image::ImageFormat::Bmp,
    ] {
        let mut data = Cursor::new(Vec::new());
        im.write_to(&mut data, fmt).unwrap();
        let script = success(run(&["convert", "--fit", "2x1"], data.get_ref()));
        let bin = success(run(&["convert", "--from", "vms", "-", "-"], &script));
        assert!(bin.starts_with(vimmer_script::MAGIC));
        let strokes = String::from_utf8(success(run(&["vma", "dump"], &bin))).unwrap();
        let lines: Vec<_> = strokes
            .lines()
            .filter(|l| {
                let c: Vec<_> = l.split_whitespace().collect();
                c[..2] != c[2..]
            })
            .collect();
        assert_eq!(lines, ["0 1 1 1", "3 1 4 1"]);
    }
}
#[test]
fn convert_rejects_gif_input_and_output() {
    let help = success(run(&["convert", "--help"], b""));
    let help = String::from_utf8_lossy(&help).to_lowercase();
    assert!(!help.contains("gif") && !help.contains("--duration"));

    // A complete 1×1 GIF. Detection uses the content, not a filename.
    let gif = b"GIF89a\x01\x00\x01\x00\x80\x00\x00\x00\x00\x00\xff\xff\xff\x2c\x00\x00\x00\x00\x01\x00\x01\x00\x00\x02\x02\x44\x01\x00\x3b";
    for (args, input, expected) in [
        (
            &["convert"][..],
            &gif[..],
            "expected SVG, JPEG, still PNG, still WebP, BMP, or Netpbm",
        ),
        (
            &["convert", "-", "drawing.GIF"][..],
            &b"P1\n1 1\n1\n"[..],
            "expected output format",
        ),
        (
            &["convert", "--duration", "5"][..],
            &b""[..],
            "unknown option: --duration",
        ),
    ] {
        let out = run(args, input);
        assert!(!out.status.success() && out.stdout.is_empty(), "{args:?}");
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(stderr.contains(expected), "{stderr}");
    }
}

#[test]
fn convert_netpbm_matches_png() {
    let args = ["convert", "--fit", "2x1"];
    let gray = image::GrayImage::from_raw(4, 2, vec![0, 255, 255, 0, 255, 255, 255, 255]).unwrap();
    let mut png = Cursor::new(Vec::new());
    gray.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let expected = success(run(&args, png.get_ref()));

    for (format, data) in [
        ("plain PBM", &b"P1\n4 2\n1 0 0 1\n0 0 0 0\n"[..]),
        ("plain PGM", b"P2\n4 2\n15\n0 10 15 0\n15 15 15 15\n"),
        (
            "plain PPM",
            b"P3\n4 2\n255\n0 0 0  0 255 0  255 255 255  0 0 0\n\
              255 255 255  255 255 255  255 255 255  255 255 255\n",
        ),
        ("raw PBM", b"P4\n4 2\n\x90\x00"),
        (
            "16-bit PGM",
            b"P5\n4 2\n1023\n\x00\x00\x02\xaa\x03\xff\x00\x00\
              \x03\xff\x03\xff\x03\xff\x03\xff",
        ),
        (
            "raw PPM",
            b"P6\n4 2\n255\n\x00\x00\x00\x00\xff\x00\xff\xff\xff\x00\x00\x00\
              \xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff\xff",
        ),
        (
            "PAM with alpha",
            b"P7\nWIDTH 4\nHEIGHT 2\nDEPTH 2\nMAXVAL 255\nTUPLTYPE GRAYSCALE_ALPHA\nENDHDR\n\
              \x00\xff\x00\x00\xff\xff\x00\xff\x00\x00\x00\x00\x00\x00\x00\x00",
        ),
    ] {
        assert_eq!(success(run(&args, data)), expected, "{format}");
    }
}

#[test]
fn convert_rejects_malformed_bmp_and_netpbm() {
    for input in [
        &b"BM"[..],
        b"P6\n4 2\n255\n\xff",       // Truncated pixel data.
        b"P5\n0 2\n255\n",           // Empty image.
        b"P5\n100000 100000\n255\n", // Exceeds the decoder allocation guard.
    ] {
        let out = run(&["convert"], input);
        assert_eq!(out.status.code(), Some(1), "{input:?}: {out:?}");
        assert!(out.stdout.is_empty());
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

#[test]
fn convert_rejects_csv_input() {
    let output = run(&["convert"], b"0,255\n");
    assert!(!output.status.success() && output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).contains("expected SVG, JPEG"));
}

#[test]
fn convert_text_fits_each_utf8_symbol_and_preserves_lines() {
    fn bounds(script: &[u8]) -> [i64; 2] {
        let source = std::str::from_utf8(script).unwrap();
        let mut min = [i64::MAX; 2];
        let mut max = [i64::MIN; 2];
        vimmer_script::trace(source, 100_000, |step| {
            if step.ink & 1 != 0 {
                for i in 0..2 {
                    min[i] = min[i].min(step.from[i]).min(step.to[i]);
                    max[i] = max[i].max(step.from[i]).max(step.to[i]);
                }
            }
        })
        .unwrap();
        assert!(min[0] < max[0]);
        [max[0] - min[0], max[1] - min[1]]
    }

    let glyph = "e\u{301}".as_bytes();
    let one = success(run(&["convert", "--text"], glyph));
    assert_eq!(
        one,
        success(run(&["convert", "--fit", "24x24", "--text"], glyph))
    );
    let horizontal = success(run(&["convert", "--text"], "e\u{301}e\u{301}".as_bytes()));
    let vertical = success(run(&["convert", "--text"], "e\u{301}\ne\u{301}".as_bytes()));
    assert_eq!(
        vertical,
        success(run(
            &["convert", "--text"],
            "e\u{301}\r\ne\u{301}".as_bytes()
        ))
    );
    let [w, h] = bounds(&one);
    assert!(w <= 48 && h <= 48);
    let [two_w, two_h] = bounds(&horizontal);
    assert_eq!(two_h, h);
    assert!(
        two_w > w && two_w < w + 48,
        "adjacent letters use the font advance"
    );
    assert_eq!(bounds(&vertical), [w, h + 56]);
    let width_of = |text: &str| bounds(&success(run(&["convert", "--text"], text.as_bytes())))[0];
    let narrow = width_of("ll");
    assert!(
        narrow < width_of("WW") * 3 / 4,
        "narrow letters do not occupy full-width slots"
    );
    assert!(
        width_of("Hello") < 180,
        "text no longer uses full-width slots"
    );
    assert!(
        width_of("l l") > narrow,
        "explicit spaces retain a word gap"
    );
    assert_eq!(width_of("l\tl"), width_of("l    l"));
    let small = bounds(&success(run(
        &["convert", "--text", "--fit", "10x12"],
        glyph,
    )));
    assert!(small[0] <= 20 && small[1] <= 24 && small[0] < w);
    let binary = success(run(&["convert", "--from", "vms"], &vertical));
    assert!(binary.starts_with(vimmer_script::MAGIC));
}

#[test]
fn convert_text_reports_invalid_input_and_fit() {
    for (args, input, diagnostic) in [
        (&["--text"][..], &b"\xff"[..], "utf-8"),
        (&["--text"], &b"  \n  "[..], "no drawable ink"),
        (&["--text"], "\u{10ffff}".as_bytes(), "font"),
        (&["--text", "--fit", "513x24"], &b"a"[..], "text --fit"),
        (
            &["--text", "--threshold", "20"],
            &b"a"[..],
            "applies to images",
        ),
    ] {
        let output = run(&[&["convert"][..], args].concat(), input);
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&output.stderr)
                .to_lowercase()
                .contains(diagnostic)
        );
    }
}

#[test]
fn convert_renders_svg_at_the_fit_grid_before_thresholding() {
    let svg = concat!(
        "\u{feff}<?xml version=\"1.0\"?>\n<!-- vector fixture -->\n",
        r#"<v:svg xmlns:v="http://www.w3.org/2000/svg" viewBox="10 20 4 2">"#,
        r#"<v:path d="M10 20h1v1h-1z M13 20h1v1h-1z"/></v:svg>"#,
    );
    let image = image::GrayImage::from_raw(4, 2, vec![0, 255, 255, 0, 255, 255, 255, 255]).unwrap();
    let mut png = Cursor::new(Vec::new());
    image.write_to(&mut png, image::ImageFormat::Png).unwrap();
    let args = ["convert", "--fit", "2x1"];
    let script = success(run(&args, svg.as_bytes()));
    assert_eq!(script, success(run(&args, png.get_ref())));
    assert_eq!(
        success(run(&["convert", "--threshold", "0"], svg.as_bytes())),
        b"\n"
    );

    let asset = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/vimmy.svg");
    let drawing = success(run(&["convert", asset], b""));
    assert_eq!(
        drawing,
        success(run(&["convert"], include_bytes!("../assets/vimmy.svg")))
    );
    let picture = success(run(&["convert", "--from", "vms"], &drawing));
    assert!(picture.starts_with(vimmer_script::MAGIC));
    assert!(picture.len() > vimmer_script::MAGIC.len());
}

#[test]
fn convert_svg_never_loads_references_and_rejects_unsupported_vectors() {
    let asset = concat!(env!("CARGO_MANIFEST_DIR"), "/assets/vimmy.svg");
    let input = format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="76" height="76">
        <image href="{asset}" width="76" height="76"/>
        <image href="data:image/svg+xml,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20width%3D%221%22%20height%3D%221%22%3E%3Crect%20width%3D%221%22%20height%3D%221%22%2F%3E%3C%2Fsvg%3E" width="76" height="76"/>
        </svg>"#,
    );
    assert_eq!(success(run(&["convert"], input.as_bytes())), b"\n");
    for (input, message) in [
        (
            r#"<svg xmlns="http://www.w3.org/2000/svg">"#,
            "invalid SVG XML",
        ),
        (
            r#"<!DOCTYPE svg [<!ENTITY hidden SYSTEM "file:///ignored">]><svg xmlns="http://www.w3.org/2000/svg"/>"#,
            "invalid SVG XML",
        ),
        (
            r#"<svg xmlns="http://www.w3.org/2000/svg"><pattern id="p"/></svg>"#,
            "SVG <pattern> is not supported",
        ),
    ] {
        let out = run(&["convert"], input.as_bytes());
        assert!(!out.status.success() && out.stdout.is_empty());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains(message),
            "{out:?}"
        );
    }
}

#[test]
fn convert_rejects_animated_png() {
    // A two-frame, one-pixel grayscale PNG (black, then white).
    let apng = b"\x89PNG\r\n\x1a\n\
        \x00\x00\x00\x0dIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x00\x00\x00\x00:~\x9bU\
        \x00\x00\x00\x08acTL\x00\x00\x00\x02\x00\x00\x00\x00\xf3\x8d\x93p\
        \x00\x00\x00\x1afcTL\x00\x00\x00\x00\x00\x00\x00\x01\x00\x00\x00\x01\
        \x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x0a\x00\x00Z\x7f0\xd0\
        \x00\x00\x00\x0aIDATx\x9cc`\x00\x00\x00\x02\x00\x01H\xaf\xa4q\
        \x00\x00\x00\x1afcTL\x00\x00\x00\x01\x00\x00\x00\x01\x00\x00\x00\x01\
        \x00\x00\x00\x00\x00\x00\x00\x00\x00\x01\x00\x0a\x00\x00\xc1\x0c\xda\x04\
        \x00\x00\x00\x0efdAT\x00\x00\x00\x02x\x9cc\xf8\x0f\x00\x01\x01\x01\x00\xc3'\xbd\xc4\
        \x00\x00\x00\x00IEND\xaeB`\x82";
    let out = run(&["convert"], apng);
    assert!(!out.status.success());
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("animated PNG (APNG) is not supported"));
}

#[test]
fn convert_applies_jpeg_exif_orientation_before_fit() {
    let source = image::GrayImage::from_fn(12, 8, |x, y| {
        image::Luma([if x < 4 && y < 6 { 0 } else { 255 }])
    });
    let mut jpeg = Cursor::new(Vec::new());
    source
        .write_to(&mut jpeg, image::ImageFormat::Jpeg)
        .unwrap();
    let jpeg = jpeg.into_inner();
    let decoded = image::load_from_memory_with_format(&jpeg, image::ImageFormat::Jpeg).unwrap();
    let args = ["convert", "--fit", "6x3"];
    let untagged = success(run(&args, &jpeg));

    for (orientation, upright) in [(2, decoded.fliph()), (6, decoded.rotate90())] {
        // Insert an APP1 Exif segment after SOI, containing one little-endian SHORT tag (0x0112).
        let mut tagged = jpeg[..2].to_vec();
        tagged.extend_from_slice(
            b"\xff\xe1\x00\x22Exif\x00\x00II\x2a\x00\x08\x00\x00\x00\
            \x01\x00\x12\x01\x03\x00\x01\x00\x00\x00",
        );
        tagged.extend_from_slice(&[orientation, 0, 0, 0, 0, 0, 0, 0]);
        tagged.extend_from_slice(&jpeg[2..]);

        let mut png = Cursor::new(Vec::new());
        upright.write_to(&mut png, image::ImageFormat::Png).unwrap();
        let expected = success(run(&args, png.get_ref()));
        assert_ne!(expected, untagged, "orientation {orientation}");
        assert_eq!(
            success(run(&args, &tagged)),
            expected,
            "orientation {orientation}"
        );
    }
}

#[test]
fn decompile_round_trip_through_pipes() {
    for script in [
        "",
        "'glhg",
        "'glkg",
        "gkljhg",
        "f;hj;f;kl;'gssjlhgfl",
        include_str!("../assets/vimmy.vms"),
    ] {
        let pic = success(run(&["convert", "--from", "vms"], script.as_bytes()));
        let redraw = success(run(&["convert", "--from", "vma", "-", "-"], &pic));
        assert_eq!(success(run(&["convert", "--from", "vms"], &redraw)), pic);
    }
    // Dump remains literal; recompiling the decompiled isolated dot anchors it.
    let dot = b"VMA\x01\xff\x00\x10";
    assert_eq!(success(run(&["vma", "dump"], dot)), b"1 1 1 1\n");
    let redraw = success(run(&["convert", "--from", "vma"], dot));
    assert_eq!(
        success(run(&["convert", "--from", "vms"], &redraw)),
        b"VMA\x01\xe0"
    );
}
#[test]
fn off_axis_strokes_round_trip_through_vms() {
    let line = b"VMA\x01\xfe\x08\x00\x10\x42\xb0";
    assert_eq!(success(run(&["vma", "dump"], line)), b"0 2 1 0\n");
    let script = success(run(&["convert", "--from", "vma"], line));
    assert_eq!(success(run(&["convert", "--from", "vms"], &script)), line);
}

#[test]
fn decompile_draws_rows_from_the_top_and_alternates_direction() {
    // Two disjoint spans per row, originally drawn from the bottom up.
    let pic = success(run(&["convert", "--from", "vms"], b"l'galgl'gfkgh'gahgh"));
    let redraw = success(run(&["convert", "--from", "vma"], &pic));
    assert_eq!(redraw, b"l'galgl'gfjgh'gahgh\n");
    assert_eq!(success(run(&["convert", "--from", "vms"], &redraw)), pic);
}

#[test]
fn decompile_starts_verticals_and_both_diagonal_slopes_at_the_top() {
    for (up, down) in [("k", "j\n"), (";kl;", ";hj;\n"), (";hk;", ";jl;\n")] {
        let pic = success(run(&["convert", "--from", "vms"], up.as_bytes()));
        let redraw = success(run(&["convert", "--from", "vma"], &pic));
        assert_eq!(redraw, down.as_bytes());
        assert_eq!(success(run(&["convert", "--from", "vms"], &redraw)), pic);
    }
}

#[test]
fn plain_actions_compile_without_a_cycle() {
    let plain = success(run(&["convert", "--from", "vms"], b"kljh"));
    let batched = success(run(&["convert", "--from", "vms"], b"gkljhg"));
    assert_eq!(plain, batched);

    let old = run(&["vma", "compile"], b"");
    assert!(!old.status.success());
    assert!(String::from_utf8_lossy(&old.stderr).contains("vimmer convert"));
}

#[test]
fn offline_cycles_are_exact_or_fail_the_execution_budget() {
    for (source, moves) in [
        (format!("{}glg", "d".repeat(200)), 1001),
        (format!("g{}g", "l".repeat(1025)), 1025),
        (
            format!("{}g{}glgg", "d".repeat(200), "d".repeat(60)),
            301301,
        ),
    ] {
        let expected = success(run(&["convert", "--from", "vms"], &vec![b'l'; moves]));
        let args = [
            "convert",
            "--from",
            "vms",
            "--max-moves",
            &moves.to_string(),
        ];
        assert_eq!(success(run(&args, source.as_bytes())), expected);
        let fail = run(
            &[
                "convert",
                "--from",
                "vms",
                "--max-moves",
                &(moves - 1).to_string(),
            ],
            source.as_bytes(),
        );
        assert!(!fail.status.success() && fail.stdout.is_empty());
        assert!(String::from_utf8_lossy(&fail.stderr).contains("execution budget"));
    }
}

#[test]
fn compile_explains_bad_syntax_with_a_source_excerpt() {
    for (source, message, location, snippet, help) in [
        (
            "l\r\n  ;k’ ;\r\n",
            "unknown command '’'",
            "<stdin>:2:5",
            "2  |   ;k’ ;",
            "use a straight apostrophe",
        ),
        (
            "l\n 'g\n kl",
            "unclosed cycle",
            "<stdin>:2:3",
            "2  |  'g",
            "unprefixed `g`",
        ),
        (
            "l;h",
            "unclosed link",
            "<stdin>:1:2",
            "1  | l;h",
            "close the link",
        ),
        (
            "(kl",
            "unknown command '('",
            "<stdin>:1:1",
            "1  | (kl",
            "use semicolons",
        ),
    ] {
        let output = run(&["convert", "--from", "vms"], source.as_bytes());
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(stderr.starts_with("error: "), "{stderr}");
        for expected in [message, location, snippet, "^", help] {
            assert!(
                stderr.contains(expected),
                "{expected:?} missing from {stderr}"
            );
        }
    }

    let invalid_utf8 = run(&["convert", "--from", "vms"], b"l\n \xff");
    assert!(!invalid_utf8.status.success());
    let diagnostic = String::from_utf8(invalid_utf8.stderr).unwrap();
    assert!(diagnostic.contains("not valid UTF-8"));
    assert!(diagnostic.contains("<stdin>:2:2"));
}

#[test]
fn fmt_uses_stdio_or_formats_one_named_file_in_place() {
    let input = b"ag ag l g k g";
    let formatted = b"ag\n  ag\n    l\n  g\n  k\ng\n";
    assert_eq!(success(run(&["vms", "fmt"], input)), formatted);

    let dir = std::env::temp_dir().join(format!("vimmer-fmt-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
    let temp = Temp(dir);
    let file = temp.0.join("example.vms");
    let name = file.to_str().unwrap();
    std::fs::write(&file, input).unwrap();
    assert_eq!(success(run(&["vms", "fmt", name, "-"], b"")), formatted);
    assert_eq!(std::fs::read(&file).unwrap(), input);
    assert!(success(run(&["vms", "fmt", name], b"")).is_empty());
    assert_eq!(std::fs::read(&file).unwrap(), formatted);

    std::fs::write(&file, b"l\n;k!;").unwrap();
    let output = run(&["vms", "fmt", name], b"");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("{name}:2:3")));
    assert_eq!(std::fs::read(&file).unwrap(), b"l\n;k!;");
}

#[test]
fn only_convert_handles_compile_and_decompile() {
    for args in [["vms", "compile"], ["vma", "decompile"]] {
        let out = run(&args, b"");
        assert!(!out.status.success());
        assert!(String::from_utf8_lossy(&out.stderr).contains("vimmer convert"));
    }
}

#[test]
fn vimmy_exports_match_from_source_and_compiled_strokes() {
    let source = include_bytes!("../assets/vimmy.vms");
    let vma = success(run(&["convert", "assets/vimmy.vms", "--to", "vma"], b""));
    let export = |kind, format, bytes: &[u8]| {
        success(run(&["convert", "--from", kind, "--to", format], bytes))
    };
    for format in ["svg", "png", "webp"] {
        let image = export("vms", format, source);
        assert_eq!(image, export("vma", format, &vma));
        if format == "svg" {
            assert!(
                String::from_utf8(image)
                    .unwrap()
                    .contains("stroke-linecap=\"round\"")
            );
        } else {
            let decoded = image::load_from_memory(&image).unwrap().to_rgba8();
            assert_eq!(decoded.dimensions(), (512, 512));
            assert_eq!(decoded[(0, 0)][3], 0);
            assert!(decoded.pixels().any(|p| p[3] == 255));
            let script = success(run(&["convert"], &image));
            let binary = success(run(&["convert", "--to", "vma"], &image));
            assert_eq!(binary, export("vms", "vma", &script));
            if format == "webp" {
                assert_eq!(binary, vma);
                assert_eq!(script, export("vma", "vms", &vma));
            }
        }
    }
}

#[test]
fn webp_preserves_noncanonical_vma_and_supports_pixel_import() {
    // A translated stroke with an odd byte count exercises RIFF padding.
    let original = b"VMA\x01\xff\x01\x80\x01\x00";
    let webp = success(run(&["convert", "--from", "vma", "--to", "webp"], original));
    assert_eq!(webp.len() % 2, 0);
    assert_eq!(success(run(&["convert", "--to", "vma"], &webp)), original);
    let mut plain = Cursor::new(Vec::new());
    image::load_from_memory(&webp)
        .unwrap()
        .write_to(&mut plain, image::ImageFormat::WebP)
        .unwrap();
    let sampled = success(run(&["convert", "--to", "vma"], plain.get_ref()));
    assert_ne!(sampled, original);
    assert_eq!(
        success(run(&["convert", "--to", "vma", "--fit", "180x180"], &webp)),
        sampled
    );
}

#[test]
fn webp_rejects_broken_duplicate_and_stale_drawings() {
    let vma = b"VMA\x01\xc0\x08";
    let webp = success(run(&["convert", "--from", "vma", "--to", "webp"], vma));
    let end = webp.len() - vma.len() % 2; // RIFF pads odd-sized chunks.
    let offset = end - vma.len();
    assert_eq!(&webp[offset..end], vma);
    let reject = |bytes: &[u8], message: &str| {
        let output = run(&["convert", "--to", "vma"], bytes);
        assert!(!output.status.success() && output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains(message));
    };
    reject(&webp[..webp.len() - 1], "truncated WebP");
    let mut broken = webp.clone();
    broken[offset] = 0;
    reject(&broken, "invalid embedded VMA");
    let mut stale = webp.clone();
    stale[end - 1] = 10;
    reject(&stale, "does not match preview");
    let mut duplicate = webp.clone();
    duplicate.extend_from_slice(&webp[offset - 8..]);
    let len = (duplicate.len() - 8) as u32;
    duplicate[4..8].copy_from_slice(&len.to_le_bytes());
    reject(&duplicate, "duplicate WebP VMA");
}

#[test]
fn convert_selects_formats_by_path_and_protects_files() {
    let dir = std::env::temp_dir().join(format!("vimmer-convert-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let file = |name| dir.join(name).to_str().unwrap().to_string();
    let (binary, script, webp) = (
        file("drawing.vma"),
        file("drawing.vms"),
        file("drawing.webp"),
    );
    let src = "assets/vimmy.vms";
    for (from, to) in [(src, &binary), (&binary, &script), (&script, &webp)] {
        assert!(success(run(&["convert", from, to], b"")).is_empty());
    }
    let bytes = std::fs::read(&webp).unwrap();
    assert_eq!(
        image::guess_format(&bytes).unwrap(),
        image::ImageFormat::WebP
    );
    assert!(
        !run(&["convert", &binary, "--to", "png", &webp], b"")
            .status
            .success()
    );
    assert!(!run(&["convert", &webp, &webp], b"").status.success());
    assert_eq!(std::fs::read(&webp).unwrap(), bytes);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn invalid_input_fails_cleanly() {
    for (args, input) in [
        (&["convert", "--threshold", "256"][..], &[][..]),
        (&["convert", "--fit", "0x1"], &[]),
        (&["vma", "dump"], b"invalid"),
        (&["convert", "--from", "vma"], b"invalid"),
        (&["vma", "decode"], b"VMA\x01"),
        (&["convert", "--from", "vms"], b"invalid"),
    ] {
        let o = run(args, input);
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
        assert!(!o.stderr.is_empty())
    }
}
