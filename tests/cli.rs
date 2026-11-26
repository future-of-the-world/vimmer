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
        &["vma", "compile"],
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
        let bin = success(run(&["vma", "compile", "-", "-"], &script));
        assert!(bin.starts_with(b"VMA\x01"));
        let strokes = String::from_utf8(success(run(&["vma", "dump"], &bin))).unwrap();
        let lines: Vec<_> = strokes
            .lines()
            .filter(|l| {
                let c: Vec<_> = l.split_whitespace().collect();
                c[..2] != c[2..]
            })
            .collect();
        assert_eq!(lines, ["-2 1 -1 1", "1 1 2 1"]);
    }
}
#[test]
fn decompile_round_trip_through_pipes() {
    for script in [
        "",
        ";glhg",
        ";glkg",
        "gkljhg",
        "f(hj)f(kl);gssjlhgfl",
        include_str!("../assets/vimmy.vms"),
    ] {
        let pic = success(run(&["vma", "compile"], script.as_bytes()));
        let redraw = success(run(&["vma", "decompile", "-", "-"], &pic));
        assert_eq!(success(run(&["vma", "compile"], &redraw)), pic);
    }
    // A dot away from the origin cannot be visited without also marking the origin.
    let impossible = run(&["vma", "decompile"], b"VMA\x01\x02\x02\x00");
    assert!(!impossible.status.success());
    assert!(impossible.stdout.is_empty());
}
#[test]
fn invalid_input_fails_cleanly() {
    for (args, input) in [
        (&["convert", "--threshold", "256"][..], &[][..]),
        (&["convert", "--fit", "0x1"], &[]),
        (&["vma", "dump"], b"invalid"),
        (&["vma", "decompile"], b"invalid"),
        (&["vma", "decode"], b"VMA\x01"),
        (&["vma", "compile"], b"invalid"),
    ] {
        let o = run(args, input);
        assert!(!o.status.success());
        assert!(o.stdout.is_empty());
        assert!(!o.stderr.is_empty())
    }
}
