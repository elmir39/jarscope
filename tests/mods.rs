mod common;

use std::path::Path;

use common::{
    RawEntry, RawZip, class_bytes, jar_bytes, make_jar, make_jar_with_manifest, manifest_bytes,
    raw_zip, stored_jar_bytes,
};
use jarscope::modmeta::{Loader, MetadataFile};
use jarscope::mods::{ModJar, mod_jars, scan_mod_jar, scan_mods};
use tempfile::TempDir;

const FABRIC: &str = r#"{"id": "fab", "version": "1.0", "depends": {"minecraft": "1.21.1"}}"#;
const QUILT: &str = r#"{"quilt_loader": {"id": "qui", "version": "2.0"}}"#;
const NEOFORGE: &str = "[[mods]]\nmodId = \"neo\"\nversion = \"3.0\"\n";
const FORGE: &str = "[[mods]]\nmodId = \"frg\"\nversion = \"4.0\"\n\
    [[dependencies.frg]]\nmodId = \"minecraft\"\nversionRange = \"[1.20.1]\"\n";
const MCMOD: &str = r#"[{"modid": "old", "version": "5.0", "mcversion": "1.12.2"}]"#;

fn all_files() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("fabric.mod.json", FABRIC.into()),
        ("quilt.mod.json", QUILT.into()),
        ("META-INF/neoforge.mods.toml", NEOFORGE.into()),
        ("META-INF/mods.toml", FORGE.into()),
        ("mcmod.info", MCMOD.into()),
    ]
}

fn scan(path: &Path) -> ModJar {
    scan_mod_jar(path).expect("scan_mod_jar")
}

// (file, loader, parsed, mod ids) per metadata file found.
fn summary(jar: &ModJar) -> Vec<(MetadataFile, Loader, bool, Vec<String>)> {
    jar.metadata
        .iter()
        .map(|m| {
            let ids = m.mods.iter().map(|i| i.id.clone().unwrap_or_default());
            (m.file, m.loader, m.parsed, ids.collect())
        })
        .collect()
}

fn ids(list: &[&str]) -> Vec<String> {
    list.iter().map(|s| s.to_string()).collect()
}

#[test]
fn each_metadata_file_alone() {
    let dir = TempDir::new().expect("tempdir");
    let expected = [
        (MetadataFile::FabricModJson, Loader::Fabric, "fab", "1.0"),
        (MetadataFile::QuiltModJson, Loader::Quilt, "qui", "2.0"),
        (
            MetadataFile::NeoForgeModsToml,
            Loader::NeoForge,
            "neo",
            "3.0",
        ),
        (MetadataFile::ModsToml, Loader::Forge, "frg", "4.0"),
        (MetadataFile::McmodInfo, Loader::Forge, "old", "5.0"),
    ];
    for ((name, data), (file, loader, id, version)) in all_files().into_iter().zip(expected) {
        assert_eq!(name, file.name());
        let jar = make_jar(
            dir.path(),
            &format!("{id}.jar"),
            &[(name, data), ("a/A.class", class_bytes(0, 61))],
        );
        let r = scan(&jar);
        assert_eq!(r.path, jar);
        assert_eq!(summary(&r), [(file, loader, true, ids(&[id]))], "{name}");
        assert_eq!(r.metadata[0].mods[0].version.as_deref(), Some(version));
        assert!(r.warnings.is_empty(), "{:?}", r.warnings);
        assert_eq!(r.required_major, Some(61));
    }
}

#[test]
fn minecraft_requirements_are_parsed() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(dir.path(), "a.jar", &all_files());
    let r = scan(&jar);
    let minecraft = |i: usize| {
        let mc = r.metadata[i].mods[0].minecraft.as_ref();
        mc.map(|m| (m.text.clone(), m.range.is_some()))
    };
    assert_eq!(minecraft(0), Some(("1.21.1".into(), true)));
    assert_eq!(minecraft(1), None);
    assert_eq!(minecraft(3), Some(("[1.20.1]".into(), true)));
    assert_eq!(minecraft(4), Some(("1.12.2".into(), false)));
}

