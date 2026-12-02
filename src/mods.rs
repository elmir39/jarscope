use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;

use crate::classfile::java_version;
use crate::find::has_jar_extension;
use crate::jar::{NO_CLASSES_NO_MANIFEST, scan_jar_with};
use crate::modmeta::{self, Loader, MetadataFile, ModInfo};
use crate::ranges::{Range, Version};

#[derive(Debug, Clone)]
pub struct Metadata {
    pub file: MetadataFile,
    pub loader: Loader,
    pub mods: Vec<ModInfo>,
    pub parsed: bool,
}

#[derive(Debug, Clone)]
pub struct ModJar {
    pub path: PathBuf,
    pub required_major: Option<u16>,
    pub metadata: Vec<Metadata>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct ModScan {
    pub jars: Vec<ModJar>,
    pub warnings: Vec<String>,
    pub skipped: usize,
}

fn file_loader(file: MetadataFile) -> Loader {
    match file {
        MetadataFile::FabricModJson => Loader::Fabric,
        MetadataFile::QuiltModJson => Loader::Quilt,
        MetadataFile::NeoForgeModsToml => Loader::NeoForge,
        MetadataFile::ModsToml | MetadataFile::McmodInfo => Loader::Forge,
    }
}

// Loaders read only the top level of `mods/`; subfolders hold backups or packwiz indexes.
pub fn mod_jars(dir: &Path) -> Result<(Vec<PathBuf>, Vec<String>)> {
    let context = || format!("cannot read {}", dir.display());
    let meta = fs::metadata(dir).with_context(context)?;
    if meta.is_file() {
        return Ok((vec![dir.to_path_buf()], Vec::new()));
    }
    let mut jars = Vec::new();
    let mut warnings = Vec::new();
    for entry in fs::read_dir(dir).with_context(context)? {
        let entry = match entry {
            Ok(entry) => entry,
            Err(e) => {
                warnings.push(format!("cannot read {}: {e}", dir.display()));
                continue;
            }
        };
        // Hidden files include macOS `._x.jar` resource forks.
        if entry.file_name().as_encoded_bytes().starts_with(b".") {
            continue;
        }
        let path = entry.path();
        if !has_jar_extension(&path) {
            continue;
        }
        let is_file = entry.file_type().is_ok_and(|kind| {
            kind.is_file() || (kind.is_symlink() && fs::metadata(&path).is_ok_and(|m| m.is_file()))
        });
        if is_file {
            jars.push(path);
        }
    }
    jars.sort_by(|a, b| {
        a.as_os_str()
            .as_encoded_bytes()
            .cmp(b.as_os_str().as_encoded_bytes())
    });
    let mods = dir.join("mods");
    if jars.is_empty() && mods.is_dir() {
        warnings.push(format!(
            "no JARs here; mods are usually in {}",
            mods.display()
        ));
    }
    Ok((jars, warnings))
}

pub fn scan_mod_jar(path: &Path) -> Result<ModJar> {
    let names = MetadataFile::ALL.map(MetadataFile::name);
    let (report, contents) = scan_jar_with(path, &names)?;
    let shown = path.display();
    let mut warnings = Vec::new();
    let mut metadata = Vec::new();
    for (file, content) in MetadataFile::ALL.into_iter().zip(contents) {
        let Some(content) = content else { continue };
        let name = file.name();
        let parsed = content
            .map_err(|e| format!("{shown}: cannot read {name}: {e:#}"))
            .and_then(|bytes| {
                modmeta::parse(file, &bytes, report.manifest.as_ref())
                    .map_err(|e| format!("{shown}: cannot parse {name}: {e}"))
            });
        metadata.push(match parsed {
            Ok((loader, mods)) => Metadata {
                file,
                loader,
                mods,
                parsed: true,
            },
            Err(warning) => {
                warnings.push(warning);
                Metadata {
                    file,
                    loader: file_loader(file),
                    mods: Vec::new(),
                    parsed: false,
                }
            }
        });
    }
    // A data-only mod has no classes and often no manifest, and is still a valid mod.
    let jar_warnings = report
        .warnings
        .iter()
        .filter(|w| metadata.is_empty() || w.as_str() != NO_CLASSES_NO_MANIFEST)
        .map(|w| format!("{shown}: {w}"));
    let warnings = warnings.into_iter().chain(jar_warnings).collect();
    Ok(ModJar {
        path: path.to_path_buf(),
        required_major: report.required_major(),
        metadata,
        warnings,
    })
}

pub fn scan_mods(dir: &Path) -> Result<ModScan> {
    let (paths, warnings) = mod_jars(dir)?;
    let single_file = fs::metadata(dir).is_ok_and(|m| m.is_file());
    let results = paths
        .par_iter()
        .map(|path| scan_mod_jar(path))
        .collect::<Vec<_>>();
    let mut scan = ModScan {
        warnings,
        ..ModScan::default()
    };
    for result in results {
        match result {
            Ok(jar) => scan.jars.push(jar),
            Err(err) if single_file => return Err(err),
            Err(err) => {
                scan.skipped += 1;
                scan.warnings.push(format!("{err:#}"));
            }
        }
    }
    Ok(scan)
}

#[derive(Debug, Clone)]
pub struct ReportJar {
    pub path: PathBuf,
    pub loader: Option<Loader>,
    pub metadata: Option<MetadataFile>,
    pub loaders: Vec<Loader>,
    pub required_major: Option<u16>,
    pub mods: Vec<ModInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct ModsReport {
    pub loader: Option<Loader>,
    pub minecraft: Option<String>,
    pub java: Option<u16>,
    pub jars: Vec<ReportJar>,
    pub skipped: usize,
    pub warnings: Vec<String>,
}

impl ModsReport {
    pub fn mod_count(&self) -> usize {
        self.jars.iter().map(|j| j.mods.len()).sum()
    }
}

// Alphabetical, which is also the tie order for the folder loader.
const LOADERS: [Loader; 4] = [
    Loader::Fabric,
    Loader::Forge,
    Loader::NeoForge,
    Loader::Quilt,
];

// Quilt loads Fabric mods.
fn supports(jar: &ModJar, loader: Loader) -> bool {
    jar.metadata.iter().any(|m| {
        m.loader == loader || (loader == Loader::Quilt && m.file == MetadataFile::FabricModJson)
    })
}

fn has(jar: &ModJar, file: MetadataFile, loader: Option<Loader>) -> Option<&Metadata> {
    jar.metadata
        .iter()
        .find(|m| m.file == file && loader.is_none_or(|l| m.loader == l))
}

fn majority(count: usize, known: usize) -> bool {
    known >= 2 && count * 2 > known
}

fn folder_loader(jars: &[ModJar]) -> Option<Loader> {
    let known = jars.iter().filter(|j| !j.metadata.is_empty()).count();
    let mut best: Option<(Loader, usize)> = None;
    for loader in LOADERS {
        let count = jars.iter().filter(|j| supports(j, loader)).count();
        if best.is_none_or(|(_, c)| count > c) {
            best = Some((loader, count));
        }
    }
    best.filter(|&(_, count)| majority(count, known))
        .map(|(loader, _)| loader)
}

// Forge <= 1.12 reads only mcmod.info, and the 1.12.2 JARs that also ship a mods.toml carry a
// stale one for another Minecraft version.
fn is_old_forge(jars: &[ModJar]) -> bool {
    let forge = || jars.iter().filter(|j| supports(j, Loader::Forge));
    let mcmod = forge()
        .filter(|j| has(j, MetadataFile::McmodInfo, None).is_some())
        .count();
    let toml = forge()
        .filter(|j| has(j, MetadataFile::ModsToml, Some(Loader::Forge)).is_some())
        .count();
    mcmod > toml
}

fn shown(jar: &ModJar, folder: Option<Loader>, old_forge: bool) -> Option<&Metadata> {
    use MetadataFile::*;
    let preferred: &[(MetadataFile, Option<Loader>)] = match folder {
        Some(Loader::NeoForge) => &[(NeoForgeModsToml, None), (ModsToml, Some(Loader::NeoForge))],
        Some(Loader::Forge) if old_forge => &[(McmodInfo, None), (ModsToml, Some(Loader::Forge))],
        Some(Loader::Forge) => &[(ModsToml, Some(Loader::Forge)), (McmodInfo, None)],
        Some(Loader::Quilt) => &[(QuiltModJson, None), (FabricModJson, None)],
        Some(Loader::Fabric) => &[(FabricModJson, None)],
        None => &[],
    };
    preferred
        .iter()
        .find_map(|&(file, loader)| has(jar, file, loader))
        .or_else(|| {
            MetadataFile::ALL
                .into_iter()
                .find_map(|file| has(jar, file, None))
        })
}

fn file_name(path: &Path) -> &OsStr {
    path.file_name().unwrap_or(path.as_os_str())
}

fn by_file_name(a: &Path, b: &Path) -> std::cmp::Ordering {
    file_name(a)
        .as_encoded_bytes()
        .cmp(file_name(b).as_encoded_bytes())
        .then_with(|| {
            a.as_os_str()
                .as_encoded_bytes()
                .cmp(b.as_os_str().as_encoded_bytes())
        })
}

fn first_id(jar: &ReportJar) -> Option<&str> {
    jar.mods.iter().find_map(|m| m.id.as_deref())
}

fn known_ranges(jar: &ReportJar) -> impl Iterator<Item = (&str, &Range)> {
    jar.mods.iter().filter_map(|m| {
        let req = m.minecraft.as_ref()?;
        Some((req.text.as_str(), req.range.as_ref()?))
    })
}

fn folder_minecraft(jars: &[ReportJar]) -> Option<Version> {
    let known = jars
        .iter()
        .filter(|j| known_ranges(j).next().is_some())
        .count();
    let mut candidates: Vec<&Version> = jars
        .iter()
        .flat_map(|j| known_ranges(j).flat_map(|(_, r)| r.bounds()))
        .collect();
    candidates.sort();
    candidates.dedup();
    let mut best: Option<(&Version, usize)> = None;
    for v in candidates {
        let count = jars
            .iter()
            .filter(|j| known_ranges(j).any(|(_, r)| r.contains(v)))
            .count();
        // Candidates ascend, so `>=` lets the higher version win a tie.
        if best.is_none_or(|(_, c)| count >= c) {
            best = Some((v, count));
        }
    }
    best.filter(|&(_, count)| majority(count, known))
        .map(|(v, _)| v.clone())
}

fn folder_java(jars: &[ReportJar]) -> Option<u16> {
    let mut counts: BTreeMap<u16, usize> = BTreeMap::new();
    for major in jars.iter().filter_map(|j| j.required_major) {
        *counts.entry(major).or_default() += 1;
    }
    let known = counts.values().sum();
    let mut best: Option<(u16, usize)> = None;
    for (&major, &count) in &counts {
        if best.is_none_or(|(_, c)| count >= c) {
            best = Some((major, count));
        }
    }
    best.filter(|&(_, count)| majority(count, known))
        .map(|(major, _)| major)
}

fn java_text(major: u16) -> String {
    match java_version(major) {
        Some(v) => format!("Java {v}"),
        None => format!("unknown Java (major {major})"),
    }
}

pub fn analyze(scan: ModScan) -> ModsReport {
    let ModScan {
        mut jars,
        warnings: scan_warnings,
        skipped,
    } = scan;
    jars.sort_by(|a, b| by_file_name(&a.path, &b.path));
    let loader = folder_loader(&jars);
    let old_forge = loader == Some(Loader::Forge) && is_old_forge(&jars);

    let mut warnings = scan_warnings;
    let mut loader_warnings = Vec::new();
    let mut rows = Vec::with_capacity(jars.len());
    for jar in jars {
        warnings.extend(jar.warnings.iter().cloned());
        let shown = shown(&jar, loader, old_forge);
        if let Some(folder) = loader
            && !jar.metadata.is_empty()
            && !supports(&jar, folder)
        {
            let name = Path::new(file_name(&jar.path)).display();
            let other = shown.map_or("unknown", |m| m.loader.as_str());
            loader_warnings.push(format!(
                "{name} is a {other} mod, most mods here are {}",
                folder.as_str()
            ));
        }
        let mut loaders: Vec<Loader> = jar.metadata.iter().map(|m| m.loader).collect();
        loaders.sort_by_key(|l| l.as_str());
        loaders.dedup();
        rows.push(ReportJar {
            loader: shown.map(|m| m.loader),
            metadata: shown.map(|m| m.file),
            mods: shown.map(|m| m.mods.clone()).unwrap_or_default(),
            loaders,
            required_major: jar.required_major,
            path: jar.path,
        });
    }

    // Rows are in file-name order here, so every per-JAR list below is too.
    let mut providers: BTreeMap<&str, Vec<&Path>> = BTreeMap::new();
    for row in &rows {
        let ids: BTreeSet<&str> = row
            .mods
            .iter()
            .flat_map(|m| m.id.iter().chain(&m.provides))
            .map(String::as_str)
            .collect();
        for id in ids {
            providers.entry(id).or_default().push(&row.path);
        }
    }
    for (id, paths) in &providers {
        if paths.len() >= 2 {
            let names: Vec<String> = paths
                .iter()
                .map(|p| Path::new(file_name(p)).display().to_string())
                .collect();
            warnings.push(format!(
                "{} jars provide mod id {id:?}: {}",
                paths.len(),
                names.join(", ")
            ));
        }
    }
    warnings.extend(loader_warnings);

    let minecraft = folder_minecraft(&rows);
    if let Some(folder) = &minecraft {
        for row in &rows {
            let mut ranges = known_ranges(row).peekable();
            let Some(&(text, _)) = ranges.peek() else {
                continue;
            };
            if !ranges.any(|(_, r)| r.contains(folder)) {
                let name = Path::new(file_name(&row.path)).display();
                warnings.push(format!(
                    "{name} is for Minecraft {text}, most mods here are for {folder}"
                ));
            }
        }
    }

    let java = folder_java(&rows);
    if let Some(folder) = java {
        for row in &rows {
            if let Some(major) = row.required_major
                && major > folder
            {
                let name = Path::new(file_name(&row.path)).display();
                warnings.push(format!(
                    "{name} needs {}, most mods here need {}",
                    java_text(major),
                    java_text(folder)
                ));
            }
        }
    }

    rows.sort_by(|a, b| match (first_id(a), first_id(b)) {
        (Some(x), Some(y)) => x
            .as_bytes()
            .cmp(y.as_bytes())
            .then_with(|| by_file_name(&a.path, &b.path)),
        (Some(_), None) => std::cmp::Ordering::Less,
        (None, Some(_)) => std::cmp::Ordering::Greater,
        (None, None) => by_file_name(&a.path, &b.path),
    });

    ModsReport {
        loader,
        minecraft: minecraft.map(|v| v.to_string()),
        java,
        jars: rows,
        skipped,
        warnings,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use MetadataFile::*;

    fn meta(file: MetadataFile, text: &str) -> Metadata {
        let (loader, mods) = modmeta::parse(file, text.as_bytes(), None).expect(text);
        Metadata {
            file,
            loader,
            mods,
            parsed: true,
        }
    }

    // `mc` is a JSON value: `"1.21.1"`, `["1.21", "1.21.1"]` or `null`.
    fn fabric(id: &str, mc: &str) -> Metadata {
        meta(
            FabricModJson,
            &format!(r#"{{"id":"{id}","version":"1.0","depends":{{"minecraft":{mc}}}}}"#),
        )
    }

    fn quilt(id: &str) -> Metadata {
        meta(
            QuiltModJson,
            &format!(r#"{{"quilt_loader":{{"id":"{id}","version":"2.0"}}}}"#),
        )
    }

    fn toml(file: MetadataFile, id: &str, range: &str) -> Metadata {
        meta(
            file,
            &format!(
                "[[mods]]\nmodId = \"{id}\"\nversion = \"3.0\"\n\
                 [[dependencies.{id}]]\nmodId = \"minecraft\"\nversionRange = \"{range}\"\n"
            ),
        )
    }

    fn forge(id: &str, range: &str) -> Metadata {
        toml(ModsToml, id, range)
    }

    fn neoforge(id: &str, range: &str) -> Metadata {
        toml(NeoForgeModsToml, id, range)
    }

    fn mcmod(id: &str) -> Metadata {
        meta(
            McmodInfo,
            &format!(r#"[{{"modid":"{id}","version":"4.0","mcversion":"1.12.2"}}]"#),
        )
    }

    fn jar(name: &str, major: Option<u16>, metadata: Vec<Metadata>) -> ModJar {
        ModJar {
            path: Path::new("mods").join(name),
            required_major: major,
            metadata,
            warnings: Vec::new(),
        }
    }

    fn run(jars: Vec<ModJar>) -> ModsReport {
        analyze(ModScan {
            jars,
            ..ModScan::default()
        })
    }

    fn names(report: &ModsReport) -> Vec<String> {
        report
            .jars
            .iter()
            .map(|j| file_name(&j.path).to_string_lossy().into_owned())
            .collect()
    }

    fn ids(report: &ModsReport) -> Vec<String> {
        report
            .jars
            .iter()
            .flat_map(|j| &j.mods)
            .map(|m| m.id.clone().unwrap_or_default())
            .collect()
    }

    fn fabric_jars(n: usize, mc: &str) -> Vec<ModJar> {
        (0..n)
            .map(|i| {
                jar(
                    &format!("f{i:02}.jar"),
                    Some(65),
                    vec![fabric(&format!("f{i:02}"), mc)],
                )
            })
            .collect()
    }

    #[test]
    fn empty_scan() {
        let report = run(Vec::new());
        assert!(report.jars.is_empty() && report.warnings.is_empty());
        assert_eq!(
            (
                report.loader,
                &report.minecraft,
                report.java,
                report.skipped
            ),
            (None, &None, None, 0)
        );
        assert_eq!(report.mod_count(), 0);
    }

    #[test]
    fn one_jar_has_no_folder_values() {
        let report = run(vec![jar(
            "a.jar",
            Some(65),
            vec![fabric("a", r#""1.21.1""#)],
        )]);
        assert_eq!(
            (report.loader, &report.minecraft, report.java),
            (None, &None, None)
        );
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.jars[0].loader, Some(Loader::Fabric));
        assert_eq!(report.jars[0].metadata, Some(FabricModJson));
    }

    #[test]
    fn duplicate_ids() {
        let report = run(vec![
            jar("sodium-0.6.jar", None, vec![fabric("sodium", "null")]),
            jar("sodium-0.5.jar", None, vec![fabric("sodium", "null")]),
            jar("other.jar", None, vec![fabric("other", "null")]),
        ]);
        assert_eq!(
            report.warnings,
            [r#"2 jars provide mod id "sodium": sodium-0.5.jar, sodium-0.6.jar"#]
        );
    }

    #[test]
    fn duplicate_through_provides() {
        let sodium = meta(
            FabricModJson,
            r#"{"id":"sodium","version":"1","provides":["indium"]}"#,
        );
        let report = run(vec![
            jar("sodium.jar", None, vec![sodium]),
            jar("indium.jar", None, vec![fabric("indium", "null")]),
        ]);
        assert_eq!(
            report.warnings,
            [r#"2 jars provide mod id "indium": indium.jar, sodium.jar"#]
        );
    }

    #[test]
    fn same_id_in_one_multi_loader_jar_counts_once() {
        let collective = vec![
            fabric("collective", "null"),
            forge("collective", "[1.21.1]"),
            neoforge("collective", "[1.21.1]"),
        ];
        let report = run(vec![
            jar("collective.jar", None, collective),
            jar("other.jar", None, vec![neoforge("other", "[1.21.1]")]),
        ]);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(
            report.jars[0].loaders,
            [Loader::Fabric, Loader::Forge, Loader::NeoForge]
        );
    }

    #[test]
    fn three_jars_with_one_id() {
        let report = run(vec![
            jar("c.jar", None, vec![fabric("x", "null")]),
            jar("a.jar", None, vec![fabric("x", "null")]),
            jar("b.jar", None, vec![fabric("x", "null")]),
        ]);
        assert_eq!(
            report.warnings,
            [r#"3 jars provide mod id "x": a.jar, b.jar, c.jar"#]
        );
    }

    #[test]
    fn wrong_loader() {
        let mut jars = fabric_jars(3, "null");
        jars.push(jar("z.jar", None, vec![forge("z", "[1.21.1]")]));
        let report = run(jars);
        assert_eq!(report.loader, Some(Loader::Fabric));
        assert_eq!(
            report.warnings,
            ["z.jar is a forge mod, most mods here are fabric"]
        );
    }

    #[test]
    fn no_loader_majority() {
        let mut jars = fabric_jars(2, "null");
        jars.push(jar("y.jar", None, vec![forge("y", "[1.21.1]")]));
        jars.push(jar("z.jar", None, vec![forge("z", "[1.21.1]")]));
        let report = run(jars);
        assert_eq!(report.loader, None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn quilt_folder_with_fabric_mods() {
        let mut jars = fabric_jars(37, "null");
        jars.push(jar("q1.jar", None, vec![quilt("q1")]));
        jars.push(jar("q2.jar", None, vec![quilt("q2")]));
        let report = run(jars);
        assert_eq!(report.loader, Some(Loader::Quilt));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        assert_eq!(report.jars[0].loader, Some(Loader::Fabric));
        assert_eq!(report.jars[0].loaders, [Loader::Fabric]);
        let q1 = report
            .jars
            .iter()
            .find(|j| j.path.ends_with("q1.jar"))
            .unwrap();
        assert_eq!(q1.metadata, Some(QuiltModJson));
    }

    #[test]
    fn only_fabric_is_fabric_not_quilt() {
        let report = run(fabric_jars(2, "null"));
        assert_eq!(report.loader, Some(Loader::Fabric));
    }

    #[test]
    fn multi_loader_jar_shows_folder_loader_file() {
        let both = vec![fabric("fab", r#""1.20.1""#), forge("frg", "[1.20.1]")];
        let report = run(vec![
            jar("a.jar", None, vec![forge("a", "[1.20.1]")]),
            jar("b.jar", None, vec![forge("b", "[1.20.1]")]),
            jar("both.jar", None, both),
        ]);
        assert_eq!(report.loader, Some(Loader::Forge));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let both = report
            .jars
            .iter()
            .find(|j| j.path.ends_with("both.jar"))
            .unwrap();
        assert_eq!(
            (both.loader, both.metadata),
            (Some(Loader::Forge), Some(ModsToml))
        );
        assert_eq!(both.mods[0].id.as_deref(), Some("frg"));
        assert_eq!(both.loaders, [Loader::Fabric, Loader::Forge]);
    }

    #[test]
    fn old_forge_folder_prefers_mcmod_info() {
        let stale = || vec![forge("stale", "[1.15, 1.16)"), mcmod("stale")];
        let mut jars: Vec<ModJar> = (0..3)
            .map(|i| {
                jar(
                    &format!("m{i}.jar"),
                    Some(52),
                    vec![mcmod(&format!("m{i}"))],
                )
            })
            .collect();
        jars.push(jar("stale.jar", Some(52), stale()));
        let report = run(jars);
        assert_eq!(report.loader, Some(Loader::Forge));
        let row = report
            .jars
            .iter()
            .find(|j| j.path.ends_with("stale.jar"))
            .unwrap();
        assert_eq!(row.metadata, Some(McmodInfo));
        assert_eq!((report.minecraft.as_deref(), report.java), (None, Some(52)));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let mut jars: Vec<ModJar> = (0..3)
            .map(|i| {
                jar(
                    &format!("t{i}.jar"),
                    Some(61),
                    vec![forge(&format!("t{i}"), "[1.20.1]")],
                )
            })
            .collect();
        jars.push(jar("stale.jar", Some(61), stale()));
        let report = run(jars);
        let row = report
            .jars
            .iter()
            .find(|j| j.path.ends_with("stale.jar"))
            .unwrap();
        assert_eq!(row.metadata, Some(ModsToml));
        assert_eq!(report.minecraft.as_deref(), Some("1.20.1"));
        assert_eq!(
            report.warnings,
            ["stale.jar is for Minecraft [1.15, 1.16), most mods here are for 1.20.1"]
        );
    }

    #[test]
    fn jar_without_metadata_is_never_warned() {
        let mut jars = fabric_jars(3, r#""1.21.1""#);
        jars.push(jar("lib.jar", Some(65), Vec::new()));
        jars.push(jar("empty.jar", None, Vec::new()));
        let report = run(jars);
        assert_eq!(report.loader, Some(Loader::Fabric));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
        let lib = report
            .jars
            .iter()
            .find(|j| j.path.ends_with("lib.jar"))
            .unwrap();
        assert_eq!((lib.loader, lib.metadata), (None, None));
        assert!(lib.mods.is_empty() && lib.loaders.is_empty());
    }

    #[test]
    fn unparsed_file_keeps_its_loader() {
        let broken = Metadata {
            file: ModsToml,
            loader: Loader::Forge,
            mods: Vec::new(),
            parsed: false,
        };
        let mut jars = fabric_jars(3, "null");
        jars.push(jar("broken.jar", None, vec![broken]));
        let report = run(jars);
        let row = report.jars.last().unwrap();
        assert_eq!(
            (row.loader, row.metadata),
            (Some(Loader::Forge), Some(ModsToml))
        );
        assert_eq!(
            report.warnings,
            ["broken.jar is a forge mod, most mods here are fabric"]
        );
        assert_eq!(report.mod_count(), 3);
    }

    fn minecraft_warnings(report: &ModsReport) -> Vec<&str> {
        let warnings = report.warnings.iter().map(String::as_str);
        warnings.filter(|w| w.contains("Minecraft")).collect()
    }

    #[test]
    fn wrong_minecraft_version() {
        let report = run(vec![
            jar("a.jar", None, vec![forge("a", "[1.21.1]")]),
            jar("b.jar", None, vec![forge("b", "1.21.1")]),
            jar("c.jar", None, vec![fabric("c", r#"">=1.21""#)]),
            jar("d.jar", None, vec![forge("d", "[1.21,1.21.1]")]),
            jar("e.jar", None, vec![forge("e", "[1.20.1]")]),
            jar("neo.jar", None, vec![neoforge("neo", "[1.21, 1.21.1)")]),
        ]);
        assert_eq!(report.minecraft.as_deref(), Some("1.21.1"));
        assert_eq!(
            minecraft_warnings(&report),
            ["e.jar is for Minecraft [1.20.1], most mods here are for 1.21.1"]
        );
    }

    #[test]
    fn unknown_ranges_never_vote_or_warn() {
        let mut jars = vec![
            jar("a.jar", None, vec![forge("a", "[1.20.1]")]),
            jar("b.jar", None, vec![forge("b", "[1.20.1]")]),
            jar("c.jar", None, vec![fabric("c", r#""${mcversion}""#)]),
            jar("d.jar", None, vec![mcmod("d")]),
            jar("e.jar", None, vec![fabric("e", r#""24w14a""#)]),
        ];
        let report = run(jars.clone());
        assert_eq!(report.minecraft.as_deref(), Some("1.20.1"));
        assert!(
            minecraft_warnings(&report).is_empty(),
            "{:?}",
            report.warnings
        );

        jars.remove(0);
        let report = run(jars);
        assert_eq!(report.minecraft, None);
        assert!(
            minecraft_warnings(&report).is_empty(),
            "{:?}",
            report.warnings
        );
    }

    #[test]
    fn a_jar_votes_once() {
        let two_mods = "[[mods]]\nmodId = \"x\"\n[[mods]]\nmodId = \"y\"\n\
            [[dependencies.x]]\nmodId = \"minecraft\"\nversionRange = \"[1.21.1]\"\n\
            [[dependencies.y]]\nmodId = \"minecraft\"\nversionRange = \"[1.21.1]\"\n";
        let report = run(vec![
            jar("a.jar", None, vec![meta(ModsToml, two_mods)]),
            jar("b.jar", None, vec![forge("b", "[1.20.1]")]),
            jar("c.jar", None, vec![forge("c", "[1.20.1]")]),
        ]);
        assert_eq!(report.minecraft.as_deref(), Some("1.20.1"));
        assert_eq!(
            minecraft_warnings(&report),
            ["a.jar is for Minecraft [1.21.1], most mods here are for 1.20.1"]
        );

        let report = run(vec![
            jar("a.jar", None, vec![fabric("a", r#"["1.21", "1.21.1"]"#)]),
            jar("b.jar", None, vec![fabric("b", r#""1.20.1""#)]),
            jar("c.jar", None, vec![fabric("c", r#""1.20.1""#)]),
        ]);
        assert_eq!(report.minecraft.as_deref(), Some("1.20.1"));
        assert_eq!(
            minecraft_warnings(&report),
            ["a.jar is for Minecraft 1.21 || 1.21.1, most mods here are for 1.20.1"]
        );
    }

    #[test]
    fn minecraft_tie_goes_to_higher_version() {
        let report = run(vec![
            jar("a.jar", None, vec![forge("a", "[1.21,1.21.1]")]),
            jar("b.jar", None, vec![forge("b", "[1.21,1.21.1]")]),
        ]);
        assert_eq!(report.minecraft.as_deref(), Some("1.21.1"));

        let report = run(vec![
            jar("a.jar", None, vec![forge("a", "[1.20.1]")]),
            jar("b.jar", None, vec![forge("b", "[1.21.1]")]),
            jar("c.jar", None, vec![forge("c", "[1.20.1,1.21.1]")]),
        ]);
        assert_eq!(report.minecraft.as_deref(), Some("1.21.1"));
        assert_eq!(
            minecraft_warnings(&report),
            ["a.jar is for Minecraft [1.20.1], most mods here are for 1.21.1"]
        );

        let report = run(vec![
            jar("a.jar", None, vec![forge("a", "[1.20.1]")]),
            jar("b.jar", None, vec![forge("b", "[1.21.1]")]),
        ]);
        assert_eq!(report.minecraft, None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    fn java_jars(majors: &[Option<u16>]) -> Vec<ModJar> {
        majors
            .iter()
            .enumerate()
            .map(|(i, &m)| jar(&format!("j{i:02}.jar"), m, Vec::new()))
            .collect()
    }

    #[test]
    fn newer_java() {
        let mut majors = vec![Some(61); 37];
        majors.push(Some(65));
        majors.push(Some(52));
        majors.push(None);
        let report = run(java_jars(&majors));
        assert_eq!(report.java, Some(61));
        assert_eq!(
            report.warnings,
            ["j37.jar needs Java 21, most mods here need Java 17"]
        );
    }

    #[test]
    fn java_without_majority() {
        let report = run(java_jars(&[Some(61), Some(61), Some(65), Some(65), None]));
        assert_eq!(report.java, None);
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);

        let report = run(java_jars(&[Some(65), None, None]));
        assert_eq!(report.java, None);
    }

    #[test]
    fn declared_java_is_not_checked() {
        let declared = meta(
            FabricModJson,
            r#"{"id":"vein","depends":{"java":">=17","minecraft":"1.21.1"}}"#,
        );
        let mut jars = fabric_jars(3, r#""1.21.1""#);
        jars.push(jar("vein.jar", Some(65), vec![declared]));
        let report = run(jars);
        assert_eq!(report.java, Some(65));
        assert!(report.warnings.is_empty(), "{:?}", report.warnings);
    }

    #[test]
    fn row_order() {
        let report = run(vec![
            jar("zz.jar", None, vec![fabric("alpha", "null")]),
            jar("b.jar", None, Vec::new()),
            jar("a.jar", None, Vec::new()),
            jar("aa.jar", None, vec![fabric("beta", "null")]),
            jar("ab.jar", None, vec![fabric("alpha", "null")]),
            jar("B.jar", None, vec![fabric("Zeta", "null")]),
        ]);
        assert_eq!(
            names(&report),
            ["B.jar", "ab.jar", "zz.jar", "aa.jar", "a.jar", "b.jar"]
        );
        assert_eq!(ids(&report), ["Zeta", "alpha", "alpha", "beta"]);
    }

    #[test]
    fn rows_follow_the_shown_file() {
        let voicechat = "[[mods]]\nmodId = \"voicechat\"\n[[mods]]\nmodId = \"api\"\n";
        let report = run(vec![jar("v.jar", None, vec![meta(ModsToml, voicechat)])]);
        assert_eq!(ids(&report), ["voicechat", "api"]);
        assert_eq!(report.mod_count(), 2);
    }

    #[test]
    fn warning_order() {
        let mut a = jar("a.jar", Some(69), vec![forge("dup", "[1.20.1]")]);
        a.warnings
            .push("mods/a.jar: cannot parse mcmod.info: oops".to_string());
        let mut b = jar("b.jar", Some(65), vec![fabric("dup", r#""1.21.1""#)]);
        b.warnings.push("mods/b.jar: 1 invalid class".to_string());
        let mut jars = fabric_jars(3, r#""1.21.1""#);
        jars.insert(0, b);
        jars.push(a);
        jars.push(jar("c.jar", Some(52), vec![fabric("c", r#""1.21.1""#)]));
        let report = analyze(ModScan {
            jars,
            warnings: vec!["mods/bad.jar: not a ZIP".to_string()],
            skipped: 1,
        });
        assert_eq!(report.skipped, 1);
        assert_eq!(
            report.warnings,
            [
                "mods/bad.jar: not a ZIP",
                "mods/a.jar: cannot parse mcmod.info: oops",
                "mods/b.jar: 1 invalid class",
                r#"2 jars provide mod id "dup": a.jar, b.jar"#,
                "a.jar is a forge mod, most mods here are fabric",
                "a.jar is for Minecraft [1.20.1], most mods here are for 1.21.1",
                "a.jar needs Java 25, most mods here need Java 21",
            ]
        );
    }
}
