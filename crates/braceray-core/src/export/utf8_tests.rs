use super::*;
use proptest::prelude::*;

fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/encoding")
        .join(name)
}

/// The oracle: `String::from_utf16` on the code units after the byte-order mark.
fn utf16_oracle(bytes: &[u8], le: bool, bom: usize) -> String {
    let units: Vec<u16> = bytes[bom..]
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&p| {
            if le {
                u16::from_le_bytes(p)
            } else {
                u16::from_be_bytes(p)
            }
        })
        .collect();
    String::from_utf16(&units).unwrap()
}

fn convert(src: &Path) -> (Converted, String) {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("out.json");
    let done = convert_file(src, &dst, &CancelToken::new(), &Progress::default()).unwrap();
    (done, std::fs::read_to_string(&dst).unwrap())
}

#[test]
fn every_utf16_and_utf32_fixture_converts_to_the_oracle() {
    for (name, encoding, le, bom) in [
        ("utf16le.json", Encoding::Utf16Le, true, 2),
        ("utf16be.json", Encoding::Utf16Be, false, 2),
        ("utf16le_nobom.json", Encoding::Utf16Le, true, 0),
    ] {
        let bytes = std::fs::read(fixture(name)).unwrap();
        let (done, text) = convert(&fixture(name));
        assert_eq!(done.encoding, encoding, "{name}");
        assert_eq!(done.replaced, 0, "{name}");
        assert_eq!(text, utf16_oracle(&bytes, le, bom), "{name}");
        assert_eq!(done.written, text.len() as u64);
        // The result is JSON Braceray can open.
        serde_json::from_str::<serde_json::Value>(&text).unwrap();
    }
    // UTF-32 LE: decode by hand.
    let bytes = std::fs::read(fixture("utf32le.json")).unwrap();
    let want: String = bytes[4..]
        .as_chunks::<4>()
        .0
        .iter()
        .map(|&q| char::from_u32(u32::from_le_bytes(q)).unwrap())
        .collect();
    let (done, text) = convert(&fixture("utf32le.json"));
    assert_eq!(done.encoding, Encoding::Utf32Le);
    assert_eq!(text, want);
    // UTF-32 BE (no fixture): the same text, made here.
    let dir = tempfile::tempdir().unwrap();
    let be = dir.path().join("be.json");
    let mut data = vec![0, 0, 0xFE, 0xFF];
    data.extend(want.chars().flat_map(|c| u32::from(c).to_be_bytes()));
    std::fs::write(&be, &data).unwrap();
    let (done, text) = convert(&be);
    assert_eq!((done.encoding, text), (Encoding::Utf32Be, want));
}

#[test]
fn other_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let dst = dir.path().join("o.json");
    let (c, p) = (CancelToken::new(), Progress::default());
    for name in ["utf8_plain.json", "bom_utf8.json", "binary.bin"] {
        let r = convert_file(&fixture(name), &dst, &c, &p);
        assert!(matches!(r, Err(Error::NothingToConvert)), "{name}: {r:?}");
    }
    let r = convert_file(&fixture("empty.json"), &dst, &c, &p);
    assert!(matches!(r, Err(Error::EmptyFile)));
    let r = convert_file(&dir.path().join("missing.json"), &dst, &c, &p);
    assert!(matches!(r, Err(Error::Io { .. })));
    // Never over the original.
    let src = dir.path().join("in.json");
    std::fs::copy(fixture("utf16le.json"), &src).unwrap();
    let r = convert_file(&src, &src, &c, &p);
    assert!(matches!(r, Err(Error::WouldOverwriteSource { .. })));
    assert_eq!(
        std::fs::read(&src).unwrap(),
        std::fs::read(fixture("utf16le.json")).unwrap()
    );
    assert!(!dst.exists());
}

