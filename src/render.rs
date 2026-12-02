use std::io::{self, Write};
use std::time::Duration;

use crate::classfile::java_version;
use crate::find::{FindReport, Location, Query};
use crate::jar::{EntryNames, JarInfo, JarReport};
use crate::mods::ModsReport;
use crate::names::{ClassName, class_name, sort_classes, sort_for_list};

const MAX_LISTED: usize = 10;

fn label(major: u16) -> String {
    match java_version(major) {
        Some(v) => format!("Java {v}"),
        None => format!("unknown (major {major})"),
    }
}

fn plural(n: usize, noun: &str) -> String {
    if n == 1 {
        format!("{n} {noun}")
    } else {
        format!("{n} {noun}es")
    }
}

fn push_list(out: &mut String, lines: &[String]) {
    for line in lines.iter().take(MAX_LISTED) {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    if lines.len() > MAX_LISTED {
        out.push_str(&format!("  … and {} more\n", lines.len() - MAX_LISTED));
    }
}

pub fn render_version(report: &JarReport) -> String {
    let mut sections: Vec<String> = Vec::new();

    sections.push(match report.required_major() {
        Some(m) => match java_version(m) {
            Some(v) => format!("Requires: Java {v} (major {m})\n"),
            None => format!("Requires: unknown (major {m})\n"),
        },
        None => "Requires: unknown (no class files found)\n".to_string(),
    });

    if !report.base.is_empty() {
        let rows: Vec<(String, String)> = report
            .base
            .iter()
            .map(|(&m, &n)| (label(m), n.to_string()))
            .collect();
        let lw = rows.iter().map(|r| r.0.chars().count()).max().unwrap_or(0);
        let cw = rows.iter().map(|r| r.1.len()).max().unwrap_or(0);
        let mut s = String::from("Classes by Java version:\n");
        for (l, c) in &rows {
            let pad = lw - l.chars().count();
            s.push_str(&format!("  {l}{} {c:>cw$}\n", " ".repeat(pad + 1)));
        }
        sections.push(s);
    }

    if !report.versioned.is_empty() {
        let mut s = String::from("Multi-release (Multi-Release: true):\n");
        for (release, majors) in &report.versioned {
            let total: usize = majors.values().sum();
            let top = majors.keys().next_back().copied().unwrap_or(0);
            s.push_str(&format!(
                "  META-INF/versions/{release}/   {} ({})\n",
                plural(total, "class"),
                label(top)
            ));
        }
        sections.push(s);
    }

    if !report.module_info.is_empty() {
        let mut s = String::new();
        for (name, major) in &report.module_info {
            if name == "module-info.class" {
                s.push_str(&format!("module-info.class: {}\n", label(*major)));
            } else {
                s.push_str(&format!("module-info.class: {} ({name})\n", label(*major)));
            }
        }
        sections.push(s);
    }

    if let Some(&(_, first)) = report.preview.first() {
        let n = report.preview.len();
        let uniform = report.preview.iter().all(|p| p.1 == first);
        let mut s = if uniform {
            format!(
                "Preview classes: {n} — need exactly {} with --enable-preview\n",
                label(first)
            )
        } else {
            format!(
                "Preview classes: {n} — need exactly the Java version shown, with --enable-preview\n"
            )
        };
        let lines: Vec<String> = report
            .preview
            .iter()
            .map(|(name, m)| {
                if uniform {
                    name.clone()
                } else {
                    format!("{name} ({})", label(*m))
                }
            })
            .collect();
        push_list(&mut s, &lines);
        sections.push(s);
    }

    if report.ignored_versioned > 0 {
        sections.push(format!(
            "Ignored: {} under META-INF/versions/ (Multi-Release not set in manifest)\n",
            plural(report.ignored_versioned, "class")
        ));
    }

    if !report.invalid.is_empty() {
        let mut s = format!("Invalid class files: {}\n", report.invalid.len());
        let lines: Vec<String> = report
            .invalid
            .iter()
            .map(|(n, r)| format!("{n}: {r}"))
            .collect();
        push_list(&mut s, &lines);
        sections.push(s);
    }

    sections.join("\n")
}

pub(crate) fn sorted_names(names: &EntryNames) -> Vec<&str> {
    let mut names: Vec<&str> = names.iter().collect();
    sort_for_list(&mut names);
    names
}

pub(crate) fn sorted_classes(names: &EntryNames) -> Vec<ClassName> {
    let mut classes: Vec<_> = names.iter().filter_map(class_name).collect();
    sort_classes(&mut classes);
    classes
}

pub fn render_list(out: &mut impl Write, names: &EntryNames, classes_only: bool) -> io::Result<()> {
    if classes_only {
        for c in &sorted_classes(names) {
            match c.release {
                Some(r) => writeln!(out, "{} (META-INF/versions/{r})", c.name)?,
                None => writeln!(out, "{}", c.name)?,
            }
        }
    } else {
        for n in sorted_names(names) {
            out.write_all(n.as_bytes())?;
            out.write_all(b"\n")?;
        }
    }
    Ok(())
}

pub fn thousands(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

pub fn human_size(n: u64) -> String {
    if n < 1000 {
        return if n == 1 {
            "1 byte".to_string()
        } else {
            format!("{n} bytes")
        };
    }
    const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];
    let mut value = n as f64 / 1000.0;
    let mut unit = 0;
    // Rounding first keeps 999,999 at "1.0 MB" instead of "1000.0 KB".
    while (value * 10.0).round() / 10.0 >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

fn size_line(n: u64) -> String {
    if n < 1000 {
        human_size(n)
    } else {
        format!("{} ({} bytes)", human_size(n), thousands(n))
    }
}

pub fn render_info(info: &JarInfo) -> String {
    let mut rows: Vec<(&str, String)> = Vec::new();
    match &info.manifest {
        None => rows.push(("Manifest", "none".to_string())),
        Some(m) => {
            for name in ["Main-Class", "Created-By", "Build-Jdk", "Build-Jdk-Spec"] {
                if let Some(v) = m.get(name) {
                    rows.push((name, v.to_string()));
                }
            }
            rows.push(("Multi-Release", info.multi_release.to_string()));
            if let Some(v) = m.get("Automatic-Module-Name") {
                rows.push(("Automatic-Module-Name", v.to_string()));
            }
        }
    }
    let noun = if info.classes == 1 {
        "class"
    } else {
        "classes"
    };
    rows.push((
        "Entries",
        format!(
            "{} ({} {noun})",
            thousands(info.entries),
            thousands(info.classes)
        ),
    ));
    rows.push(("Compressed", size_line(info.compressed_size)));
    rows.push(("Uncompressed", size_line(info.size)));

    let width = rows.iter().map(|(l, _)| l.len()).max().unwrap_or(0) + 3;
    let mut out = String::new();
    for (l, v) in &rows {
        out.push_str(&format!("{:<width$}{v}\n", format!("{l}:")));
    }
    out
}

pub fn render_find(report: &FindReport, query: &Query) -> String {
    let mut out = String::new();
    for m in &report.matches {
        out.push_str(&m.path);
        out.push('\n');
        if query.is_pattern() {
            for c in &m.classes {
                out.push_str("  ");
                out.push_str(&c.name);
                if c.location != Location::Base {
                    out.push_str(&format!(" ({})", c.location));
                }
                out.push('\n');
            }
        }
    }
    out
}

pub fn render_find_summary(report: &FindReport, elapsed: Duration) -> String {
    let mut out = format!(
        "{} in {}",
        count(report.matches.len(), "match", "matches"),
        count(report.jars, "jar", "jars")
    );
    if report.skipped > 0 {
        out.push_str(&format!(", {} skipped", thousands(report.skipped as u64)));
    }
    out.push_str(&format!(" ({:.2} s)\n", elapsed.as_secs_f64()));
    out
}

fn cell(s: &str) -> String {
    s.chars()
        .map(|c| if c.is_control() { '?' } else { c })
        .collect()
}

fn or_dash(s: Option<&str>) -> String {
    s.map_or_else(|| "-".to_string(), cell)
}

pub fn render_mods(report: &ModsReport, full_path: bool) -> String {
    let mut rows: Vec<[String; 6]> = Vec::new();
    for jar in &report.jars {
        let loader = jar.loader.map(|l| l.as_str());
        let file = if full_path {
            jar.path.display().to_string()
        } else {
            jar.path
                .file_name()
                .unwrap_or(jar.path.as_os_str())
                .to_string_lossy()
                .into_owned()
        };
        let file = cell(&file);
        let scanned = jar
            .required_major
            .map(|m| java_version(m).unwrap_or_else(|| m.to_string()));
        let mut push =
            |id: Option<&str>, version: Option<&str>, mc: Option<&str>, declared: Option<&str>| {
                let java = scanned.as_deref().or(declared);
                rows.push([
                    or_dash(loader),
                    or_dash(id),
                    or_dash(version),
                    or_dash(mc),
                    or_dash(java),
                    file.clone(),
                ]);
            };
        if jar.mods.is_empty() {
            push(None, None, None, None);
        }
        for m in &jar.mods {
            push(
                m.id.as_deref(),
                m.version.as_deref(),
                m.minecraft.as_ref().map(|r| r.text.as_str()),
                m.java.as_ref().map(|r| r.text.as_str()),
            );
        }
    }
    if rows.is_empty() {
        return String::new();
    }
    let header = ["LOADER", "MOD ID", "VERSION", "MINECRAFT", "JAVA", "FILE"].map(String::from);
    rows.insert(0, header);
    let mut widths = [0usize; 5];
    for row in &rows {
        for (w, c) in widths.iter_mut().zip(row) {
            *w = (*w).max(c.chars().count());
        }
    }
    let mut out = String::new();
    for row in &rows {
        for (c, w) in row.iter().zip(widths) {
            out.push_str(c);
            out.extend(std::iter::repeat_n(' ', w - c.chars().count() + 2));
        }
        out.push_str(&row[5]);
        out.push('\n');
    }
    out
}

pub fn render_mods_summary(report: &ModsReport, elapsed: Duration) -> String {
    let mut out = format!(
        "{} in {}",
        count(report.mod_count(), "mod", "mods"),
        count(report.jars.len() + report.skipped, "jar", "jars")
    );
    if report.skipped > 0 {
        out.push_str(&format!(", {} skipped", thousands(report.skipped as u64)));
    }
    let mut parts = Vec::new();
    if let Some(l) = report.loader {
        parts.push(l.as_str().to_string());
    }
    if let Some(v) = &report.minecraft {
        parts.push(format!("Minecraft {}", cell(v)));
    }
    if let Some(m) = report.java {
        parts.push(format!(
            "Java {}",
            java_version(m).unwrap_or_else(|| m.to_string())
        ));
    }
    if !parts.is_empty() {
        out.push_str(": ");
        out.push_str(&parts.join(", "));
    }
    out.push_str(&format!(" ({:.2} s)\n", elapsed.as_secs_f64()));
    out
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        thousands(n as u64),
        if n == 1 { one } else { many }
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;

    fn base(pairs: &[(u16, usize)]) -> BTreeMap<u16, usize> {
        pairs.iter().copied().collect()
    }

    #[test]
    fn simple_report() {
        let r = JarReport {
            base: base(&[(52, 1961)]),
            module_info: vec![("META-INF/versions/9/module-info.class".into(), 53)],
            ..JarReport::default()
        };
        assert_eq!(
            render_version(&r),
            "Requires: Java 8 (major 52)\n\nClasses by Java version:\n  Java 8  1961\n\nmodule-info.class: Java 9 (META-INF/versions/9/module-info.class)\n"
        );
    }

    #[test]
    fn full_report() {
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
            ..JarReport::default()
        };
        let expected = "\
Requires: Java 17 (major 61)

Classes by Java version:
  Java 8   120
  Java 17    3

Multi-release (Multi-Release: true):
  META-INF/versions/21/   4 classes (Java 21)

module-info.class: Java 9
module-info.class: Java 9 (META-INF/versions/9/module-info.class)

Preview classes: 1 — need exactly Java 17 with --enable-preview
  com/example/P.class

Ignored: 2 classes under META-INF/versions/ (Multi-Release not set in manifest)

Invalid class files: 1
  com/example/Broken.class: bad magic
";
        assert_eq!(render_version(&r), expected);
    }

    #[test]
    fn no_classes() {
        assert_eq!(
            render_version(&JarReport::default()),
            "Requires: unknown (no class files found)\n"
        );
    }

    #[test]
    fn unknown_major() {
        let r = JarReport {
            base: base(&[(3, 2)]),
            ..JarReport::default()
        };
        assert_eq!(
            render_version(&r),
            "Requires: unknown (major 3)\n\nClasses by Java version:\n  unknown (major 3)  2\n"
        );
    }

    #[test]
    fn singular_and_plural() {
        let mut r = JarReport {
            base: base(&[(52, 1)]),
            versioned: BTreeMap::from([(11, base(&[(55, 1)]))]),
            ignored_versioned: 1,
            ..JarReport::default()
        };
        let out = render_version(&r);
        assert!(out.contains("META-INF/versions/11/   1 class (Java 11)\n"));
        assert!(out.contains("Ignored: 1 class under"));
        r.ignored_versioned = 3;
        assert!(render_version(&r).contains("Ignored: 3 classes under"));
    }

    #[test]
    fn invalid_truncated_after_ten() {
        let r = JarReport {
            invalid: (0..13)
                .map(|i| (format!("C{i}.class"), "bad".into()))
                .collect(),
            ..JarReport::default()
        };
        let out = render_version(&r);
        assert!(out.contains("Invalid class files: 13\n"));
        assert!(out.contains("  C9.class: bad\n"));
        assert!(!out.contains("C10.class"));
        assert!(out.ends_with("  … and 3 more\n"));
    }

    #[test]
    fn mixed_preview_majors() {
        let r = JarReport {
            preview: vec![("A.class".into(), 61), ("B.class".into(), 65)],
            ..JarReport::default()
        };
        let out = render_version(&r);
        assert!(out.contains(
            "Preview classes: 2 — need exactly the Java version shown, with --enable-preview\n  A.class (Java 17)\n  B.class (Java 21)\n"
        ));
    }

    fn list(names: &EntryNames, classes_only: bool) -> String {
        let mut out = Vec::new();
        render_list(&mut out, names, classes_only).unwrap();
        String::from_utf8(out).unwrap()
    }

    fn entries(names: &[&str]) -> EntryNames {
        let mut out = EntryNames::default();
        for n in names {
            out.push(n);
        }
        out
    }

    #[test]
    fn list_all_in_list_order() {
        let r = entries(&[
            "com/foo/bar/X.class",
            "com/foo/baz.txt",
            "com/foo/",
            "A.txt",
        ]);
        assert_eq!(
            list(&r, false),
            "A.txt\ncom/foo/\ncom/foo/baz.txt\ncom/foo/bar/X.class\n"
        );
    }

    #[test]
    fn list_classes_only_with_release_suffix() {
        let r = entries(&[
            "META-INF/versions/17/com/foo/Bar.class",
            "README.md",
            "com/foo/",
            "com/foo/Bar.class",
            "META-INF/versions/9/module-info.class",
        ]);
        assert_eq!(
            list(&r, true),
            "com.foo.Bar\nmodule-info (META-INF/versions/9)\ncom.foo.Bar (META-INF/versions/17)\n"
        );
    }

    #[test]
    fn list_empty() {
        let r = EntryNames::default();
        assert_eq!(list(&r, false), "");
        assert_eq!(list(&r, true), "");
    }

    #[test]
    fn thousands_separators() {
        assert_eq!(thousands(0), "0");
        assert_eq!(thousands(999), "999");
        assert_eq!(thousands(1000), "1,000");
        assert_eq!(thousands(2_610_717), "2,610,717");
        assert_eq!(thousands(u64::MAX), "18,446,744,073,709,551,615");
    }

    #[test]
    fn human_sizes() {
        assert_eq!(human_size(0), "0 bytes");
        assert_eq!(human_size(1), "1 byte");
        assert_eq!(human_size(999), "999 bytes");
        assert_eq!(human_size(1000), "1.0 KB");
        assert_eq!(human_size(1293), "1.3 KB");
        assert_eq!(human_size(999_999), "1.0 MB");
        assert_eq!(human_size(2_610_717), "2.6 MB");
        assert_eq!(human_size(u64::MAX), "18.4 EB");
    }

    fn with_manifest(attrs: &[(&str, &str)]) -> JarInfo {
        let mut text = String::from("Manifest-Version: 1.0\r\n");
        for (k, v) in attrs {
            text.push_str(&format!("{k}: {v}\r\n"));
        }
        let m = crate::manifest::parse_manifest(text.as_bytes());
        JarInfo {
            multi_release: m.is_multi_release(),
            manifest: Some(m),
            ..JarInfo::default()
        }
    }

    #[test]
    fn info_full_manifest() {
        let mut r = with_manifest(&[
            ("Automatic-Module-Name", "com.example"),
            ("Build-Jdk-Spec", "21"),
            ("Created-By", "Maven"),
            ("Main-Class", "com.example.Main"),
            ("Build-Jdk", "21.0.5"),
        ]);
        r.entries = 2;
        r.classes = 1;
        r.size = 2_005;
        r.compressed_size = 1_001;
        assert_eq!(
            render_info(&r),
            "\
Main-Class:             com.example.Main
Created-By:             Maven
Build-Jdk:              21.0.5
Build-Jdk-Spec:         21
Multi-Release:          false
Automatic-Module-Name:  com.example
Entries:                2 (1 class)
Compressed:             1.0 KB (1,001 bytes)
Uncompressed:           2.0 KB (2,005 bytes)
"
        );
    }

    #[test]
    fn info_no_manifest() {
        assert_eq!(
            render_info(&JarInfo::default()),
            "Manifest:      none\nEntries:       0 (0 classes)\nCompressed:    0 bytes\nUncompressed:  0 bytes\n"
        );
    }

    #[test]
    fn info_only_manifest_version() {
        let r = with_manifest(&[]);
        assert_eq!(
            render_info(&r),
            "Multi-Release:  false\nEntries:        0 (0 classes)\nCompressed:     0 bytes\nUncompressed:   0 bytes\n"
        );
    }

    #[test]
    fn info_trailing_space_multi_release_is_false() {
        let r = with_manifest(&[("Multi-Release", "true ")]);
        assert!(render_info(&r).starts_with("Multi-Release:  false\n"));
    }

    fn jm(path: &str, classes: &[(&str, Location)]) -> crate::find::JarMatch {
        crate::find::JarMatch {
            path: path.to_string(),
            classes: classes
                .iter()
                .map(|(n, l)| crate::find::ClassLocation {
                    name: n.to_string(),
                    location: *l,
                })
                .collect(),
        }
    }

    fn report(matches: Vec<crate::find::JarMatch>, jars: usize, skipped: usize) -> FindReport {
        FindReport {
            matches,
            jars,
            skipped,
            ..FindReport::default()
        }
    }

    #[test]
    fn find_exact_prints_paths_only() {
        let q = Query::parse("com.foo.Bar").expect("query");
        let r = report(
            vec![
                jm("a.jar", &[("com.foo.Bar", Location::Base)]),
                jm("b.jar", &[]),
            ],
            2,
            0,
        );
        assert_eq!(render_find(&r, &q), "a.jar\nb.jar\n");
    }

    #[test]
    fn find_pattern_lists_classes_with_locations() {
        let q = Query::parse("com.foo.*Service").expect("query");
        let r = report(
            vec![jm(
                "a.jar!/META-INF/jars/in.jar",
                &[
                    ("com.foo.UserService", Location::Base),
                    ("com.foo.UserService", Location::Versioned(17)),
                    ("com.foo.WebService", Location::BootInf),
                ],
            )],
            1,
            0,
        );
        assert_eq!(
            render_find(&r, &q),
            "a.jar!/META-INF/jars/in.jar\n  com.foo.UserService\n  com.foo.UserService (META-INF/versions/17)\n  com.foo.WebService (BOOT-INF/classes)\n"
        );
    }

    #[test]
    fn find_no_matches_is_empty() {
        let q = Query::parse("*.X").expect("query");
        assert_eq!(render_find(&report(vec![], 3, 0), &q), "");
    }

    #[test]
    fn find_summary_forms() {
        let ms = |s: f64| Duration::from_secs_f64(s);
        let one = report(vec![jm("a.jar", &[])], 1, 0);
        assert_eq!(
            render_find_summary(&one, ms(0.0)),
            "1 match in 1 jar (0.00 s)\n"
        );
        let many = report(vec![jm("a", &[]), jm("b", &[])], 1200, 0);
        assert_eq!(
            render_find_summary(&many, ms(0.123)),
            "2 matches in 1,200 jars (0.12 s)\n"
        );
        let none = report(vec![], 800, 2);
        assert_eq!(
            render_find_summary(&none, ms(4.7)),
            "0 matches in 800 jars, 2 skipped (4.70 s)\n"
        );
    }
}

#[cfg(test)]
mod mods_tests {
    use super::*;
    use crate::modmeta::{Loader, MetadataFile, ModInfo, Requirement};
    use crate::mods::ReportJar;
    use std::path::PathBuf;

    fn req(text: &str) -> Option<Requirement> {
        Some(Requirement {
            text: text.into(),
            range: None,
        })
    }

    fn modinfo(id: &str, version: &str, mc: Option<&str>, java: Option<&str>) -> ModInfo {
        ModInfo {
            id: Some(id.into()),
            version: Some(version.into()),
            minecraft: mc.and_then(req),
            java: java.and_then(req),
            provides: Vec::new(),
        }
    }

    fn jar(path: &str, major: Option<u16>, mods: Vec<ModInfo>) -> ReportJar {
        ReportJar {
            path: PathBuf::from(path),
            loader: Some(Loader::Fabric),
            metadata: Some(MetadataFile::ALL[0]),
            loaders: vec![Loader::Fabric],
            required_major: major,
            mods,
        }
    }

    fn sample() -> ModsReport {
        let bare = ReportJar {
            path: PathBuf::from("mods/plain.jar"),
            loader: None,
            metadata: None,
            loaders: Vec::new(),
            required_major: None,
            mods: Vec::new(),
        };
        ModsReport {
            jars: vec![
                jar(
                    "mods/a.jar",
                    Some(65),
                    vec![modinfo("a", "1\u{1b}[0m", Some("1.21 || 1.21.1"), None)],
                ),
                jar(
                    "mods/api.jar",
                    None,
                    vec![modinfo("longer-id", "2", None, Some(">=21"))],
                ),
                bare,
            ],
            ..ModsReport::default()
        }
    }

    #[test]
    fn table_exact() {
        let expected = "\
LOADER  MOD ID     VERSION  MINECRAFT       JAVA  FILE
fabric  a          1?[0m    1.21 || 1.21.1  21    a.jar
fabric  longer-id  2        -               >=21  api.jar
-       -          -        -               -     plain.jar
";
        assert_eq!(render_mods(&sample(), false), expected);
        assert!(render_mods(&sample(), true).contains("mods/plain.jar\n"));
        assert!(render_mods(&ModsReport::default(), false).is_empty());
    }

    #[test]
    fn summaries() {
        let t = Duration::from_millis(12);
        let mut r = sample();
        assert_eq!(render_mods_summary(&r, t), "2 mods in 3 jars (0.01 s)\n");
        r.loader = Some(Loader::NeoForge);
        r.minecraft = Some("1.21.1".into());
        r.java = Some(65);
        r.skipped = 2;
        assert_eq!(
            render_mods_summary(&r, t),
            "2 mods in 5 jars, 2 skipped: neoforge, Minecraft 1.21.1, Java 21 (0.01 s)\n"
        );
        r.loader = None;
        r.minecraft = None;
        r.jars.truncate(1);
        r.skipped = 0;
        assert_eq!(
            render_mods_summary(&r, t),
            "1 mod in 1 jar: Java 21 (0.01 s)\n"
        );
    }
}
