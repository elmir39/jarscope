use std::collections::BTreeMap;
use std::io::{self, Write};
use std::path::Path;

use serde::Serialize;
use serde::ser::Serializer;

use crate::classfile::java_version;
use crate::jar::{JarInfo, JarReport};
use crate::manifest::Manifest;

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
}
