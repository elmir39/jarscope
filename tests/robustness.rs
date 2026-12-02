// Debug builds check overflow, so a stray `+` on a value from the file fails here too.
mod common;

use std::io::{Cursor, Write};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use common::{RawEntry, RawZip, class_bytes, manifest_bytes, raw_zip, stored_jar_bytes};
use jarscope::find::{Query, search_jar};
use jarscope::jar::{read_info, read_names, scan_jar};
use jarscope::mods::scan_mod_jar;
use tempfile::TempDir;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn bytes(&mut self, len: usize) -> Vec<u8> {
        (0..len).map(|_| (self.next() >> 24) as u8).collect()
    }
}

struct Harness {
    _dir: TempDir,
    path: PathBuf,
    exact: Query,
    glob: Query,
}

impl Harness {
    fn new() -> Self {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("x.jar");
        Harness {
            _dir: dir,
            path,
            exact: Query::parse("a.A").expect("query"),
            glob: Query::parse("**").expect("query"),
        }
    }

    // Only "no panic" is checked: any `Ok` or `Err` is fine for a mutated file.
    fn run(&self, bytes: &[u8], kind: &str, detail: usize) {
        std::fs::write(&self.path, bytes).expect("write");
        let path = self.path.as_path();
        let result = catch_unwind(AssertUnwindSafe(|| {
            let _ = scan_jar(path);
            let _ = read_info(path);
            let _ = read_names(path);
            let _ = search_jar(path, &self.exact, true);
            let _ = search_jar(path, &self.glob, true);
            let _ = scan_mod_jar(path);
        }));
        assert!(
            result.is_ok(),
            "panicked on {kind} {detail} ({} bytes)",
            bytes.len()
        );
    }
}

fn le16(b: &[u8], at: usize) -> usize {
    usize::from(u16::from_le_bytes([b[at], b[at + 1]]))
}

fn signatures<'a>(
    bytes: &'a [u8],
    sig: &'a [u8; 4],
    len: usize,
) -> impl Iterator<Item = usize> + 'a {
    bytes
        .windows(4)
        .enumerate()
        .filter(move |&(i, w)| w == sig && i + len <= bytes.len())
        .map(|(i, _)| i)
}

const U16S: [u64; 3] = [0, 0x8000, 0xFFFF];
const U32S: [u64; 4] = [0, 0x7FFF_FFFF, 0x8000_0000, 0xFFFF_FFFF];
const U64S: [u64; 5] = [0, i64::MAX as u64, 1 << 63, u64::MAX - 29, u64::MAX];

// (offset, little-endian value) for every size, offset, count and length field of every
// record signature found, nested archives included.
fn extreme_fields(bytes: &[u8]) -> Vec<(usize, Vec<u8>)> {
    let mut out = Vec::new();
    let mut set = |at: usize, width: usize, values: &[u64]| {
        for v in values {
            out.push((at, v.to_le_bytes()[..width].to_vec()));
        }
    };
    for i in signatures(bytes, b"PK\x01\x02", 46) {
        for off in [8, 10, 28, 30, 32, 34] {
            set(i + off, 2, &U16S);
        }
        for off in [16, 20, 24, 42] {
            set(i + off, 4, &U32S);
        }
        let extra = i + 46 + le16(bytes, i + 28);
        let extra_len = le16(bytes, i + 30);
        if extra + extra_len <= bytes.len() && extra_len >= 4 && bytes[extra..extra + 2] == [1, 0] {
            set(extra + 2, 2, &U16S);
            for at in (extra + 4..extra + extra_len - 7).step_by(8) {
                set(at, 8, &U64S);
            }
        }
    }
    for i in signatures(bytes, b"PK\x03\x04", 30) {
        for off in [6, 8, 26, 28] {
            set(i + off, 2, &U16S);
        }
        for off in [14, 18, 22] {
            set(i + off, 4, &U32S);
        }
    }
    for i in signatures(bytes, b"PK\x05\x06", 22) {
        for off in [4, 6, 8, 10, 20] {
            set(i + off, 2, &U16S);
        }
        for off in [12, 16] {
            set(i + off, 4, &U32S);
        }
    }
    for i in signatures(bytes, b"PK\x06\x06", 56) {
        for off in [16, 20] {
            set(i + off, 4, &U32S);
        }
        for off in [4, 24, 32, 40, 48] {
            set(i + off, 8, &U64S);
        }
    }
    for i in signatures(bytes, b"PK\x06\x07", 20) {
        set(i + 4, 4, &U32S);
        set(i + 8, 8, &U64S);
        set(i + 16, 4, &U32S);
    }
    out
}

