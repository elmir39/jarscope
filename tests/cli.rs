mod common;

use std::path::Path;

use assert_cmd::Command;
use common::{
    class_bytes, make_jar, make_jar_with_duplicate, make_jar_with_manifest, manifest_bytes,
    stored_jar_bytes,
};
use tempfile::TempDir;

fn jarscope() -> Command {
    Command::cargo_bin("jarscope").expect("binary")
}

fn assert_error(path: &Path, needle: Option<&str>) {
    assert_error_for("version", path, needle);
    assert_error_for("list", path, needle);
    assert_error_for("info", path, needle);
}

fn assert_error_for(cmd: &str, path: &Path, needle: Option<&str>) {
    let out = jarscope().arg(cmd).arg(path).output().expect("run");
    assert_eq!(out.status.code(), Some(2));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("error: "), "{err}");
    assert!(!err.contains("panicked"), "{err}");
    if let Some(n) = needle {
        assert!(err.contains(n), "{err}");
    }
}

#[test]
fn version_full_report() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar_with_manifest(
        dir.path(),
        "a.jar",
        &[("Multi-Release", "true")],
        &[
            ("com/A.class", class_bytes(0, 52)),
            ("com/P.class", class_bytes(0xFFFF, 61)),
            ("com/Broken.class", vec![0u8; 16]),
            ("META-INF/versions/21/com/B.class", class_bytes(0, 65)),
            ("META-INF/versions/9/module-info.class", class_bytes(0, 53)),
        ],
    );
    let out = jarscope().arg("version").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with("Requires: Java 17 (major 61)\n"), "{text}");
    assert!(text.contains("Multi-release (Multi-Release: true):\n"));
    assert!(text.contains("META-INF/versions/21/   1 class (Java 21)"));
    assert!(text.contains("module-info.class: Java 9 (META-INF/versions/9/module-info.class)"));
    assert!(text.contains("Preview classes: 1 — need exactly Java 17 with --enable-preview"));
    assert!(text.contains("Invalid class files: 1\n  com/Broken.class: "));
}

#[test]
fn missing_file() {
    assert_error(Path::new("does-not-exist.jar"), Some("cannot open"));
}

#[test]
fn non_zip_file() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("x.jar");
    std::fs::write(&p, b"this is not a zip file at all").expect("write");
    assert_error(&p, Some("not a ZIP file"));
}

#[test]
fn random_bytes_are_not_a_zip_file() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("r.jar");
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let bytes: Vec<u8> = (0..4096)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    std::fs::write(&p, bytes).expect("write");
    assert_error(&p, Some("not a ZIP file"));
    for args in [&["find", "a.B"][..], &["find", "--nested", "**"]] {
        let out = jarscope().args(args).arg(&p).output().expect("run");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.starts_with("error: "), "{err}");
        assert!(err.contains("not a ZIP file"), "{err}");
        assert!(!err.contains("panicked"), "{err}");
    }
}

#[test]
fn directory_is_an_error() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("dir.jar");
    std::fs::create_dir(&p).expect("mkdir");
    assert_error(&p, Some("cannot open"));
    assert_error(&p, Some("is a directory"));
}

#[test]
fn empty_file() {
    let dir = TempDir::new().expect("tempdir");
    let p = dir.path().join("e.jar");
    std::fs::write(&p, b"").expect("write");
    assert_error(&p, Some("file is empty"));
}

#[test]
fn truncated_jar() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "t.jar",
        &[
            ("com/A.class", class_bytes(0, 52)),
            ("com/B.class", class_bytes(0, 52)),
        ],
    );
    let bytes = std::fs::read(&jar).expect("read");
    std::fs::write(&jar, &bytes[..bytes.len() / 2]).expect("write");
    assert_error(&jar, Some("truncated"));
}

#[test]
fn version_flag() {
    let out = jarscope().arg("--version").output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("jarscope {}\n", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn help_lists_version_subcommand() {
    let out = jarscope().arg("--help").output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("version"));
}

#[test]
fn closed_stdout_does_not_panic() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(dir.path(), "a.jar", &[("com/A.class", class_bytes(0, 52))]);
    let bin = assert_cmd::cargo::cargo_bin("jarscope");
    let mut child = Std::new(bin)
        .arg("version")
        .arg(&jar)
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    let status = child.wait().expect("wait");
    assert_ne!(status.code(), Some(101));
}

#[test]
fn list_into_closed_stdout_exits_quietly() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    let names: Vec<String> = (0..5000)
        .map(|i| format!("com/foo/Entry{i:05}.txt"))
        .collect();
    let entries: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), vec![])).collect();
    let jar = make_jar(dir.path(), "a.jar", &entries);
    let bin = assert_cmd::cargo::cargo_bin("jarscope");
    let mut child = Std::new(bin)
        .arg("list")
        .arg(&jar)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stderr), "");
}

#[test]
fn list_prints_entries_in_order() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "a.jar",
        &[
            ("com/foo/bar/X.class", class_bytes(0, 52)),
            ("com/foo/baz.txt", b"t".to_vec()),
            ("com/foo/", vec![]),
            ("com/foo/Bar.class", class_bytes(0, 52)),
        ],
    );
    let out = jarscope().arg("list").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "com/foo/\ncom/foo/Bar.class\ncom/foo/baz.txt\ncom/foo/bar/X.class\n"
    );
    assert!(out.stderr.is_empty());
}

#[test]
fn list_classes_only() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "a.jar",
        &[
            ("com/foo/Bar.class", class_bytes(0, 52)),
            ("README.md", b"x".to_vec()),
            ("META-INF/versions/17/com/foo/Bar.class", class_bytes(0, 61)),
        ],
    );
    let out = jarscope()
        .args(["list", "--classes-only"])
        .arg(&jar)
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "com.foo.Bar\ncom.foo.Bar (META-INF/versions/17)\n"
    );
}