#[test]
fn multi_loader_jar_reads_all_five_files_in_order() {
    let dir = TempDir::new().expect("tempdir");
    // Reverse archive order: the result still follows `MetadataFile::ALL`.
    let mut entries = all_files();
    entries.reverse();
    entries.push(("a/A.class", class_bytes(0, 65)));
    let jar = make_jar(dir.path(), "multi.jar", &entries);
    let r = scan(&jar);
    assert_eq!(
        summary(&r),
        [
            (
                MetadataFile::FabricModJson,
                Loader::Fabric,
                true,
                ids(&["fab"])
            ),
            (
                MetadataFile::QuiltModJson,
                Loader::Quilt,
                true,
                ids(&["qui"])
            ),
            (
                MetadataFile::NeoForgeModsToml,
                Loader::NeoForge,
                true,
                ids(&["neo"])
            ),
            (MetadataFile::ModsToml, Loader::Forge, true, ids(&["frg"])),
            (MetadataFile::McmodInfo, Loader::Forge, true, ids(&["old"])),
        ]
    );
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.required_major, Some(65));
}

#[test]
fn names_are_exact_and_at_the_root() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "a.jar",
        &[
            ("Fabric.mod.json", FABRIC.into()),
            ("sub/fabric.mod.json", FABRIC.into()),
            ("meta-inf/mods.toml", FORGE.into()),
            ("mods.toml", FORGE.into()),
            ("fabric.mod.json/", Vec::new()),
            ("a/A.class", class_bytes(0, 52)),
        ],
    );
    let r = scan(&jar);
    assert!(r.metadata.is_empty(), "{:?}", summary(&r));
}

#[test]
fn duplicated_metadata_last_record_wins() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("dup.jar");
    let first = r#"{"id": "first"}"#;
    let second = r#"{"id": "second"}"#;
    let entries = [
        RawEntry::new("fabric.mod.json", first),
        RawEntry::new("a/A.class", class_bytes(0, 52)),
        RawEntry::new("fabric.mod.json", second),
    ];
    std::fs::write(&path, raw_zip(&entries, &RawZip::default())).expect("write");
    let r = scan(&path);
    assert_eq!(
        summary(&r),
        [(
            MetadataFile::FabricModJson,
            Loader::Fabric,
            true,
            ids(&["second"])
        )]
    );
}

#[test]
fn stored_and_deflated_metadata() {
    let dir = TempDir::new().expect("tempdir");
    let mut entries = all_files();
    entries.push(("a/A.class", class_bytes(0, 52)));
    for (name, bytes) in [
        ("stored.jar", stored_jar_bytes(&entries)),
        ("deflated.jar", jar_bytes(&entries)),
    ] {
        let path = dir.path().join(name);
        std::fs::write(&path, bytes).expect("write");
        let r = scan(&path);
        assert_eq!(r.metadata.len(), 5, "{name}");
        assert!(r.metadata.iter().all(|m| m.parsed && m.mods.len() == 1));
        assert!(r.warnings.is_empty(), "{name}: {:?}", r.warnings);
    }
}

#[test]
fn wrong_crc_warns_and_keeps_the_jar() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("crc.jar");
    let entries = [
        RawEntry::new("fabric.mod.json", FABRIC),
        RawEntry::new("META-INF/mods.toml", FORGE),
        RawEntry::new("a/A.class", class_bytes(0, 52)),
    ];
    let mut bytes = raw_zip(&entries, &RawZip::default());
    let at = bytes
        .windows(FABRIC.len())
        .position(|w| w == FABRIC.as_bytes())
        .expect("stored data");
    // `fab` → `fob`: still valid JSON, so only the CRC can reject it.
    let id = at + FABRIC.find("fab").expect("id");
    bytes[id + 1] = b'o';
    std::fs::write(&path, bytes).expect("write");

    let r = scan(&path);
    assert_eq!(
        summary(&r),
        [
            (MetadataFile::FabricModJson, Loader::Fabric, false, vec![]),
            (MetadataFile::ModsToml, Loader::Forge, true, ids(&["frg"])),
        ]
    );
    assert_eq!(
        r.warnings,
        [format!(
            "{}: cannot read fabric.mod.json: CRC-32 mismatch",
            path.display()
        )]
    );
    assert_eq!(r.required_major, Some(52));
}