// The base must be a good JAR, or the mutations would only test the first error path.
fn assert_valid(h: &Harness, bytes: &[u8], matches: usize) {
    std::fs::write(&h.path, bytes).expect("write");
    let report = scan_jar(&h.path).expect("scan_jar");
    assert!(report.invalid.is_empty(), "{:?}", report.invalid);
    assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    assert!(read_info(&h.path).expect("read_info").warnings.is_empty());
    assert!(!read_names(&h.path).expect("read_names").is_empty());
    let found = search_jar(&h.path, &h.glob, true).expect("search_jar");
    assert!(found.warnings.is_empty(), "{:?}", found.warnings);
    assert_eq!(found.matches.len(), matches, "{:?}", found.matches);
    let mods = scan_mod_jar(&h.path).expect("scan_mod_jar");
    assert!(mods.warnings.is_empty(), "{:?}", mods.warnings);
}

fn mutate_all(base: &[u8], matches: usize, seed: u64) {
    let h = Harness::new();
    assert_valid(&h, base, matches);

    for cut in 0..base.len() {
        h.run(&base[..cut], "cut at", cut);
    }

    let mut bytes = base.to_vec();
    for at in 0..bytes.len() {
        let original = bytes[at];
        for value in [0x00, 0xFF, original ^ 0x80] {
            bytes[at] = value;
            h.run(&bytes, "byte replaced at", at);
        }
        bytes[at] = original;
    }

    let mut rng = Rng(seed);
    for case in 0..200 {
        let mut bytes = base.to_vec();
        for _ in 0..1 + rng.below(8) {
            let at = rng.below(bytes.len());
            bytes[at] = rng.next() as u8;
        }
        h.run(&bytes, "random corruption", case);
    }

    let fields = extreme_fields(base);
    assert!(fields.len() > 50, "{} fields", fields.len());
    for (at, value) in fields {
        let mut bytes = base.to_vec();
        bytes[at..at + value.len()].copy_from_slice(&value);
        h.run(&bytes, "extreme field at", at);
    }
}

fn add(zip: &mut ZipWriter<impl Write + std::io::Seek>, name: &str, data: &[u8], stored: bool) {
    let method = if stored {
        CompressionMethod::Stored
    } else {
        CompressionMethod::Deflated
    };
    let opts = SimpleFileOptions::default().compression_method(method);
    zip.start_file(name, opts).expect("start file");
    zip.write_all(data).expect("write");
}

fn multi_release() -> Vec<u8> {
    manifest_bytes(&[("Multi-Release", "true")])
}

#[test]
fn stored_and_deflated_multi_release_jar() {
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    // Before the manifest, so `scan_jar` reads the manifest ahead.
    add(
        &mut zip,
        "META-INF/versions/11/a/A.class",
        &class_bytes(0, 55),
        false,
    );
    add(&mut zip, "META-INF/MANIFEST.MF", &multi_release(), false);
    let stored = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.add_directory("a/", stored).expect("dir");
    add(&mut zip, "a/A.class", &class_bytes(0, 52), true);
    add(&mut zip, "a/B.class", &class_bytes(0xFFFF, 61), false);
    add(&mut zip, "module-info.class", &class_bytes(0, 53), true);
    let bytes = zip.finish().expect("finish").into_inner();
    mutate_all(&bytes, 1, 0x2545_F491_4F6C_DD1D);
}

#[test]
fn data_descriptor_jar() {
    let mut zip = ZipWriter::new_stream(Vec::new());
    add(&mut zip, "META-INF/MANIFEST.MF", &multi_release(), false);
    add(&mut zip, "a/A.class", &class_bytes(0, 52), false);
    add(
        &mut zip,
        "META-INF/versions/17/a/A.class",
        &class_bytes(0, 61),
        false,
    );
    let bytes = zip.finish().expect("finish").into_inner();
    mutate_all(&bytes, 1, 0x9E37_79B9_7F4A_7C15);
}

fn raw_entries(zip64: bool) -> Vec<RawEntry> {
    [
        ("META-INF/MANIFEST.MF", multi_release()),
        ("a/A.class", class_bytes(0, 52)),
        ("META-INF/versions/11/a/A.class", class_bytes(0, 55)),
        ("module-info.class", class_bytes(0, 53)),
    ]
    .into_iter()
    .map(|(name, data)| RawEntry {
        zip64,
        ..RawEntry::new(name, data)
    })
    .collect()
}

#[test]
fn zip64_jar() {
    let opts = RawZip {
        zip64: true,
        ..RawZip::default()
    };
    mutate_all(
        &raw_zip(&raw_entries(true), &opts),
        1,
        0xD1B5_4A32_D192_ED03,
    );
}

#[test]
fn prepended_data_jar() {
    let opts = RawZip {
        prefix: b"#!/bin/sh\nexec java -jar \"$0\" \"$@\"\n".to_vec(),
        comment: b"a comment".to_vec(),
        ..RawZip::default()
    };
    mutate_all(
        &raw_zip(&raw_entries(false), &opts),
        1,
        0x8CB9_2BA7_2F3D_8DD7,
    );
}