#[test]
fn duplicate_names_are_listed_and_counted() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar_with_duplicate(dir.path(), "d.jar", class_bytes(0, 52), class_bytes(0, 55));
    let run = |args: &[&str]| jarscope().args(args).arg(&jar).output().expect("run");

    for (args, want) in [
        (&["list"][..], "a/A.class\na/A.class\n"),
        (&["list", "--classes-only"][..], "a.A\na.A\n"),
    ] {
        let out = run(args);
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&out.stdout), want);
        assert!(
            out.stderr.is_empty(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let out = run(&["info"]);
    assert_eq!(out.status.code(), Some(0));
    let size = 2 * class_bytes(0, 52).len();
    assert_eq!(
        String::from_utf8_lossy(&out.stdout)
            .lines()
            .filter(|l| l.starts_with("Entries:") || l.starts_with("Uncompressed:"))
            .collect::<Vec<_>>(),
        [
            "Entries:       2 (2 classes)".to_string(),
            format!("Uncompressed:  {size} bytes"),
        ]
    );
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );

    let out = run(&["version"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        "Requires: Java 11 (major 55)\n\nClasses by Java version:\n  Java 8   1\n  Java 11  1\n"
    );
}

// Each entry fails in a different place; `raw_zip` writes every entry stored, whatever its
// method field says, so `Corrupt.class` is 0xFF bytes read as deflate.
#[test]
fn version_lists_each_invalid_class_and_goes_on() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let class = class_bytes(0, 52);
    let entries = [
        RawEntry::new("a/A.class", &class),
        RawEntry::new("a/BadMagic.class", [0xDE, 0xAD, 0xBE, 0xEF, 0, 0, 0, 52]),
        RawEntry::new("a/Short.class", [0xCA, 0xFE, 0xBA]),
        RawEntry {
            method: 8,
            ..RawEntry::new("a/Corrupt.class", [0xFF; 16])
        },
        RawEntry::new("a/BadLocal.class", &class),
        RawEntry {
            flags: 1,
            ..RawEntry::new("a/Encrypted.class", &class)
        },
        RawEntry {
            method: 12,
            ..RawEntry::new("a/Bzip2.class", &class)
        },
        RawEntry::new("a/BadCrc.class", [0xCA, 0xFE, 0xBA, 0xBE, 0]),
        RawEntry::new("a/B.class", class_bytes(0, 55)),
    ];
    let mut bytes = raw_zip(&entries, &RawZip::default());
    let find = |bytes: &[u8], from: usize, name: &[u8]| {
        from + bytes[from..]
            .windows(name.len())
            .position(|w| w == name)
            .expect("name")
    };
    let local = find(&bytes, 0, b"a/BadLocal.class") - 30;
    assert_eq!(&bytes[local..local + 4], b"PK\x03\x04");
    bytes[local + 2] = 0;
    // The second occurrence is the central header, 46 bytes after its start; CRC at +16.
    let first = find(&bytes, 0, b"a/BadCrc.class");
    let central = find(&bytes, first + 1, b"a/BadCrc.class") - 46;
    assert_eq!(&bytes[central..central + 4], b"PK\x01\x02");
    bytes[central + 16] ^= 0xFF;
    let jar = dir.path().join("bad.jar");
    std::fs::write(&jar, bytes).expect("write");

    let out = jarscope().arg("version").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        concat!(
            "Requires: Java 11 (major 55)\n\n",
            "Classes by Java version:\n  Java 8   1\n  Java 11  1\n\n",
            "Invalid class files: 7\n",
            "  a/BadMagic.class: bad magic\n",
            "  a/Short.class: truncated class header\n",
            "  a/Corrupt.class: deflate decompression error: invalid block type\n",
            "  a/BadLocal.class: invalid local header signature\n",
            "  a/Encrypted.class: encrypted entry\n",
            "  a/Bzip2.class: unsupported compression method 12\n",
            "  a/BadCrc.class: CRC-32 mismatch\n",
        )
    );
}

#[test]
fn central_directory_cut_in_the_middle_is_an_error() {
    let dir = TempDir::new().expect("tempdir");
    let jar = dir.path().join("cut.jar");
    std::fs::write(&jar, common::cut_jar_bytes()).expect("write");
    for args in [
        &["list"][..],
        &["list", "--classes-only"],
        &["info"],
        &["version"],
    ] {
        let out = jarscope().args(args).arg(&jar).output().expect("run");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert_eq!(
            String::from_utf8_lossy(&out.stderr),
            format!(
                "error: {} is not a valid JAR/ZIP file: truncated or corrupt central directory\n",
                jar.display()
            )
        );
    }
}

#[test]
fn list_and_info_on_prepended_and_zip64_jars() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let manifest = common::manifest_bytes(&[("Main-Class", "a.Main")]);
    let class = class_bytes(0, 52);
    let script = b"#!/bin/sh\nexec java -jar \"$0\" \"$@\"\n".to_vec();
    for (zip64, prefix) in [(false, script.clone()), (true, Vec::new()), (true, script)] {
        let entries: Vec<RawEntry> = [
            ("a/Main.class", class.clone()),
            ("META-INF/MANIFEST.MF", manifest.clone()),
            ("a/", Vec::new()),
        ]
        .into_iter()
        .map(|(n, d)| RawEntry {
            zip64,
            ..RawEntry::new(n, d)
        })
        .collect();
        let opts = RawZip {
            zip64,
            prefix,
            ..RawZip::default()
        };
        let jar = dir.path().join("x.jar");
        std::fs::write(&jar, raw_zip(&entries, &opts)).expect("write");

        let out = jarscope().arg("list").arg(&jar).output().expect("run");
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            "META-INF/MANIFEST.MF\na/\na/Main.class\n"
        );
        let out = jarscope().arg("info").arg(&jar).output().expect("run");
        assert_eq!(out.status.code(), Some(0));
        let size = manifest.len() + class.len();
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!(
                "Main-Class:     a.Main\nMulti-Release:  false\nEntries:        3 (1 class)\nCompressed:     {size} bytes\nUncompressed:   {size} bytes\n"
            )
        );
    }
}

#[test]
fn list_empty_jar() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(dir.path(), "e.jar", &[]);
    let out = jarscope().arg("list").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.is_empty());
}

#[test]
fn list_help() {
    let out = jarscope().args(["list", "--help"]).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--classes-only"));
}

