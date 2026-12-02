use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

use serde::Serialize;
use serde::ser::{SerializeStruct, Serializer};

use crate::classfile::java_version;
use crate::find::{ClassLocation, FindReport, Location, Query};
use crate::jar::{EntryNames, JarInfo, JarReport};
use crate::manifest::Manifest;
use crate::mods::ModsReport;
use crate::names::ClassName;
use crate::render::{sorted_classes, sorted_names};

#[derive(Serialize)]
struct Requires {
    major: u16,
    java: Option<String>,
}

#[derive(Serialize)]
struct ClassCount {
    major: u16,
    java: Option<String>,
    count: usize,
}

#[derive(Serialize)]
struct Versioned {
    release: u32,
    classes: Vec<ClassCount>,
}

#[derive(Serialize)]
struct MajorEntry<'a> {
    path: &'a str,
    major: u16,
    java: Option<String>,
}

#[derive(Serialize)]
struct InvalidEntry<'a> {
    path: &'a str,
    error: &'a str,
}

#[derive(Serialize)]
struct VersionDoc<'a> {
    path: String,
    requires: Option<Requires>,
    classes: Vec<ClassCount>,
    multi_release: bool,
    versioned: Vec<Versioned>,
    ignored_versioned: usize,
    module_info: Vec<MajorEntry<'a>>,
    preview: Vec<MajorEntry<'a>>,
    invalid: Vec<InvalidEntry<'a>>,
    warnings: &'a [String],
}

// Keeps file order, which a serde_json::Map would not.
struct ManifestView<'a>(&'a Manifest);

impl Serialize for ManifestView<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_map(self.0.attributes())
    }
}

#[derive(Serialize)]
struct InfoDoc<'a> {
    path: String,
    manifest: Option<ManifestView<'a>>,
    multi_release: bool,
    entries: u64,
    classes: u64,
    compressed_size: u64,
    uncompressed_size: u64,
    warnings: &'a [String],
}

fn counts(map: &BTreeMap<u16, usize>) -> Vec<ClassCount> {
    map.iter()
        .map(|(&major, &count)| ClassCount {
            major,
            java: java_version(major),
            count,
        })
        .collect()
}

fn major_entries(list: &[(String, u16)]) -> Vec<MajorEntry<'_>> {
    list.iter()
        .map(|(path, major)| MajorEntry {
            path,
            major: *major,
            java: java_version(*major),
        })
        .collect()
}

fn write_doc(out: &mut impl Write, doc: &impl Serialize) -> io::Result<()> {
    serde_json::to_writer_pretty(&mut *out, doc).map_err(io::Error::from)?;
    out.write_all(b"\n")
}

pub fn write_version(out: &mut impl Write, path: &Path, report: &JarReport) -> io::Result<()> {
    let doc = VersionDoc {
        path: path.display().to_string(),
        requires: report.required_major().map(|major| Requires {
            major,
            java: java_version(major),
        }),
        classes: counts(&report.base),
        multi_release: report.multi_release,
        versioned: report
            .versioned
            .iter()
            .map(|(&release, majors)| Versioned {
                release,
                classes: counts(majors),
            })
            .collect(),
        ignored_versioned: report.ignored_versioned,
        module_info: major_entries(&report.module_info),
        preview: major_entries(&report.preview),
        invalid: report
            .invalid
            .iter()
            .map(|(path, error)| InvalidEntry { path, error })
            .collect(),
        warnings: &report.warnings,
    };
    write_doc(out, &doc)
}

pub fn write_info(out: &mut impl Write, path: &Path, info: &JarInfo) -> io::Result<()> {
    let doc = InfoDoc {
        path: path.display().to_string(),
        manifest: info.manifest.as_ref().map(ManifestView),
        multi_release: info.multi_release,
        entries: info.entries,
        classes: info.classes,
        compressed_size: info.compressed_size,
        uncompressed_size: info.size,
        warnings: &info.warnings,
    };
    write_doc(out, &doc)
}

#[derive(Serialize)]
struct EntriesDoc<'a> {
    path: String,
    entries: &'a [&'a str],
}

#[derive(Serialize)]
struct ClassesDoc<'a> {
    path: String,
    classes: &'a [ClassName],
}

fn class_field<S: Serializer>(
    serializer: S,
    name: &str,
    location: Option<&dyn std::fmt::Display>,
) -> Result<S::Ok, S::Error> {
    struct Loc<'a>(&'a dyn std::fmt::Display);
    impl Serialize for Loc<'_> {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.collect_str(self.0)
        }
    }
    let mut s = serializer.serialize_struct("Class", 2)?;
    s.serialize_field("name", name)?;
    s.serialize_field("location", &location.map(Loc))?;
    s.end()
}