#[test]
fn nested_jars() {
    let inner = stored_jar_bytes(&[("b/I.class", class_bytes(0, 52))]);
    let deflated_inner = stored_jar_bytes(&[("c/Z.class", class_bytes(0, 61))]);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    add(&mut zip, "a/A.class", &class_bytes(0, 52), false);
    add(&mut zip, "META-INF/jars/inner.jar", &inner, true);
    add(&mut zip, "META-INF/jars/z.jar", &deflated_inner, false);
    let bytes = zip.finish().expect("finish").into_inner();
    mutate_all(&bytes, 3, 0x6A09_E667_F3BC_C908);
}

#[test]
fn random_files() {
    let h = Harness::new();
    let mut rng = Rng(0xBB67_AE85_84CA_A73B);
    for len in [0, 1, 3, 4, 21, 22, 23, 100, 4_096, 65_558] {
        h.run(&rng.bytes(len), "random file of", len);
    }
}

fn end_record(count: u16, cd_size: u32, cd_offset: u32) -> Vec<u8> {
    let mut eocd = b"PK\x05\x06\0\0\0\0".to_vec();
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&count.to_le_bytes());
    eocd.extend_from_slice(&cd_size.to_le_bytes());
    eocd.extend_from_slice(&cd_offset.to_le_bytes());
    eocd.extend_from_slice(&0u16.to_le_bytes());
    eocd
}

// A believable end record gets the reader past the EOCD checks into random central headers.
#[test]
fn random_bytes_with_an_end_record() {
    let h = Harness::new();
    let mut rng = Rng(0x3C6E_F372_FE94_F82B);
    for count in [1u16, 1_000, 65_535] {
        let len = usize::from(count) * 46 + 4_096;
        for signed in [false, true] {
            let mut bytes = rng.bytes(len);
            if signed {
                bytes[..4].copy_from_slice(b"PK\x01\x02");
            }
            let cd_size = u32::try_from(len).expect("fits");
            bytes.extend(end_record(count, cd_size, 0));
            h.run(&bytes, "end record claiming", count.into());
        }
    }
}

const MOD_FILES: [(&str, &str); 5] = [
    (
        "fabric.mod.json",
        r#"{"id":"a","depends":{"minecraft":[">=1.21- <1.21.2-","1.20.x"],"java":">=21"},"provides":["b"]}"#,
    ),
    (
        "quilt.mod.json",
        r#"{"quilt_loader":{"id":"a","depends":[{"id":"minecraft","versions":{"all":[">=1.20","<=1.20.1"]}}]}}"#,
    ),
    (
        "META-INF/neoforge.mods.toml",
        "[[mods]]\nmodId=\"a\"\n[[dependencies.a]]\nmodId=\"minecraft\"\nversionRange=\"[1.21,1.21.1)\"\n",
    ),
    (
        "META-INF/mods.toml",
        "[[mods]]\nmodId=\"a\"\nversion=\"${file.jarVersion}\"\n[[dependencies.a]]\nmodId=\"neoforge\"\n",
    ),
    (
        "mcmod.info",
        r#"{"modListVersion":2,"modList":[{"modid":"a","mcversion":"1.12.2"}]}"#,
    ),
];

// Byte mutations of the archive almost always fail the CRC before a parser sees the text, so
// the metadata is also mutated before zipping (valid CRC) to reach the parsers through the JAR.
#[test]
fn mod_jar_with_all_metadata_files() {
    let manifest = manifest_bytes(&[("Implementation-Version", "1.0")]);
    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    add(&mut zip, "META-INF/MANIFEST.MF", &manifest, false);
    for (i, (name, text)) in MOD_FILES.iter().enumerate() {
        add(&mut zip, name, text.as_bytes(), i % 2 == 0);
    }
    add(&mut zip, "a/A.class", &class_bytes(0, 65), false);
    let bytes = zip.finish().expect("finish").into_inner();
    mutate_all(&bytes, 1, 0xA54F_F53A_5F1D_36F1);

    let h = Harness::new();
    std::fs::write(&h.path, &bytes).expect("write");
    let jar = scan_mod_jar(&h.path).expect("scan_mod_jar");
    assert_eq!(jar.metadata.len(), MOD_FILES.len());
    assert!(jar.metadata.iter().all(|m| m.parsed && m.mods.len() == 1));
    let mut rng = Rng(0x510E_527F_ADE6_82D1);
    for (i, (name, text)) in MOD_FILES.iter().enumerate() {
        let entries = |data: &[u8]| {
            let mut entries = vec![RawEntry::new("META-INF/MANIFEST.MF", &manifest)];
            entries.extend(
                MOD_FILES
                    .iter()
                    .map(|(n, t)| RawEntry::new(n, if n == name { data } else { t.as_bytes() })),
            );
            raw_zip(&entries, &RawZip::default())
        };
        for cut in 0..text.len() {
            h.run(
                &entries(&text.as_bytes()[..cut]),
                "metadata cut at",
                i * 1000 + cut,
            );
        }
        for case in 0..100 {
            let mut data = text.as_bytes().to_vec();
            for _ in 0..1 + rng.below(4) {
                let at = rng.below(data.len());
                data[at] = rng.next() as u8;
            }
            h.run(&entries(&data), "metadata corruption", i * 1000 + case);
        }
    }
}
