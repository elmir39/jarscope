use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result};
use rayon::prelude::*;

use crate::find::has_jar_extension;
use crate::jar::{NO_CLASSES_NO_MANIFEST, scan_jar_with};
use crate::modmeta::{self, Loader, MetadataFile, ModInfo};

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
    let warnings = jar_warnings.chain(warnings).collect();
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
