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
        &["convert"],
        &["vma"],
        &["vms"],
        &["vms", "compile"],
        &["vms", "fmt"],
        &["vma", "dump"],
        &["vma", "decompile"],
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

    let compile = String::from_utf8(success(run(&["help", "vms", "compile"], &[]))).unwrap();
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
            &["vms", "compile", "--bogus"],
            "unknown option: --bogus",
            "vimmer vms compile --help",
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
        let bin = success(run(&["vms", "compile", "-", "-"], &script));
        assert!(bin.starts_with(b"VMA\x01"));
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
fn convert_vms_to_gif_reveals_moves_in_order_and_holds() {
    let dir = std::env::temp_dir().join(format!("vimmer-gif-test-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let source = dir.join("art.vms");
    let output = dir.join("art.gif");
    let dst = output.to_str().unwrap();
    std::fs::write(&source, "llk\n").unwrap();
    let help = String::from_utf8(success(run(&["convert", "--help"], b""))).unwrap();
    assert!(help.contains("art.vms art.gif") && help.contains("default: 5"));

    let convert = |extra: &[&str], input: &[u8]| {
        success(run(&[&["convert", "-", dst][..], extra].concat(), input));
        std::fs::read(&output).unwrap()
    };
    let args = ["convert", source.to_str().unwrap(), dst];
    assert!(success(run(&args, b"")).is_empty());
    let bytes = std::fs::read(&output).unwrap();
    assert_eq!(bytes, convert(&[], b"llk\n"));
    assert!(bytes.starts_with(b"GIF89a"));
    let mut reader = gif::Decoder::new(Cursor::new(bytes)).unwrap();
    assert_eq!((reader.width(), reader.height()), (512, 335));
    assert_eq!(reader.repeat(), gif::Repeat::Infinite);
    let palette = reader.global_palette().unwrap().to_vec();
    let index = |rgb: [u8; 3]| {
        palette
            .as_chunks::<3>()
            .0
            .iter()
            .position(|&color| color == rgb)
            .unwrap() as u8
    };
    let is_ink = |pixel| {
        let i = usize::from(pixel) * 3;
        palette[i..i + 3] == [0x30, 0x35, 0x32]
    };
    let (paper, grid, eye) = (
        index([0xd4, 0xd6, 0xd1]),
        index([0xc8, 0xca, 0xc5]),
        index([0xe5, 0xe8, 0xdc]),
    );
    let mut duration = 0;
    for i in 0..=9 {
        let frame = reader.read_next_frame().unwrap().unwrap();
        let pixel = |x: usize, y: usize| frame.buffer[y * 512 + x];
        duration += frame.delay;
        match i {
            0 => {
                assert!(frame.buffer.contains(&paper) && frame.buffer.contains(&grid));
                assert!((230..280).any(|y| (50..105).any(|x| pixel(x, y) == eye)));
                assert!([paper, grid].contains(&pixel(230, 250)));
            }
            4 => {
                assert!(is_ink(pixel(230, 250)));
                assert!(
                    [paper, grid].contains(&pixel(433, 79)),
                    "the final upstroke hasn't played yet"
                );
                assert!((230..280).any(|y| (190..420).any(|x| pixel(x, y) == eye)));
            }
            9 => {
                assert!(is_ink(pixel(433, 79)));
                assert!(!frame.buffer.contains(&eye), "the hold is free of Vimmy");
                assert_eq!(frame.delay, 455);
            }
            _ => {}
        }
        if i < 9 {
            assert_eq!(frame.delay, 5);
        }
    }
    assert_eq!(duration, 500);
    assert!(reader.read_next_frame().unwrap().is_none());

    // The tour diamond is four diagonal moves at 140 ms apiece, not a
    // four-second reveal. Sample Vimmy once on each edge, in script order.
    let diamond = b"a(kl)a(jl)a(hj)a(hk)";
    let mut reader = gif::Decoder::new(Cursor::new(convert(&[], diamond))).unwrap();
    assert_eq!((reader.width(), reader.height()), (512, 512));
    let midpoints = [(153, 153), (359, 153), (359, 359), (153, 359)];
    let samples = [
        (1, (110, 196)),
        (4, (337, 131)),
        (7, (359, 359)),
        (10, (131, 337)),
    ];
    for i in 0..=12 {
        let frame = reader.read_next_frame().unwrap().unwrap();
        let pixel = |x: usize, y: usize| frame.buffer[y * 512 + x];
        if let Some((edge, &(_, (x, y)))) = samples.iter().enumerate().find(|(_, s)| s.0 == i) {
            assert!((y - 16..y + 16).any(|y| (x - 16..x + 16).any(|x| pixel(x, y) == eye)));
            for &(x, y) in &midpoints[..edge] {
                assert!(is_ink(pixel(x, y)));
            }
            for &(x, y) in &midpoints[edge + 1..] {
                assert!([paper, grid].contains(&pixel(x, y)));
            }
        }
        if i == 12 {
            assert_eq!(frame.delay, 440);
            assert!(!frame.buffer.contains(&eye));
            for (x, y) in midpoints {
                assert!(is_ink(pixel(x, y)));
            }
        } else {
            assert_eq!(frame.delay, 5);
        }
    }
    assert!(reader.read_next_frame().unwrap().is_none());

    // A longer script speeds up to leave the same minimum final hold.
    let bytes = convert(&["--duration", "1"], &diamond.repeat(3));
    let mut reader = gif::Decoder::new(Cursor::new(&bytes)).unwrap();
    for _ in 0..16 {
        assert_eq!(reader.read_next_frame().unwrap().unwrap().delay, 5);
    }
    let hold = reader.read_next_frame().unwrap().unwrap();
    assert_eq!(hold.delay, 20);
    assert!(!hold.buffer.contains(&eye));
    assert!(reader.read_next_frame().unwrap().is_none());

    let bytes = convert(&["--duration", "2"], b"'l");
    let mut reader = gif::Decoder::new(Cursor::new(&bytes)).unwrap();
    let mut duration = 0;
    while let Some(frame) = reader.read_next_frame().unwrap() {
        duration += frame.delay;
        if duration == 10 {
            // During inkless travel, only the moving avatar occupies the gap.
            assert!((95..138).any(|y| (180..220).any(|x| frame.buffer[y * 512 + x] == eye)));
        }
        if duration == 200 {
            // A reverse move marks the endpoints without drawing the line.
            let row = usize::from(frame.height / 2) * 512;
            assert!(is_ink(frame.buffer[row + 100]));
            assert!([paper, grid].contains(&frame.buffer[row + 256]));
            assert!(is_ink(frame.buffer[row + 412]));
            assert!(!frame.buffer.contains(&eye));
        }
    }
    assert_eq!(duration, 200);

    for (extra, input, expected) in [
        (&["--duration", "0"][..], &b"llk"[..], "whole seconds"),
        (&["--fit", "2x2"][..], &b"llk"[..], "only apply to image"),
        (&[][..], &b""[..], "no ink"),
        (&[][..], &b"?"[..], "<stdin>"),
    ] {
        let out = run(&[&["convert", "-", dst][..], extra].concat(), input);
        assert!(!out.status.success());
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).contains(expected));
        assert_eq!(
            std::fs::read(&output).unwrap(),
            bytes,
            "leave prior output intact"
        );
    }
    std::fs::remove_dir_all(dir).unwrap();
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
    let picture = success(run(&["vms", "compile"], &drawing));
    assert!(picture.starts_with(b"VMA\x01") && picture.len() > 4);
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
        "f(hj)f(kl)'gssjlhgfl",
        include_str!("../assets/vimmy.vms"),
    ] {
        let pic = success(run(&["vms", "compile"], script.as_bytes()));
        let redraw = success(run(&["vma", "decompile", "-", "-"], &pic));
        assert_eq!(success(run(&["vms", "compile"], &redraw)), pic);
    }
    // Dump remains literal; recompiling the decompiled isolated dot anchors it.
    let dot = b"VMA\x01\x02\x02\x00";
    assert_eq!(success(run(&["vma", "dump"], dot)), b"1 1 1 1\n");
    let redraw = success(run(&["vma", "decompile"], dot));
    assert_eq!(success(run(&["vms", "compile"], &redraw)), b"VMA\x01\0\0\0");
}
#[test]
fn plain_actions_compile_under_vms_without_a_cycle() {
    let plain = success(run(&["vms", "compile"], b"kljh"));
    let batched = success(run(&["vms", "compile"], b"gkljhg"));
    assert_eq!(plain, batched);

    let old = run(&["vma", "compile"], b"");
    assert!(!old.status.success());
    assert!(String::from_utf8_lossy(&old.stderr).contains("vimmer vms compile"));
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
        let expected = success(run(&["vms", "compile"], &vec![b'l'; moves]));
        let args = ["vms", "compile", "--max-moves", &moves.to_string()];
        assert_eq!(success(run(&args, source.as_bytes())), expected);
        let fail = run(
            &["vms", "compile", "--max-moves", &(moves - 1).to_string()],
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
            "l\r\n  (kj)\r\n",
            "diagonal directions must be perpendicular",
            "<stdin>:2:5",
            "2  |   (kj)",
            "pair a horizontal direction",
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
            "unknown command ';'",
            "<stdin>:1:2",
            "1  | l;h",
            "use a straight apostrophe",
        ),
        (
            "(kl",
            "unclosed diagonal",
            "<stdin>:1:1",
            "1  | (kl",
            "close the pair",
        ),
    ] {
        let output = run(&["vms", "compile"], source.as_bytes());
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let stderr = String::from_utf8(output.stderr).unwrap();
        for expected in [message, location, snippet, "^", help] {
            assert!(
                stderr.contains(expected),
                "{expected:?} missing from {stderr}"
            );
        }
    }

    let invalid_utf8 = run(&["vms", "compile"], b"l\n \xff");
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

    std::fs::write(&file, b"l\n(kj)").unwrap();
    let output = run(&["vms", "fmt", name], b"");
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains(&format!("{name}:2:3")));
    assert_eq!(std::fs::read(&file).unwrap(), b"l\n(kj)");
}

#[test]
fn invalid_input_fails_cleanly() {
    for (args, input) in [
        (&["convert", "--threshold", "256"][..], &[][..]),
        (&["convert", "--fit", "0x1"], &[]),
        (&["vma", "dump"], b"invalid"),
        (&["vma", "decompile"], b"invalid"),
        (&["vma", "decode"], b"VMA\x01"),
        (&["vms", "compile"], b"invalid"),
    ] {
        let o = run(args, input);
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
        assert!(!o.stderr.is_empty())
    }
}