#[test]
fn metadata_over_one_mib_warns() {
    let dir = TempDir::new().expect("tempdir");
    let padded = |len: usize| {
        let mut v = FABRIC.as_bytes().to_vec();
        v.resize(len, b' ');
        v
    };
    let limit = 1 << 20;
    let at_limit = make_jar(
        dir.path(),
        "limit.jar",
        &[("fabric.mod.json", padded(limit))],
    );
    let r = scan(&at_limit);
    assert_eq!(
        summary(&r),
        [(
            MetadataFile::FabricModJson,
            Loader::Fabric,
            true,
            ids(&["fab"])
        )]
    );
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);

    let over = make_jar(
        dir.path(),
        "over.jar",
        &[
            ("fabric.mod.json", padded(limit + 1)),
            ("mcmod.info", MCMOD.into()),
        ],
    );
    let r = scan(&over);
    assert_eq!(
        summary(&r),
        [
            (MetadataFile::FabricModJson, Loader::Fabric, false, vec![]),
            (MetadataFile::McmodInfo, Loader::Forge, true, ids(&["old"])),
        ]
    );
    assert_eq!(
        r.warnings,
        [format!(
            "{}: cannot read fabric.mod.json: is larger than 1 MiB",
            over.display()
        )]
    );
}

#[test]
fn unparsable_metadata_warns_with_the_file_loader() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "bad.jar",
        &[
            ("META-INF/mods.toml", b"[[mods]\n".to_vec()),
            ("quilt.mod.json", b"{".to_vec()),
            ("a/A.class", class_bytes(0, 52)),
        ],
    );
    let r = scan(&jar);
    assert_eq!(
        summary(&r),
        [
            (MetadataFile::QuiltModJson, Loader::Quilt, false, vec![]),
            (MetadataFile::ModsToml, Loader::Forge, false, vec![]),
        ]
    );
    let prefix = format!("{}: cannot parse ", jar.display());
    assert_eq!(r.warnings.len(), 2, "{:?}", r.warnings);
    assert!(r.warnings[0].starts_with(&format!("{prefix}quilt.mod.json: ")));
    assert!(r.warnings[1].starts_with(&format!("{prefix}META-INF/mods.toml: ")));
}

#[test]
fn jar_version_comes_from_the_manifest() {
    let dir = TempDir::new().expect("tempdir");
    let toml = "[[mods]]\nmodId = \"jade\"\nversion = \"${file.jarVersion}\"\n";
    let with = make_jar_with_manifest(
        dir.path(),
        "with.jar",
        &[("Implementation-Version", "11.13.3+forge")],
        &[("META-INF/mods.toml", toml.into())],
    );
    let without = make_jar_with_manifest(
        dir.path(),
        "without.jar",
        &[],
        &[("META-INF/mods.toml", toml.into())],
    );
    let version = |path: &Path| scan(path).metadata[0].mods[0].version.clone();
    assert_eq!(version(&with).as_deref(), Some("11.13.3+forge"));
    assert_eq!(version(&without).as_deref(), Some("${file.jarVersion}"));
}