impl Serialize for ClassName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self.release {
            Some(r) => class_field(
                serializer,
                &self.name,
                Some(&format_args!("META-INF/versions/{r}")),
            ),
            None => class_field(serializer, &self.name, None),
        }
    }
}

impl Serialize for ClassLocation {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let location =
            (self.location != Location::Base).then_some(&self.location as &dyn std::fmt::Display);
        class_field(serializer, &self.name, location)
    }
}

#[derive(Serialize)]
struct FindMatch<'a> {
    path: &'a str,
    classes: &'a [ClassLocation],
}

#[derive(Serialize)]
struct FindDoc<'a> {
    query: &'a str,
    pattern: bool,
    matches: Vec<FindMatch<'a>>,
    jars: usize,
    skipped: usize,
    warnings: &'a [String],
}

pub fn write_list(
    out: &mut impl Write,
    path: &Path,
    names: &EntryNames,
    classes_only: bool,
) -> io::Result<()> {
    let path = path.display().to_string();
    if classes_only {
        write_doc(
            out,
            &ClassesDoc {
                path,
                classes: &sorted_classes(names),
            },
        )
    } else {
        write_doc(
            out,
            &EntriesDoc {
                path,
                entries: &sorted_names(names),
            },
        )
    }
}

pub fn write_find(
    out: &mut impl Write,
    query_text: &str,
    query: &Query,
    report: &FindReport,
) -> io::Result<()> {
    let doc = FindDoc {
        query: query_text,
        pattern: query.is_pattern(),
        matches: report
            .matches
            .iter()
            .map(|m| FindMatch {
                path: &m.path,
                classes: &m.classes,
            })
            .collect(),
        jars: report.jars,
        skipped: report.skipped,
        warnings: &report.warnings,
    };
    write_doc(out, &doc)
}

#[derive(Serialize)]
struct ModView<'a> {
    id: Option<&'a str>,
    version: Option<&'a str>,
    minecraft: Option<&'a str>,
    java: Option<&'a str>,
    provides: &'a [String],
}

#[derive(Serialize)]
struct ModJarView<'a> {
    path: String,
    loader: Option<&'static str>,
    metadata: Option<&'static str>,
    loaders: Vec<&'static str>,
    requires: Option<Requires>,
    mods: Vec<ModView<'a>>,
}

#[derive(Serialize)]
struct ModsDoc<'a> {
    path: String,
    loader: Option<&'static str>,
    minecraft: Option<&'a str>,
    java: Option<Requires>,
    jars: Vec<ModJarView<'a>>,
    skipped: usize,
    warnings: &'a [String],
}

fn requires(major: u16) -> Requires {
    Requires {
        major,
        java: java_version(major),
    }
}