#[test]
fn cancel_removes_the_partial_file() {
    let dir = tempfile::tempdir().unwrap();
    let src = dir.path().join("in.json");
    std::fs::copy(fixture("utf16le.json"), &src).unwrap();
    let dst = dir.path().join("out.json");
    let cancel = CancelToken::new();
    cancel.cancel();
    let r = convert_file(&src, &dst, &cancel, &Progress::default());
    assert!(matches!(r, Err(Error::Cancelled)));
    assert!(!dst.exists());
    let left = std::fs::read_dir(dir.path())
        .unwrap()
        .filter(|e| crate::export::is_part_file(&e.as_ref().unwrap().path()))
        .count();
    assert_eq!(left, 0);
}

#[test]
fn bad_units_become_replacement_characters() {
    let (c, p) = (CancelToken::new(), Progress::default());
    let mut out = Vec::new();
    // UTF-32: a surrogate, a value past U+10FFFF, then 3 stray bytes.
    let body = [
        0x00, 0xD8, 0x00, 0x00, 0x00, 0x00, 0x11, 0x00, 0x41, 0x00, 0x00, 0x00, 1, 2, 3,
    ];
    let (_, replaced) =
        transcode(&body, Encoding::Utf32Le, 8, &mut out, "o".as_ref(), &c, &p).unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "\u{FFFD}\u{FFFD}A\u{FFFD}");
    assert_eq!(replaced, 3);
    assert_eq!(p.done(), body.len() as u64);
    // UTF-16: a lone low surrogate and an odd trailing byte.
    let mut out = Vec::new();
    let (_, replaced) = transcode(
        &[0x00, 0xDC, 0x41, 0x00, 0x7F],
        Encoding::Utf16Le,
        CHUNK,
        &mut out,
        "o".as_ref(),
        &c,
        &p,
    )
    .unwrap();
    assert_eq!(String::from_utf8(out).unwrap(), "\u{FFFD}A\u{FFFD}");
    assert_eq!(replaced, 2);
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    /// Any code units (surrogates included), both byte orders, any chunk size: the same
    /// text as `String::from_utf16_lossy`, and every U+FFFD it adds is counted.
    #[test]
    fn utf16_matches_the_lossy_oracle(
        units in prop::collection::vec(
            prop_oneof![
                0u16..0x80,
                0x80u16..0xD800,
                0xD800u16..0xDC00,
                0xDC00u16..0xE000,
                0xE000u16..=0xFFFF,
            ],
            0..200,
        ),
        le in any::<bool>(),
        chunk in 1usize..64,
    ) {
        let body: Vec<u8> = units
            .iter()
            .flat_map(|u| if le { u.to_le_bytes() } else { u.to_be_bytes() })
            .collect();
        let encoding = if le { Encoding::Utf16Le } else { Encoding::Utf16Be };
        let mut out = Vec::new();
        let (written, replaced) = transcode(&body, encoding, chunk, &mut out, "o".as_ref(),
            &CancelToken::new(), &Progress::default()).unwrap();
        let want = String::from_utf16_lossy(&units);
        prop_assert_eq!(written, out.len() as u64);
        prop_assert_eq!(String::from_utf8(out).unwrap(), want);
        let errors = char::decode_utf16(units.iter().copied()).filter(Result::is_err).count();
        prop_assert_eq!(replaced, errors as u64);
    }

    /// Random text through UTF-32 (both orders) and any chunk size comes back unchanged.
    #[test]
    fn utf32_round_trips(text in "\\PC{0,64}", le in any::<bool>(), chunk in 1usize..64) {
        let body: Vec<u8> = text
            .chars()
            .flat_map(|c| if le { u32::from(c).to_le_bytes() } else { u32::from(c).to_be_bytes() })
            .collect();
        let encoding = if le { Encoding::Utf32Le } else { Encoding::Utf32Be };
        let mut out = Vec::new();
        transcode(&body, encoding, chunk, &mut out, "o".as_ref(), &CancelToken::new(),
            &Progress::default()).unwrap();
        prop_assert_eq!(String::from_utf8(out).unwrap(), text);
    }
}