// A versioned class before the manifest makes `scan_jar` read the manifest ahead; metadata
// after it is still collected and `${file.jarVersion}` still resolved.
#[test]
fn metadata_with_manifest_read_ahead() {
    let dir = TempDir::new().expect("tempdir");
    let toml = "[[mods]]\nmodId = \"mr\"\nversion = \"${file.jarVersion}\"\n";
    let manifest = manifest_bytes(&[("Multi-Release", "true"), ("Implementation-Version", "7")]);
    let jar = make_jar(
        dir.path(),
        "mr.jar",
        &[
            ("META-INF/versions/17/a/A.class", class_bytes(0, 61)),
            ("META-INF/mods.toml", toml.into()),
            ("META-INF/MANIFEST.MF", manifest),
            ("a/A.class", class_bytes(0, 52)),
            ("fabric.mod.json", FABRIC.into()),
        ],
    );
    let r = scan(&jar);
    assert_eq!(
        summary(&r),
        [
            (
                MetadataFile::FabricModJson,
                Loader::Fabric,
                true,
                ids(&["fab"])
            ),
            (MetadataFile::ModsToml, Loader::Forge, true, ids(&["mr"])),
        ]
    );
    assert_eq!(r.metadata[1].mods[0].version.as_deref(), Some("7"));
    assert_eq!(r.required_major, Some(52));
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
}

#[test]
fn required_major_is_the_highest_base_class() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(
        dir.path(),
        "a.jar",
        &[
            ("fabric.mod.json", FABRIC.into()),
            ("a/A.class", class_bytes(0, 61)),
            ("a/B.class", class_bytes(0, 65)),
            ("a/C.class", class_bytes(0, 61)),
        ],
    );
    assert_eq!(scan(&jar).required_major, Some(65));
}

#[test]
fn no_metadata_is_not_an_error() {
    let dir = TempDir::new().expect("tempdir");
    let jar = make_jar(dir.path(), "lib.jar", &[("a/A.class", class_bytes(0, 52))]);
    let r = scan(&jar);
    assert!(r.metadata.is_empty());
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.required_major, Some(52));
}

#[test]
fn no_classes_warning_only_without_metadata() {
    let dir = TempDir::new().expect("tempdir");
    let data = make_jar(
        dir.path(),
        "data.jar",
        &[
            ("fabric.mod.json", FABRIC.into()),
            ("assets/x.png", vec![1]),
        ],
    );
    let r = scan(&data);
    assert!(r.warnings.is_empty(), "{:?}", r.warnings);
    assert_eq!(r.required_major, None);

    let plain = make_jar(dir.path(), "plain.jar", &[("readme.txt", vec![1])]);
    assert_eq!(
        scan(&plain).warnings,
        [format!(
            "{}: no classes and no manifest, probably not a JAR",
            plain.display()
        )]
    );
}

#[test]
fn not_a_zip_is_an_error() {
    let dir = TempDir::new().expect("tempdir");
    let path = dir.path().join("bad.jar");
    std::fs::write(&path, b"not a zip").expect("write");
    let err = format!("{:#}", scan_mod_jar(&path).expect_err("error"));
    assert!(err.contains("is not a valid JAR/ZIP file"), "{err}");
}

fn names(paths: &[std::path::PathBuf]) -> Vec<String> {
    paths
        .iter()
        .map(|p| p.file_name().expect("name").to_string_lossy().into_owned())
        .collect()
}