pub fn write_mods(out: &mut impl Write, dir: &Path, report: &ModsReport) -> io::Result<()> {
    let doc = ModsDoc {
        path: dir.display().to_string(),
        loader: report.loader.map(|l| l.as_str()),
        minecraft: report.minecraft.as_deref(),
        java: report.java.map(requires),
        jars: report
            .jars
            .iter()
            .map(|j| ModJarView {
                path: j.path.display().to_string(),
                loader: j.loader.map(|l| l.as_str()),
                metadata: j.metadata.map(|m| m.name()),
                loaders: j.loaders.iter().map(|l| l.as_str()).collect(),
                requires: j.required_major.map(requires),
                mods: j
                    .mods
                    .iter()
                    .map(|m| ModView {
                        id: m.id.as_deref(),
                        version: m.version.as_deref(),
                        minecraft: m.minecraft.as_ref().map(|r| r.text.as_str()),
                        java: m.java.as_ref().map(|r| r.text.as_str()),
                        provides: &m.provides,
                    })
                    .collect(),
            })
            .collect(),
        skipped: report.skipped,
        warnings: &report.warnings,
    };
    write_doc(out, &doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse_manifest;

    fn base(items: &[(u16, usize)]) -> BTreeMap<u16, usize> {
        items.iter().copied().collect()
    }

    fn version_json(r: &JarReport) -> String {
        let mut out = Vec::new();
        write_version(&mut out, Path::new("a.jar"), r).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn info_json(i: &JarInfo) -> String {
        let mut out = Vec::new();
        write_info(&mut out, Path::new("a.jar"), i).unwrap();
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn full_version_report() {
        let r = JarReport {
            base: base(&[(52, 120), (61, 3)]),
            multi_release: true,
            versioned: BTreeMap::from([(21, base(&[(65, 4)]))]),
            ignored_versioned: 2,
            preview: vec![("com/example/P.class".into(), 61)],
            module_info: vec![
                ("module-info.class".into(), 53),
                ("META-INF/versions/9/module-info.class".into(), 53),
            ],
            invalid: vec![("com/example/Broken.class".into(), "bad magic".into())],
            warnings: vec!["w \"one\"".into()],
            ..JarReport::default()
        };
        let expected = r#"{
  "path": "a.jar",
  "requires": {
    "major": 61,
    "java": "17"
  },
  "classes": [
    {
      "major": 52,
      "java": "8",
      "count": 120
    },
    {
      "major": 61,
      "java": "17",
      "count": 3
    }
  ],
  "multi_release": true,
  "versioned": [
    {
      "release": 21,
      "classes": [
        {
          "major": 65,
          "java": "21",
          "count": 4
        }
      ]
    }
  ],
  "ignored_versioned": 2,
  "module_info": [
    {
      "path": "module-info.class",
      "major": 53,
      "java": "9"
    },
    {
      "path": "META-INF/versions/9/module-info.class",
      "major": 53,
      "java": "9"
    }
  ],
  "preview": [
    {
      "path": "com/example/P.class",
      "major": 61,
      "java": "17"
    }
  ],
  "invalid": [
    {
      "path": "com/example/Broken.class",
      "error": "bad magic"
    }
  ],
  "warnings": [
    "w \"one\""
  ]
}
"#;
        assert_eq!(version_json(&r), expected);
    }

    #[test]
    fn empty_version_report() {
        let expected = r#"{
  "path": "a.jar",
  "requires": null,
  "classes": [],
  "multi_release": false,
  "versioned": [],
  "ignored_versioned": 0,
  "module_info": [],
  "preview": [],
  "invalid": [],
  "warnings": []
}
"#;
        assert_eq!(version_json(&JarReport::default()), expected);
    }

    #[test]
    fn unknown_major_has_null_java() {
        let r = JarReport {
            base: base(&[(3, 1)]),
            ..JarReport::default()
        };
        let v: serde_json::Value = serde_json::from_str(&version_json(&r)).unwrap();
        assert_eq!(v["requires"]["major"], 3);
        assert!(v["requires"]["java"].is_null());
        assert!(v["classes"][0]["java"].is_null());
    }

    #[test]
    fn info_keeps_manifest_order() {
        let i = JarInfo {
            manifest: Some(parse_manifest(
                b"Manifest-Version: 1.0\nZ-Last: a\nA-First: b\nMulti-Release: true\n",
            )),
            multi_release: true,
            entries: 5,
            classes: 3,
            size: 100,
            compressed_size: 60,
            warnings: vec!["careful".into()],
        };
        let expected = r#"{
  "path": "a.jar",
  "manifest": {
    "Manifest-Version": "1.0",
    "Z-Last": "a",
    "A-First": "b",
    "Multi-Release": "true"
  },
  "multi_release": true,
  "entries": 5,
  "classes": 3,
  "compressed_size": 60,
  "uncompressed_size": 100,
  "warnings": [
    "careful"
  ]
}
"#;
        assert_eq!(info_json(&i), expected);
    }

    #[test]
    fn info_without_manifest() {
        let expected = r#"{
  "path": "a.jar",
  "manifest": null,
  "multi_release": false,
  "entries": 0,
  "classes": 0,
  "compressed_size": 0,
  "uncompressed_size": 0,
  "warnings": []
}
"#;
        assert_eq!(info_json(&JarInfo::default()), expected);
    }

    #[test]
    fn empty_manifest_is_empty_object() {
        let i = JarInfo {
            manifest: Some(Manifest::default()),
            ..JarInfo::default()
        };
        assert!(info_json(&i).contains("\"manifest\": {}"));
    }

    fn names(list: &[&str]) -> EntryNames {
        let mut n = EntryNames::default();
        for x in list {
            n.push(x);
        }
        n
    }

    fn list_json(list: &[&str], classes_only: bool) -> String {
        let mut out = Vec::new();
        write_list(&mut out, Path::new("a.jar"), &names(list), classes_only).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn find_json(q: &str, report: &FindReport) -> String {
        let mut out = Vec::new();
        write_find(&mut out, q, &Query::parse(q).unwrap(), report).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn cl(name: &str, location: Location) -> ClassLocation {
        ClassLocation {
            name: name.into(),
            location,
        }
    }

    #[test]
    fn list_entries_exact() {
        let expected = r#"{
  "path": "a.jar",
  "entries": [
    "a.txt",
    "a.txt",
    "META-INF/",
    "META-INF/MANIFEST.MF"
  ]
}
"#;
        assert_eq!(
            list_json(
                &["a.txt", "META-INF/MANIFEST.MF", "META-INF/", "a.txt"],
                false
            ),
            expected
        );
    }

    #[test]
    fn list_entries_empty() {
        assert_eq!(
            list_json(&[], false),
            "{\n  \"path\": \"a.jar\",\n  \"entries\": []\n}\n"
        );
    }

    #[test]
    fn list_classes_exact() {
        let expected = r#"{
  "path": "a.jar",
  "classes": [
    {
      "name": "com.A",
      "location": null
    },
    {
      "name": "module-info",
      "location": "META-INF/versions/9"
    }
  ]
}
"#;
        let list = [
            "META-INF/versions/9/module-info.class",
            "com/A.class",
            "readme.txt",
            "com/",
        ];
        assert_eq!(list_json(&list, true), expected);
    }

    #[test]
    fn find_exact() {
        let report = FindReport {
            matches: vec![crate::find::JarMatch {
                path: "/m/a.jar".into(),
                classes: vec![cl("org.slf4j.Logger", Location::Base)],
            }],
            warnings: vec!["w".into()],
            jars: 3,
            skipped: 1,
        };
        let expected = r#"{
  "query": "org/slf4j/Logger.class",
  "pattern": false,
  "matches": [
    {
      "path": "/m/a.jar",
      "classes": [
        {
          "name": "org.slf4j.Logger",
          "location": null
        }
      ]
    }
  ],
  "jars": 3,
  "skipped": 1,
  "warnings": [
    "w"
  ]
}
"#;
        assert_eq!(find_json("org/slf4j/Logger.class", &report), expected);
    }

    #[test]
    fn find_pattern_locations_and_nested_path() {
        let report = FindReport {
            matches: vec![crate::find::JarMatch {
                path: "/m/o.jar!/BOOT-INF/lib/i.jar".into(),
                classes: vec![
                    cl("a.B", Location::Base),
                    cl("a.B", Location::Versioned(9)),
                    cl("a.C", Location::BootInf),
                    cl("a.D", Location::WebInf),
                ],
            }],
            jars: 1,
            ..FindReport::default()
        };
        let v: serde_json::Value = serde_json::from_str(&find_json("a.*", &report)).unwrap();
        assert_eq!(v["pattern"], true);
        assert_eq!(v["matches"][0]["path"], "/m/o.jar!/BOOT-INF/lib/i.jar");
        let locs: Vec<serde_json::Value> = v["matches"][0]["classes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["location"].clone())
            .collect();
        assert_eq!(
            serde_json::Value::Array(locs),
            serde_json::json!([
                null,
                "META-INF/versions/9",
                "BOOT-INF/classes",
                "WEB-INF/classes"
            ])
        );
    }

    #[test]
    fn find_no_matches() {
        let expected = "{\n  \"query\": \"a.B\",\n  \"pattern\": false,\n  \"matches\": [],\n  \"jars\": 0,\n  \"skipped\": 0,\n  \"warnings\": []\n}\n";
        assert_eq!(find_json("a.B", &FindReport::default()), expected);
    }
}

