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
        assert_eq!(a, b);
        assert!(!a.is_empty());
    }
}
#[test]
fn pipe_geometry_and_formats() {
    let im = image::GrayImage::from_raw(4, 2, vec![0, 255, 255, 0, 255, 255, 255, 255]).unwrap();
    for fmt in [image::ImageFormat::Png, image::ImageFormat::Jpeg] {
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