#[test]
fn list_closed_stdout_exits_quietly() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    let names: Vec<String> = (0..20000).map(|i| format!("p/C{i}.class")).collect();
    let entries: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), Vec::new())).collect();
    let jar = make_jar(dir.path(), "big.jar", &entries);
    let bin = assert_cmd::cargo::cargo_bin("jarscope");
    let mut child = Std::new(bin)
        .arg("list")
        .arg(&jar)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    let out = child.wait_with_output().expect("wait");
    assert_eq!(out.status.code(), Some(0));
    assert!(
        out.stderr.is_empty(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn info_reports_manifest_counts_and_sizes() {
    let dir = TempDir::new().expect("tempdir");
    let manifest = common::manifest_bytes(&[
        ("Main-Class", "com.example.Main"),
        ("Created-By", "test"),
        ("Multi-Release", "true"),
    ]);
    let class = class_bytes(0, 52);
    let readme = vec![b'x'; 1500];
    let jar = make_jar_with_manifest(
        dir.path(),
        "a.jar",
        &[
            ("Main-Class", "com.example.Main"),
            ("Created-By", "test"),
            ("Multi-Release", "true"),
        ],
        &[
            ("com/", Vec::new()),
            ("com/A.class", class.clone()),
            ("README", readme.clone()),
        ],
    );
    let total = manifest.len() + class.len() + readme.len();
    let out = jarscope().arg("info").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(text.starts_with(
        "Main-Class:     com.example.Main\nCreated-By:     test\nMulti-Release:  true\nEntries:        4 (1 class)\nCompressed:     "
    ), "{text}");
    assert!(
        text.ends_with(&format!(
            "Uncompressed:   1.7 KB (1,{:03} bytes)\n",
            total - 1000
        )),
        "{text}"
    );
}

#[test]
fn info_without_manifest() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(dir.path(), "a.jar", &[("A.class", class_bytes(0, 52))]);
    let out = jarscope().arg("info").arg(&jar).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    let text = String::from_utf8_lossy(&out.stdout);
    assert!(
        text.starts_with("Manifest:      none\nEntries:       1 (1 class)\n"),
        "{text}"
    );
}

fn find_tree() -> (TempDir, String, String) {
    let dir = TempDir::new().expect("tempdir");
    let a = make_jar(
        dir.path(),
        "a.jar",
        &[("com/foo/Bar.class", class_bytes(0, 52))],
    );
    let b = make_jar(
        dir.path(),
        "b.jar",
        &[
            ("com/foo/Bar.class", class_bytes(0, 52)),
            ("com/foo/BarService.class", class_bytes(0, 52)),
        ],
    );
    make_jar(
        dir.path(),
        "c.jar",
        &[("com/Other.class", class_bytes(0, 52))],
    );
    (dir, a.display().to_string(), b.display().to_string())
}

#[test]
fn find_found_prints_paths() {
    let (dir, a, b) = find_tree();
    let out = jarscope()
        .args(["find", "com.foo.Bar"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{a}\n{b}\n"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("2 matches in 3 jars ("), "{err}");
}

#[test]
fn find_pattern_prints_classes() {
    let (dir, _, b) = find_tree();
    let out = jarscope()
        .args(["find", "com.foo.*Service"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{b}\n  com.foo.BarService\n")
    );
}

#[test]
fn find_not_found_exits_1() {
    let (dir, _, _) = find_tree();
    let out = jarscope()
        .args(["find", "com.Nope"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.starts_with("0 matches in 3 jars ("), "{err}");
}

#[test]
fn find_fatal_errors_exit_2() {
    let dir = TempDir::new().expect("tempdir");
    let txt = dir.path().join("x.txt");
    std::fs::write(&txt, b"not a zip").expect("write");
    let cases: Vec<(&str, std::path::PathBuf)> = vec![
        ("", dir.path().to_path_buf()),
        (".class", dir.path().to_path_buf()),
        ("com.A", dir.path().join("missing")),
        ("com.A", txt),
    ];
    for (q, path) in cases {
        let out = jarscope()
            .args(["find", q])
            .arg(&path)
            .output()
            .expect("run");
        assert_eq!(out.status.code(), Some(2), "{q:?} {path:?}");
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.starts_with("error: "), "{err}");
    }
}

#[test]
fn find_corrupt_jar_warns_and_skips() {
    let (dir, a, b) = find_tree();
    std::fs::write(dir.path().join("bad.jar"), b"garbage garbage").expect("write");
    let out = jarscope()
        .args(["find", "com.foo.Bar"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&out.stdout), format!("{a}\n{b}\n"));
    let err = String::from_utf8_lossy(&out.stderr);
    assert!(err.contains("warning: "), "{err}");
    assert!(err.contains(", 1 skipped ("), "{err}");

    let out = jarscope()
        .args(["find", "com.Nope"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn find_nested_end_to_end() {
    let dir = TempDir::new().expect("tempdir");
    let inner = common::jar_bytes(&[("com/In.class", class_bytes(0, 52))]);
    let outer = make_jar(dir.path(), "outer.jar", &[("META-INF/jars/in.jar", inner)]);
    let out = jarscope()
        .args(["find", "--nested", "com.In"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        format!("{}!/META-INF/jars/in.jar\n", outer.display())
    );
    let out = jarscope()
        .args(["find", "com.In"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
}

#[test]
fn find_help_works() {
    let out = jarscope().args(["find", "--help"]).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(String::from_utf8_lossy(&out.stdout).contains("--nested"));
}

#[test]
fn find_closed_stdout_and_stderr_do_not_panic() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    for i in 0..200 {
        make_jar(
            dir.path(),
            &format!("j{i}.jar"),
            &[("com/A.class", class_bytes(0, 52))],
        );
        std::fs::write(dir.path().join(format!("bad{i}.jar")), b"garbage").expect("write");
    }
    let bin = assert_cmd::cargo::cargo_bin("jarscope");
    let mut child = Std::new(bin)
        .args(["find", "com.A"])
        .arg(dir.path())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn");
    drop(child.stdout.take());
    drop(child.stderr.take());
    let status = child.wait().expect("wait");
    assert_ne!(status.code(), Some(101));
    assert!(status.code().is_some());
}

#[test]
fn find_warns_for_an_empty_file_and_walks_into_a_directory() {
    let dir = TempDir::new().expect("tempdir");
    std::fs::write(dir.path().join("e.jar"), b"").expect("write");
    std::fs::create_dir(dir.path().join("d.jar")).expect("mkdir");
    let out = jarscope()
        .args(["find", "com.A"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(out.status.code(), Some(1));
    let err = String::from_utf8_lossy(&out.stderr);
    assert_eq!(err.matches("warning: ").count(), 1, "{err}");
    assert!(err.contains("file is empty"), "{err}");
    assert!(err.contains("e.jar"), "{err}");
    assert!(err.contains("0 matches in 1 jar,"), "{err}");
    assert!(err.contains(", 1 skipped ("), "{err}");
}

#[test]
fn unreadable_manifest_warns_and_exits_0() {
    let dir = TempDir::new().expect("tempdir");
    let mut bytes = stored_jar_bytes(&[
        (
            "META-INF/MANIFEST.MF",
            manifest_bytes(&[("Main-Class", "a.B")]),
        ),
        ("a/B.class", class_bytes(0, 52)),
    ]);
    let central = bytes
        .windows(4)
        .position(|w| w == b"PK\x01\x02")
        .expect("central header");
    bytes[central + 16] ^= 1;
    let jar = dir.path().join("bad.jar");
    std::fs::write(&jar, bytes).expect("write");
    for cmd in ["version", "info"] {
        let out = jarscope().arg(cmd).arg(&jar).output().expect("run");
        assert_eq!(out.status.code(), Some(0), "{cmd}");
        let err = String::from_utf8_lossy(&out.stderr);
        let want = format!(
            "warning: {}: cannot read META-INF/MANIFEST.MF:",
            jar.display()
        );
        assert!(err.starts_with(&want), "{cmd}: {err}");
        assert_eq!(err.lines().count(), 1, "{err}");
    }
}

#[test]
fn no_classes_and_no_manifest_warns_in_version_and_info_only() {
    let dir = TempDir::new().expect("tempdir");
    let empty = make_jar(dir.path(), "e.jar", &[]);
    let text = make_jar(dir.path(), "t.jar", &[("a.txt", b"hi".to_vec())]);
    for jar in [&empty, &text] {
        for cmd in ["version", "info"] {
            let out = jarscope().arg(cmd).arg(jar).output().expect("run");
            assert_eq!(out.status.code(), Some(0), "{cmd}");
            assert_eq!(
                String::from_utf8_lossy(&out.stderr),
                format!(
                    "warning: {}: no classes and no manifest, probably not a JAR\n",
                    jar.display()
                )
            );
        }
        let out = jarscope().arg("list").arg(jar).output().expect("run");
        assert!(out.stderr.is_empty());
    }
    let out = jarscope()
        .args(["find", "com.A"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert!(!String::from_utf8_lossy(&out.stderr).contains("warning"));
}

#[test]
fn jars_with_a_class_or_a_manifest_do_not_warn() {
    let dir = TempDir::new().expect("tempdir");
    let manifest_only = make_jar_with_manifest(dir.path(), "m.jar", &[("Main-Class", "a.B")], &[]);
    let class_only = make_jar(dir.path(), "c.jar", &[("A.class", class_bytes(0, 52))]);
    let invalid_class = make_jar(dir.path(), "i.jar", &[("A.class", vec![0u8; 16])]);
    let versioned_only = make_jar(
        dir.path(),
        "v.jar",
        &[("META-INF/versions/8/X.class", class_bytes(0, 52))],
    );
    for jar in [manifest_only, class_only, invalid_class, versioned_only] {
        for cmd in ["version", "info"] {
            let out = jarscope().arg(cmd).arg(&jar).output().expect("run");
            assert_eq!(out.status.code(), Some(0), "{cmd} {jar:?}");
            assert!(out.stderr.is_empty(), "{cmd} {jar:?}");
        }
    }
}

#[test]
fn find_skips_random_jars_without_panicking() {
    let dir = TempDir::new().expect("tempdir");
    let good = make_jar(dir.path(), "good.jar", &[("a/B.class", class_bytes(0, 52))]);
    let mut state = 0x9E37_79B9_7F4A_7C15u64;
    for i in 0..20 {
        let bytes: Vec<u8> = (0..i * 211 + 1)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        std::fs::write(dir.path().join(format!("r{i:02}.jar")), bytes).expect("write");
    }
    for args in [&["find", "a.B"][..], &["find", "--nested", "a.B"]] {
        let out = jarscope().args(args).arg(dir.path()).output().expect("run");
        assert_eq!(out.status.code(), Some(0));
        assert_eq!(
            String::from_utf8_lossy(&out.stdout),
            format!("{}\n", good.display())
        );
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(!err.contains("panicked"), "{err}");
        assert_eq!(err.matches("warning: ").count(), 20, "{err}");
        assert_eq!(err.matches("not a valid JAR/ZIP file").count(), 20, "{err}");
        assert!(err.contains("1 match in 21 jars, 20 skipped ("), "{err}");
    }
}

fn assert_outputs(jar: &Path, cases: &[(&[&str], &str)]) {
    for &(args, want) in cases {
        let out = jarscope().args(args).arg(jar).output().expect("run");
        let err = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {err}");
        assert!(err.is_empty(), "{args:?}: {err}");
        assert_eq!(String::from_utf8_lossy(&out.stdout), want, "{args:?}");
    }
}

fn info_without_manifest_text(entries: usize, classes: usize, bytes: usize) -> String {
    let noun = if classes == 1 { "class" } else { "classes" };
    format!(
        "Manifest:      none\nEntries:       {entries} ({classes} {noun})\nCompressed:    {bytes} bytes\nUncompressed:  {bytes} bytes\n"
    )
}

#[test]
fn odd_class_names_are_listed_and_counted() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let class = class_bytes(0, 52);
    let entries = [
        RawEntry::new("a.class", &class),
        RawEntry::new("a/a.class", &class),
        RawEntry {
            utf8: true,
            ..RawEntry::new("ä.class", &class)
        },
        RawEntry::new(b"caf\x82.class", &class),
        RawEntry::new("a\\b.class", &class),
    ];
    let jar = dir.path().join("odd.jar");
    std::fs::write(&jar, raw_zip(&entries, &RawZip::default())).expect("write");
    assert_outputs(
        &jar,
        &[
            (
                &["list"],
                "a.class\na\\b.class\ncafé.class\nä.class\na/a.class\n",
            ),
            (&["list", "--classes-only"], "a\na\\b\ncafé\nä\na.a\n"),
            (
                &["version"],
                "Requires: Java 8 (major 52)\n\nClasses by Java version:\n  Java 8  5\n",
            ),
            (
                &["info"],
                &info_without_manifest_text(5, 5, 5 * class.len()),
            ),
        ],
    );
}

// The longest name a ZIP header can hold (the JDK's `ZipFile` rejects it: its whole central
// header must fit in 65,535 bytes); the entry after it must still be read right.
#[test]
fn name_of_65535_bytes() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let simple = "x".repeat(65_535 - "p/.class".len());
    let long = format!("p/{simple}.class");
    assert_eq!(long.len(), 65_535);
    let entries = [
        RawEntry::new(&long, class_bytes(0, 52)),
        RawEntry::new("q/Q.class", class_bytes(0, 55)),
    ];
    let jar = dir.path().join("long.jar");
    std::fs::write(&jar, raw_zip(&entries, &RawZip::default())).expect("write");
    assert_outputs(
        &jar,
        &[
            (&["list"], &format!("{long}\nq/Q.class\n")),
            (&["list", "--classes-only"], &format!("p.{simple}\nq.Q\n")),
            (
                &["version"],
                "Requires: Java 11 (major 55)\n\nClasses by Java version:\n  Java 8   1\n  Java 11  1\n",
            ),
            (&["info"], &info_without_manifest_text(2, 2, 144)),
        ],
    );
}

// Only a trailing `/` makes a directory; external attributes are ignored, as by the JVM.
#[test]
fn directory_attribute_without_slash_is_a_class() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let entries = [
        RawEntry::new("a/A.class", class_bytes(0, 52)),
        RawEntry::new("a/D.class", class_bytes(0, 55)),
    ];
    let mut bytes = raw_zip(&entries, &RawZip::default());
    let central: Vec<usize> = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"PK\x01\x02")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(central.len(), 2);
    // Unix mode 040755 in the high half, the MS-DOS directory bit in the low one.
    bytes[central[1] + 38..central[1] + 42].copy_from_slice(&0x41ED_0010u32.to_le_bytes());
    let jar = dir.path().join("dirbit.jar");
    std::fs::write(&jar, bytes).expect("write");
    assert_outputs(
        &jar,
        &[
            (&["list"], "a/A.class\na/D.class\n"),
            (&["list", "--classes-only"], "a.A\na.D\n"),
            (
                &["version"],
                "Requires: Java 11 (major 55)\n\nClasses by Java version:\n  Java 8   1\n  Java 11  1\n",
            ),
            (&["info"], &info_without_manifest_text(2, 2, 144)),
        ],
    );
}

#[test]
fn entries_sharing_one_local_header() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let class = class_bytes(0, 52);
    let entries = [
        RawEntry::new("a/A.class", &class),
        RawEntry::new("b/B.class", &class),
        RawEntry::new("c/C.class", &class),
    ];
    let mut bytes = raw_zip(&entries, &RawZip::default());
    let central: Vec<usize> = bytes
        .windows(4)
        .enumerate()
        .filter(|(_, w)| *w == b"PK\x01\x02")
        .map(|(i, _)| i)
        .collect();
    assert_eq!(central.len(), 3);
    for &at in &central[1..] {
        bytes[at + 42..at + 46].copy_from_slice(&0u32.to_le_bytes());
    }
    let jar = dir.path().join("overlap.jar");
    std::fs::write(&jar, bytes).expect("write");
    assert_outputs(
        &jar,
        &[
            (&["list"], "a/A.class\nb/B.class\nc/C.class\n"),
            (&["list", "--classes-only"], "a.A\nb.B\nc.C\n"),
            (
                &["version"],
                "Requires: Java 8 (major 52)\n\nClasses by Java version:\n  Java 8  3\n",
            ),
            (
                &["info"],
                &info_without_manifest_text(3, 3, 3 * class.len()),
            ),
        ],
    );
}

#[test]
fn archive_comment_of_65535_bytes() {
    use common::{RawEntry, RawZip, raw_zip};
    let dir = TempDir::new().expect("tempdir");
    let opts = RawZip {
        comment: vec![b'#'; 65_535],
        ..RawZip::default()
    };
    let entries = [RawEntry::new("a/A.class", class_bytes(0, 61))];
    let jar = dir.path().join("comment.jar");
    std::fs::write(&jar, raw_zip(&entries, &opts)).expect("write");
    assert_outputs(
        &jar,
        &[
            (&["list"], "a/A.class\n"),
            (&["list", "--classes-only"], "a.A\n"),
            (
                &["version"],
                "Requires: Java 17 (major 61)\n\nClasses by Java version:\n  Java 17  1\n",
            ),
            (&["info"], &info_without_manifest_text(1, 1, 72)),
        ],
    );
}

fn json_jar(dir: &Path) -> std::path::PathBuf {
    make_jar_with_manifest(
        dir,
        "j.jar",
        &[("Multi-Release", "true"), ("Created-By", "t")],
        &[
            ("com/A.class", class_bytes(0, 52)),
            ("com/P.class", class_bytes(0xFFFF, 61)),
            ("com/Broken.class", vec![0u8; 16]),
            ("META-INF/versions/21/com/B.class", class_bytes(0, 65)),
            ("META-INF/versions/9/module-info.class", class_bytes(0, 53)),
        ],
    )
}

fn json_of(args: &[&std::ffi::OsStr]) -> serde_json::Value {
    let out = jarscope().args(args).output().expect("run");
    assert_eq!(out.status.code(), Some(0));
    assert!(out.stdout.ends_with(b"}\n"));
    serde_json::from_slice(&out.stdout).expect("json")
}

#[test]
fn version_json_has_every_field() {
    let dir = TempDir::new().expect("tempdir");
    let jar = json_jar(dir.path());
    let v = json_of(&["version".as_ref(), jar.as_os_str(), "--json".as_ref()]);
    assert_eq!(v["path"], jar.display().to_string());
    assert_eq!(
        v["requires"],
        serde_json::json!({"major": 61, "java": "17"})
    );
    assert_eq!(
        v["classes"],
        serde_json::json!([
            {"major": 52, "java": "8", "count": 1},
            {"major": 61, "java": "17", "count": 1}
        ])
    );
    assert_eq!(v["multi_release"], true);
    assert_eq!(
        v["versioned"],
        serde_json::json!([{"release": 21, "classes": [{"major": 65, "java": "21", "count": 1}]}])
    );
    assert_eq!(v["ignored_versioned"], 0);
    assert_eq!(
        v["module_info"],
        serde_json::json!([{"path": "META-INF/versions/9/module-info.class", "major": 53, "java": "9"}])
    );
    assert_eq!(
        v["preview"],
        serde_json::json!([{"path": "com/P.class", "major": 61, "java": "17"}])
    );
    assert_eq!(v["invalid"][0]["path"], "com/Broken.class");
    assert!(v["invalid"][0]["error"].is_string());
    assert_eq!(v["warnings"], serde_json::json!([]));
}

#[test]
fn info_json_has_every_field() {
    let dir = TempDir::new().expect("tempdir");
    let jar = json_jar(dir.path());
    let v = json_of(&["--json".as_ref(), "info".as_ref(), jar.as_os_str()]);
    let raw = jarscope()
        .args(["info", "--json"])
        .arg(&jar)
        .output()
        .expect("run");
    let raw = String::from_utf8(raw.stdout).expect("utf-8");
    let pos = |k: &str| raw.find(k).expect(k);
    assert!(pos("\"Manifest-Version\"") < pos("\"Multi-Release\""));
    assert!(pos("\"Multi-Release\"") < pos("\"Created-By\""));
    assert_eq!(v["path"], jar.display().to_string());
    let manifest = v["manifest"].as_object().expect("manifest");
    assert_eq!(manifest.len(), 3);
    assert_eq!(manifest["Created-By"], "t");
    assert_eq!(v["multi_release"], true);
    assert_eq!(v["entries"], 6);
    assert_eq!(v["classes"], 5);
    assert!(v["compressed_size"].is_u64());
    assert!(v["uncompressed_size"].as_u64() > Some(0));
    assert_eq!(v["warnings"], serde_json::json!([]));
}

#[test]
fn json_errors_leave_stdout_empty() {
    let dir = TempDir::new().expect("tempdir");
    let junk = dir.path().join("junk.jar");
    std::fs::write(&junk, b"not a zip at all").expect("write");
    for path in [dir.path().join("missing.jar"), junk] {
        for cmd in ["version", "info"] {
            let out = jarscope()
                .arg(cmd)
                .arg(&path)
                .arg("--json")
                .output()
                .expect("run");
            assert_eq!(out.status.code(), Some(2));
            assert!(out.stdout.is_empty());
            assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: "));
        }
    }
}

#[test]
fn json_into_closed_stdout_does_not_panic() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    let jar = json_jar(dir.path());
    for cmd in ["version", "info"] {
        let mut child = Std::new(assert_cmd::cargo::cargo_bin("jarscope"))
            .args([cmd, "--json"])
            .arg(&jar)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        drop(child.stdout.take());
        let out = child.wait_with_output().expect("wait");
        assert_ne!(out.status.code(), Some(101));
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

#[test]
fn help_shows_json_flag() {
    for args in [&["--help"][..], &["version", "--help"]] {
        let out = jarscope().args(args).output().expect("run");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("--json"), "{text}");
    }
}

fn json_stdout(args: &[&std::ffi::OsStr], code: i32) -> (serde_json::Value, String) {
    let out = jarscope().args(args).output().expect("run");
    assert_eq!(out.status.code(), Some(code));
    (
        serde_json::from_slice(&out.stdout).expect("json"),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

#[test]
fn list_json_matches_text() {
    let dir = TempDir::new().expect("tempdir");
    let jar = json_jar(dir.path());
    let text = jarscope().arg("list").arg(&jar).output().expect("run");
    let text = String::from_utf8(text.stdout).expect("utf-8");
    let (v, _) = json_stdout(&["list".as_ref(), jar.as_os_str(), "--json".as_ref()], 0);
    assert_eq!(v["path"], jar.display().to_string());
    let entries: Vec<&str> = v["entries"]
        .as_array()
        .expect("entries")
        .iter()
        .map(|e| e.as_str().expect("str"))
        .collect();
    assert_eq!(entries.join("\n") + "\n", text);
}

#[test]
fn list_classes_only_json() {
    let dir = TempDir::new().expect("tempdir");
    let jar = json_jar(dir.path());
    let (v, _) = json_stdout(
        &[
            "--json".as_ref(),
            "list".as_ref(),
            "--classes-only".as_ref(),
            jar.as_os_str(),
        ],
        0,
    );
    let text = jarscope()
        .args(["list", "--classes-only"])
        .arg(&jar)
        .output()
        .expect("run");
    let text = String::from_utf8(text.stdout).expect("utf-8");
    let lines: Vec<String> = v["classes"]
        .as_array()
        .expect("classes")
        .iter()
        .map(|c| match c["location"].as_str() {
            Some(l) => format!("{} ({l})", c["name"].as_str().expect("name")),
            None => c["name"].as_str().expect("name").to_string(),
        })
        .collect();
    assert_eq!(lines.join("\n") + "\n", text);
    assert!(v["classes"][0]["location"].is_null());
    assert_eq!(v["classes"][3]["location"], "META-INF/versions/9");
}

#[test]
fn find_json_found_and_not_found() {
    let (dir, a, b) = find_tree();
    let (v, err) = json_stdout(
        &[
            "find".as_ref(),
            "com.foo.Bar".as_ref(),
            dir.path().as_os_str(),
            "--json".as_ref(),
        ],
        0,
    );
    assert_eq!(v["query"], "com.foo.Bar");
    assert_eq!(v["pattern"], false);
    assert_eq!(v["matches"][0]["path"], a);
    assert_eq!(v["matches"][1]["path"], b);
    assert_eq!(
        v["matches"][0]["classes"],
        serde_json::json!([{"name": "com.foo.Bar", "location": null}])
    );
    assert_eq!(v["jars"], 3);
    assert_eq!(v["skipped"], 0);
    assert!(err.contains("2 matches in 3 jars"), "{err}");
    let text = jarscope()
        .args(["find", "com.foo.Bar"])
        .arg(dir.path())
        .output()
        .expect("run");
    assert_eq!(String::from_utf8_lossy(&text.stdout), format!("{a}\n{b}\n"));

    let (v, _) = json_stdout(
        &[
            "find".as_ref(),
            "com.Nope".as_ref(),
            dir.path().as_os_str(),
            "--json".as_ref(),
        ],
        1,
    );
    assert_eq!(v["matches"], serde_json::json!([]));

    let (v, _) = json_stdout(
        &[
            "find".as_ref(),
            "com.foo.Bar*".as_ref(),
            dir.path().as_os_str(),
            "--json".as_ref(),
        ],
        0,
    );
    assert_eq!(v["pattern"], true);
    assert_eq!(
        v["matches"][1]["classes"]
            .as_array()
            .expect("classes")
            .len(),
        2
    );
}

#[test]
fn find_json_corrupt_jar_is_skipped_with_a_warning() {
    let (dir, _, _) = find_tree();
    std::fs::write(dir.path().join("bad.jar"), b"garbage garbage").expect("write");
    let (v, err) = json_stdout(
        &[
            "find".as_ref(),
            "com.foo.Bar".as_ref(),
            dir.path().as_os_str(),
            "--json".as_ref(),
        ],
        0,
    );
    assert_eq!(v["skipped"], 1);
    let warnings = v["warnings"].as_array().expect("warnings");
    assert_eq!(warnings.len(), 1);
    let w = warnings[0].as_str().expect("str");
    assert!(err.contains(&format!("warning: {w}\n")), "{err}");
    assert!(err.contains(", 1 skipped ("), "{err}");
}

#[test]
fn find_json_nested() {
    let dir = TempDir::new().expect("tempdir");
    let inner = common::jar_bytes(&[("com/In.class", class_bytes(0, 52))]);
    let outer = make_jar(dir.path(), "outer.jar", &[("META-INF/jars/in.jar", inner)]);
    let (v, _) = json_stdout(
        &[
            "find".as_ref(),
            "--nested".as_ref(),
            "com.In".as_ref(),
            dir.path().as_os_str(),
            "--json".as_ref(),
        ],
        0,
    );
    assert_eq!(
        v["matches"][0]["path"],
        format!("{}!/META-INF/jars/in.jar", outer.display())
    );
}

#[test]
fn list_and_find_json_errors_leave_stdout_empty() {
    let dir = TempDir::new().expect("tempdir");
    let txt = dir.path().join("x.txt");
    std::fs::write(&txt, b"not a zip").expect("write");
    let cases: Vec<Vec<std::ffi::OsString>> = vec![
        vec!["list".into(), dir.path().join("missing.jar").into()],
        vec!["list".into(), "--classes-only".into(), txt.clone().into()],
        vec![
            "find".into(),
            "com.A".into(),
            dir.path().join("missing").into(),
        ],
        vec!["find".into(), "com.A".into(), txt.into()],
        vec!["find".into(), "".into(), dir.path().into()],
    ];
    for args in cases {
        let out = jarscope().args(&args).arg("--json").output().expect("run");
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(out.stdout.is_empty(), "{args:?}");
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: "));
    }
}

#[test]
fn list_and_find_json_into_closed_stdout_do_not_panic() {
    use std::process::{Command as Std, Stdio};
    let dir = TempDir::new().expect("tempdir");
    let names: Vec<String> = (0..20000).map(|i| format!("p/C{i}.class")).collect();
    let entries: Vec<(&str, Vec<u8>)> = names.iter().map(|n| (n.as_str(), Vec::new())).collect();
    let jar = make_jar(dir.path(), "big.jar", &entries);
    let runs: Vec<Vec<std::ffi::OsString>> = vec![
        vec!["list".into(), "--json".into(), jar.clone().into()],
        vec![
            "list".into(),
            "--json".into(),
            "--classes-only".into(),
            jar.clone().into(),
        ],
        vec!["find".into(), "--json".into(), "p.*".into(), jar.into()],
    ];
    for args in runs {
        let mut child = Std::new(assert_cmd::cargo::cargo_bin("jarscope"))
            .args(&args)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn");
        drop(child.stdout.take());
        let out = child.wait_with_output().expect("wait");
        assert_ne!(out.status.code(), Some(101), "{args:?}");
        assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
    }
}

mod mods_cli {
    use super::*;
    use std::process::{Command as Std, Stdio};

    const FABRIC: &str = r#"{"id": "fab", "version": "1.0", "depends": {"minecraft": "1.21.1"}}"#;
    const QUILT: &str = r#"{"quilt_loader": {"id": "qui", "version": "2.0", "depends": [{"id": "minecraft", "versions": "1.21.1"}]}}"#;
    const FORGE: &str = "[[mods]]\nmodId = \"frg\"\nversion = \"4.0\"\n\
        [[dependencies.frg]]\nmodId = \"minecraft\"\nversionRange = \"[1.21.1]\"\n";
    const NEOFORGE: &str = "[[mods]]\nmodId = \"neo\"\nversion = \"3.0\"\n";
    const MCMOD: &str = r#"[{"modid": "old", "version": "5.0", "mcversion": "1.12.2"}]"#;

    fn mod_jar(dir: &Path, name: &str, file: &str, text: &str, major: u16) {
        make_jar(
            dir,
            name,
            &[(file, text.into()), ("a/A.class", class_bytes(0, major))],
        );
    }

    fn mixed() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        let d = dir.path();
        mod_jar(d, "fab.jar", "fabric.mod.json", FABRIC, 65);
        mod_jar(d, "qui.jar", "quilt.mod.json", QUILT, 65);
        mod_jar(d, "frg.jar", "META-INF/mods.toml", FORGE, 65);
        mod_jar(d, "neo.jar", "META-INF/neoforge.mods.toml", NEOFORGE, 65);
        mod_jar(d, "old.jar", "mcmod.info", MCMOD, 52);
        dir
    }

    fn run(args: &[&str], dir: &Path) -> std::process::Output {
        jarscope().args(args).arg(dir).output().expect("run")
    }

    fn strip_time(s: &str) -> String {
        s.lines()
            .map(|l| {
                l.rsplit_once(" (")
                    .filter(|_| l.contains(" in "))
                    .map_or(l, |x| x.0)
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    fn one_row_per_loader() {
        let dir = mixed();
        let out = run(&["mods"], dir.path());
        assert_eq!(out.status.code(), Some(0));
        let text = String::from_utf8_lossy(&out.stdout);
        let rows: Vec<Vec<&str>> = text
            .lines()
            .map(|l| l.split_whitespace().collect())
            .collect();
        assert_eq!(
            rows[0],
            [
                "LOADER",
                "MOD",
                "ID",
                "VERSION",
                "MINECRAFT",
                "JAVA",
                "FILE"
            ]
        );
        let want = [
            ["fabric", "fab", "1.0", "1.21.1", "21", "fab.jar"],
            ["forge", "frg", "4.0", "[1.21.1]", "21", "frg.jar"],
            ["neoforge", "neo", "3.0", "-", "21", "neo.jar"],
            ["forge", "old", "5.0", "1.12.2", "8", "old.jar"],
            ["quilt", "qui", "2.0", "1.21.1", "21", "qui.jar"],
        ];
        assert_eq!(rows.len(), 6, "{text}");
        for (row, want) in rows[1..].iter().zip(want) {
            assert_eq!(row.as_slice(), want, "{text}");
        }
        assert!(text.lines().all(|l| l == l.trim_end()));
    }

    #[test]
    fn json_matches_text() {
        let dir = mixed();
        let text = run(&["mods"], dir.path());
        let json = run(&["mods", "--json"], dir.path());
        assert_eq!(json.status.code(), Some(0));
        assert_eq!(
            strip_time(&String::from_utf8_lossy(&text.stderr)),
            strip_time(&String::from_utf8_lossy(&json.stderr))
        );
        let v: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
        assert_eq!(v["path"], dir.path().display().to_string());
        assert_eq!(v["skipped"], 0);
        let jars = v["jars"].as_array().expect("jars");
        let ids: Vec<&str> = jars
            .iter()
            .map(|j| j["mods"][0]["id"].as_str().expect("id"))
            .collect();
        assert_eq!(ids, ["fab", "frg", "neo", "old", "qui"]);
        let text = String::from_utf8_lossy(&text.stdout);
        for (j, line) in jars.iter().zip(text.lines().skip(1)) {
            let name = Path::new(j["path"].as_str().expect("path"))
                .file_name()
                .expect("name")
                .to_string_lossy()
                .into_owned();
            assert!(line.ends_with(&name), "{line}");
        }
        let fab = &jars[0];
        assert_eq!(fab["loader"], "fabric");
        assert_eq!(fab["metadata"], "fabric.mod.json");
        assert_eq!(fab["loaders"], serde_json::json!(["fabric"]));
        assert_eq!(
            fab["requires"],
            serde_json::json!({"major": 65, "java": "21"})
        );
        assert_eq!(fab["mods"][0]["version"], "1.0");
        assert_eq!(fab["mods"][0]["minecraft"], "1.21.1");
        assert!(fab["mods"][0]["java"].is_null());
        assert_eq!(fab["mods"][0]["provides"], serde_json::json!([]));
        assert!(v["warnings"].is_array());
    }

    #[test]
    fn duplicates_and_folder_warnings() {
        let dir = TempDir::new().expect("tempdir");
        let d = dir.path();
        let sodium = |v: &str| {
            format!(r#"{{"id": "sodium", "version": "{v}", "depends": {{"minecraft": "1.21.1"}}}}"#)
        };
        mod_jar(d, "sodium-0.5.jar", "fabric.mod.json", &sodium("0.5"), 65);
        mod_jar(d, "sodium-0.6.jar", "fabric.mod.json", &sodium("0.6"), 65);
        mod_jar(
            d,
            "other.jar",
            "fabric.mod.json",
            r#"{"id": "other", "depends": {"minecraft": "1.21.1"}}"#,
            65,
        );
        mod_jar(
            d,
            "oldmc.jar",
            "fabric.mod.json",
            r#"{"id": "oldmc", "depends": {"minecraft": "1.20.1"}}"#,
            65,
        );
        mod_jar(
            d,
            "newjava.jar",
            "fabric.mod.json",
            r#"{"id": "newjava", "depends": {"minecraft": "1.21.1"}}"#,
            69,
        );
        mod_jar(d, "forge.jar", "META-INF/mods.toml", FORGE, 65);
        let out = run(&["mods"], d);
        assert_eq!(out.status.code(), Some(0));
        let err = String::from_utf8_lossy(&out.stderr);
        for w in [
            "warning: 2 jars provide mod id \"sodium\": sodium-0.5.jar, sodium-0.6.jar\n",
            "warning: forge.jar is a forge mod, most mods here are fabric\n",
            "warning: oldmc.jar is for Minecraft 1.20.1, most mods here are for 1.21.1\n",
            "warning: newjava.jar needs Java 25, most mods here need Java 21\n",
        ] {
            assert_eq!(err.matches(w).count(), 1, "{w}{err}");
        }
        assert!(
            err.contains("6 mods in 6 jars: fabric, Minecraft 1.21.1, Java 21 ("),
            "{err}"
        );
        let json = run(&["mods", "--json"], d);
        let v: serde_json::Value = serde_json::from_slice(&json.stdout).expect("json");
        let warnings = v["warnings"].as_array().expect("warnings");
        assert!(
            warnings
                .iter()
                .any(|w| w == "2 jars provide mod id \"sodium\": sodium-0.5.jar, sodium-0.6.jar"),
            "{warnings:?}"
        );
        assert_eq!(v["loader"], "fabric");
        assert_eq!(v["minecraft"], "1.21.1");
        assert_eq!(v["java"], serde_json::json!({"major": 65, "java": "21"}));
    }

    #[test]
    fn errors_and_edge_cases() {
        let dir = TempDir::new().expect("tempdir");
        let txt = dir.path().join("x.txt");
        std::fs::write(&txt, b"not a zip").expect("write");
        for json in [false, true] {
            for path in [dir.path().join("missing"), txt.clone()] {
                let mut c = jarscope();
                c.arg("mods");
                if json {
                    c.arg("--json");
                }
                let out = c.arg(&path).output().expect("run");
                assert_eq!(out.status.code(), Some(2));
                assert!(out.stdout.is_empty());
                assert!(String::from_utf8_lossy(&out.stderr).starts_with("error: "));
            }
        }
        let empty = TempDir::new().expect("tempdir");
        let out = run(&["mods"], empty.path());
        assert_eq!(out.status.code(), Some(0));
        assert!(out.stdout.is_empty());
        assert!(String::from_utf8_lossy(&out.stderr).starts_with("0 mods in 0 jars ("));

        let d = TempDir::new().expect("tempdir");
        mod_jar(d.path(), "fab.jar", "fabric.mod.json", FABRIC, 65);
        std::fs::write(d.path().join("bad.jar"), b"garbage").expect("write");
        let out = run(&["mods"], d.path());
        assert_eq!(out.status.code(), Some(0));
        let err = String::from_utf8_lossy(&out.stderr);
        assert!(err.contains("warning: "), "{err}");
        assert!(err.contains("1 mod in 2 jars, 1 skipped ("), "{err}");
    }

    #[test]
    fn closed_stdout_does_not_panic() {
        let dir = mixed();
        for json in [false, true] {
            let mut args = vec!["mods"];
            if json {
                args.push("--json");
            }
            let mut child = Std::new(assert_cmd::cargo::cargo_bin("jarscope"))
                .args(&args)
                .arg(dir.path())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn()
                .expect("spawn");
            drop(child.stdout.take());
            let out = child.wait_with_output().expect("wait");
            assert_ne!(out.status.code(), Some(101));
            assert!(!String::from_utf8_lossy(&out.stderr).contains("panicked"));
        }
    }

    #[test]
    fn help_lists_mods() {
        let out = jarscope().arg("--help").output().expect("run");
        assert!(String::from_utf8_lossy(&out.stdout).contains("mods"));
        let out = jarscope().args(["mods", "--help"]).output().expect("run");
        let text = String::from_utf8_lossy(&out.stdout);
        assert!(text.contains("Mods folder"), "{text}");
    }
}