#[cfg(test)]
mod mods_tests {
    use super::*;
    use crate::modmeta::{Loader, MetadataFile, ModInfo, Requirement};
    use crate::mods::ReportJar;
    use std::path::PathBuf;

    #[test]
    fn mods_exact() {
        let report = ModsReport {
            loader: Some(Loader::Fabric),
            minecraft: Some("1.21.1".into()),
            java: Some(65),
            jars: vec![
                ReportJar {
                    path: PathBuf::from("mods/a.jar"),
                    loader: Some(Loader::Fabric),
                    metadata: Some(MetadataFile::ALL[0]),
                    loaders: vec![Loader::Fabric],
                    required_major: Some(65),
                    mods: vec![ModInfo {
                        id: Some("a".into()),
                        version: None,
                        minecraft: Some(Requirement {
                            text: "1.21".into(),
                            range: None,
                        }),
                        java: None,
                        provides: vec!["b".into()],
                    }],
                },
                ReportJar {
                    path: PathBuf::from("mods/x.jar"),
                    loader: None,
                    metadata: None,
                    loaders: Vec::new(),
                    required_major: None,
                    mods: Vec::new(),
                },
            ],
            skipped: 1,
            warnings: vec!["w".into()],
        };
        let mut out = Vec::new();
        write_mods(&mut out, Path::new("mods"), &report).expect("write");
        let compact: String = String::from_utf8(out)
            .expect("utf8")
            .lines()
            .map(str::trim)
            .collect::<Vec<_>>()
            .join("");
        assert_eq!(
            compact,
            r#"{"path": "mods","loader": "fabric","minecraft": "1.21.1","java": {"major": 65,"java": "21"},"jars": [{"path": "mods/a.jar","loader": "fabric","metadata": "fabric.mod.json","loaders": ["fabric"],"requires": {"major": 65,"java": "21"},"mods": [{"id": "a","version": null,"minecraft": "1.21","java": null,"provides": ["b"]}]},{"path": "mods/x.jar","loader": null,"metadata": null,"loaders": [],"requires": null,"mods": []}],"skipped": 1,"warnings": ["w"]}"#
        );
    }
}