#[test]
fn folder_top_level_jars_sorted_bytewise() {
    use std::os::unix::fs::symlink;
    let tmp = TempDir::new().expect("tempdir");
    let dir = tmp.path().join("mods");
    std::fs::create_dir(&dir).expect("mkdir");
    let mod_jar = |name: &str| {
        let id = name.replace('.', "_");
        let json = format!(r#"{{"id": "{id}"}}"#);
        make_jar(
            &dir,
            name,
            &[
                ("fabric.mod.json", json.into_bytes()),
                ("a/A.class", class_bytes(0, 61)),
            ],
        )
    };
    mod_jar("b.jar");
    mod_jar("X.JAR");
    mod_jar("a.jar");
    mod_jar(".hidden.jar");
    mod_jar("._a.jar");
    mod_jar("off.jar.disabled");
    std::fs::write(dir.join("corrupt.jar"), b"garbage").expect("write");
    std::fs::create_dir(dir.join("sub")).expect("mkdir");
    mod_jar("sub/nested.jar");
    std::fs::create_dir(dir.join("folder.jar")).expect("mkdir");
    let outside = make_jar(
        tmp.path(),
        "outside.jar",
        &[("fabric.mod.json", br#"{"id": "linked"}"#.to_vec())],
    );
    symlink(&outside, dir.join("link.jar")).expect("symlink");
    symlink(dir.join("missing.jar"), dir.join("dangling.jar")).expect("symlink");

    let (jars, warnings) = mod_jars(&dir).expect("mod_jars");
    assert_eq!(
        names(&jars),
        ["X.JAR", "a.jar", "b.jar", "corrupt.jar", "link.jar"]
    );
    assert!(jars.iter().all(|p| p.parent() == Some(dir.as_path())));
    assert!(warnings.is_empty(), "{warnings:?}");

    let scan = scan_mods(&dir).expect("scan_mods");
    assert_eq!(scan.skipped, 1);
    assert_eq!(scan.warnings.len(), 1, "{:?}", scan.warnings);
    assert!(
        scan.warnings[0].contains("corrupt.jar"),
        "{:?}",
        scan.warnings
    );
    assert!(scan.warnings[0].contains("is not a valid JAR/ZIP file"));
    let found: Vec<_> = scan
        .jars
        .iter()
        .map(|j| j.metadata[0].mods[0].id.clone().unwrap_or_default())
        .collect();
    assert_eq!(found, ["X_JAR", "a_jar", "b_jar", "linked"]);
}

#[test]
fn missing_folder_is_an_error() {
    let tmp = TempDir::new().expect("tempdir");
    let missing = tmp.path().join("nope");
    let err = format!("{:#}", mod_jars(&missing).expect_err("error"));
    assert!(
        err.starts_with(&format!("cannot read {}", missing.display())),
        "{err}"
    );
    assert!(scan_mods(&missing).is_err());
}

#[test]
fn single_jar_path() {
    let tmp = TempDir::new().expect("tempdir");
    let jar = make_jar(tmp.path(), "one.jar", &all_files());
    let (jars, warnings) = mod_jars(&jar).expect("mod_jars");
    assert_eq!(jars, std::slice::from_ref(&jar));
    assert!(warnings.is_empty());
    let scan = scan_mods(&jar).expect("scan_mods");
    assert_eq!(scan.jars.len(), 1);
    assert_eq!(scan.jars[0].path, jar);
    assert_eq!(scan.skipped, 0);

    // Like `find`: a single file that isn't a JAR is an error, not a skipped JAR.
    let bad = tmp.path().join("bad.txt");
    std::fs::write(&bad, b"garbage").expect("write");
    let err = format!("{:#}", scan_mods(&bad).expect_err("error"));
    assert!(err.contains("is not a valid JAR/ZIP file"), "{err}");
}

#[test]
fn instance_folder_hint() {
    let tmp = TempDir::new().expect("tempdir");
    std::fs::create_dir(tmp.path().join("mods")).expect("mkdir");
    let (jars, warnings) = mod_jars(tmp.path()).expect("mod_jars");
    assert!(jars.is_empty());
    assert_eq!(
        warnings,
        [format!(
            "no JARs here; mods are usually in {}",
            tmp.path().join("mods").display()
        )]
    );
    let scan = scan_mods(tmp.path()).expect("scan_mods");
    assert!(scan.jars.is_empty());
    assert_eq!(scan.warnings, warnings);

    make_jar(tmp.path(), "a.jar", &[("a/A.class", class_bytes(0, 52))]);
    assert!(mod_jars(tmp.path()).expect("mod_jars").1.is_empty());

    let empty = TempDir::new().expect("tempdir");
    assert_eq!(mod_jars(empty.path()).expect("mod_jars"), (vec![], vec![]));
}
