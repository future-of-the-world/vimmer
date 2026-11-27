use vimmer_script::{compile_vms, validate_mint_vma};

#[test]
fn strict_does_not_mean_simply_decodable() {
    let square = compile_vms("glkhjg").unwrap();
    assert_eq!(square, compile_vms("gjhklg").unwrap());
    assert!(validate_mint_vma(&square, 16, 4).is_ok());
    assert!(validate_mint_vma(&square, 15, 4).is_err());
    assert!(validate_mint_vma(&square, 16, 3).is_err());
    for records in [
        &[][..],
        &[0, 0, 1, 0, 0, 1], // empty, duplicate line
        &[2, 0, 1],
        &[0, 0, 1, 2, 0, 1], // shifted, touching segments
        &[0, 0, 0, 0, 0, 1],
        &[0, 0, 1, 2, 0, 0], // covered dot before/after segment
        &[2, 0, 0, 1, 0, 0],
        &[128, 0, 0, 0], // reversed order, nonminimal field
    ] {
        let mut bytes = b"VMA\x01".to_vec();
        bytes.extend(records);
        assert!(validate_mint_vma(&bytes, 127, 16).is_err());
    }
}
