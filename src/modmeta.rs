use serde_json::Value;

use crate::manifest::Manifest;
use crate::ranges::{Range, Version};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Loader {
    Fabric,
    Quilt,
    Forge,
    NeoForge,
}

impl Loader {
    pub fn as_str(self) -> &'static str {
        match self {
            Loader::Fabric => "fabric",
            Loader::Quilt => "quilt",
            Loader::Forge => "forge",
            Loader::NeoForge => "neoforge",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetadataFile {
    FabricModJson,
    QuiltModJson,
    NeoForgeModsToml,
    ModsToml,
    McmodInfo,
}

impl MetadataFile {
    pub const ALL: [MetadataFile; 5] = [
        MetadataFile::FabricModJson,
        MetadataFile::QuiltModJson,
        MetadataFile::NeoForgeModsToml,
        MetadataFile::ModsToml,
        MetadataFile::McmodInfo,
    ];

    pub fn name(self) -> &'static str {
        match self {
            MetadataFile::FabricModJson => "fabric.mod.json",
            MetadataFile::QuiltModJson => "quilt.mod.json",
            MetadataFile::NeoForgeModsToml => "META-INF/neoforge.mods.toml",
            MetadataFile::ModsToml => "META-INF/mods.toml",
            MetadataFile::McmodInfo => "mcmod.info",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Requirement {
    pub text: String,
    pub range: Option<Range>,
}

#[derive(Debug, Clone, Default)]
pub struct ModInfo {
    pub id: Option<String>,
    pub version: Option<String>,
    pub minecraft: Option<Requirement>,
    pub java: Option<Requirement>,
    pub provides: Vec<String>,
}

pub fn parse(
    file: MetadataFile,
    bytes: &[u8],
    manifest: Option<&Manifest>,
) -> Result<(Loader, Vec<ModInfo>), String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match file {
        MetadataFile::FabricModJson => Ok((Loader::Fabric, fabric(&json(text)?))),
        MetadataFile::QuiltModJson => Ok((Loader::Quilt, quilt(&json(text)?))),
        MetadataFile::McmodInfo => Ok((Loader::Forge, mcmod_info(&json(text)?))),
        MetadataFile::ModsToml | MetadataFile::NeoForgeModsToml => {
            let table: toml::Table = text
                .parse()
                .map_err(|e: toml::de::Error| e.message().to_string())?;
            let loader = if file == MetadataFile::NeoForgeModsToml || depends_on_neoforge(&table) {
                Loader::NeoForge
            } else {
                Loader::Forge
            };
            Ok((loader, forge_toml(&table, manifest)))
        }
    }
}

// Real files have raw newlines and tabs inside strings (EuphoriaPatcher's mcmod.info), which
// strict JSON rejects. Only string contents are touched, so error line numbers stay right.
fn json(text: &str) -> Result<Value, String> {
    let mut in_string = false;
    let mut escaped = false;
    let cleaned: String = text
        .chars()
        .map(|c| {
            if !in_string {
                in_string = c == '"';
                return c;
            }
            if escaped {
                escaped = false;
            } else if c == '\\' {
                escaped = true;
            } else if c == '"' {
                in_string = false;
            }
            if c < ' ' { ' ' } else { c }
        })
        .collect();
    serde_json::from_str(&cleaned).map_err(|e| e.to_string())
}

fn string(v: Option<&Value>) -> Option<String> {
    v.and_then(Value::as_str).map(str::to_string)
}

fn fabric(root: &Value) -> Vec<ModInfo> {
    let depends = root.get("depends");
    let provides = root
        .get("provides")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    vec![ModInfo {
        id: string(root.get("id")),
        version: string(root.get("version")),
        minecraft: fabric_requirement(depends.and_then(|d| d.get("minecraft"))),
        java: fabric_requirement(depends.and_then(|d| d.get("java"))),
        provides,
    }]
}

fn fabric_requirement(v: Option<&Value>) -> Option<Requirement> {
    let strings: Vec<&str> = match v? {
        Value::String(s) => vec![s],
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => return None,
    };
    if strings.is_empty() {
        return None;
    }
    let text = strings.join(" || ");
    let ranges: Option<Vec<Range>> = strings.iter().map(|s| Range::fabric(s)).collect();
    Some(Requirement {
        text,
        range: ranges.map(Range::any),
    })
}

fn quilt(root: &Value) -> Vec<ModInfo> {
    let loader = root.get("quilt_loader");
    let find = |id: &str| {
        loader
            .and_then(|l| l.get("depends"))
            .and_then(Value::as_array)
            .and_then(|deps| {
                deps.iter()
                    .find(|d| d.get("id").and_then(Value::as_str) == Some(id))
            })
            .and_then(|d| d.get("versions"))
            .and_then(quilt_requirement)
    };
    let provides = loader
        .and_then(|l| l.get("provides"))
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|p| match p {
                    Value::String(s) => Some(s.clone()),
                    other => string(other.get("id")),
                })
                .collect()
        })
        .unwrap_or_default();
    vec![ModInfo {
        id: string(loader.and_then(|l| l.get("id"))),
        version: string(loader.and_then(|l| l.get("version"))),
        minecraft: find("minecraft"),
        java: find("java"),
        provides,
    }]
}

fn quilt_requirement(v: &Value) -> Option<Requirement> {
    let members = |a: &Vec<Value>| -> Option<Vec<Requirement>> {
        let reqs: Vec<Requirement> = a.iter().filter_map(quilt_requirement).collect();
        (!reqs.is_empty()).then_some(reqs)
    };
    let (reqs, sep, is_all) = match v {
        Value::String(s) => {
            return Some(Requirement {
                text: s.clone(),
                range: Range::fabric(s),
            });
        }
        Value::Array(a) => (members(a)?, " || ", false),
        Value::Object(o) => match (o.get("any"), o.get("all")) {
            (Some(Value::Array(a)), _) => (members(a)?, " || ", false),
            (_, Some(Value::Array(a))) => (members(a)?, " ", true),
            _ => return None,
        },
        _ => return None,
    };
    let text = reqs
        .iter()
        .map(|r| r.text.as_str())
        .collect::<Vec<_>>()
        .join(sep);
    let ranges: Option<Vec<Range>> = reqs.into_iter().map(|r| r.range).collect();
    let range = ranges.and_then(|r| {
        if is_all {
            Range::all(r)
        } else {
            Some(Range::any(r))
        }
    });
    Some(Requirement { text, range })
}

fn mcmod_info(root: &Value) -> Vec<ModInfo> {
    let list = match root {
        Value::Array(a) => Some(a),
        other => other.get("modList").and_then(Value::as_array),
    };
    list.map(|a| {
        a.iter()
            .filter(|e| e.is_object())
            .map(|e| ModInfo {
                id: string(e.get("modid")),
                version: string(e.get("version")),
                // Forge <= 1.12 never checks mcversion and real values are free text, so it is
                // shown but never compared.
                minecraft: string(e.get("mcversion")).map(|text| Requirement { text, range: None }),
                ..ModInfo::default()
            })
            .collect()
    })
    .unwrap_or_default()
}

fn dependency_entries(table: &toml::Table) -> impl Iterator<Item = &toml::Table> {
    table
        .get("dependencies")
        .and_then(toml::Value::as_table)
        .into_iter()
        .flat_map(|t| t.values())
        .filter_map(toml::Value::as_array)
        .flatten()
        .filter_map(toml::Value::as_table)
}

fn depends_on_neoforge(table: &toml::Table) -> bool {
    dependency_entries(table)
        .any(|d| d.get("modId").and_then(toml::Value::as_str) == Some("neoforge"))
}

fn forge_toml(table: &toml::Table, manifest: Option<&Manifest>) -> Vec<ModInfo> {
    let Some(mods) = table.get("mods").and_then(toml::Value::as_array) else {
        return Vec::new();
    };
    mods.iter()
        .filter_map(toml::Value::as_table)
        .map(|m| {
            let id = m.get("modId").and_then(toml::Value::as_str);
            let version = m.get("version").and_then(toml::Value::as_str).map(|v| {
                // Forge substitutes the JAR manifest's Implementation-Version here.
                match manifest.and_then(|mf| mf.get("Implementation-Version")) {
                    Some(iv) if v == "${file.jarVersion}" => iv.to_string(),
                    _ => v.to_string(),
                }
            });
            let minecraft = id
                .and_then(|id| table.get("dependencies")?.get(id)?.as_array())
                .and_then(|deps| {
                    deps.iter()
                        .filter_map(toml::Value::as_table)
                        .find(|d| d.get("modId").and_then(toml::Value::as_str) == Some("minecraft"))
                })
                .and_then(|d| d.get("versionRange")?.as_str())
                .map(|text| Requirement {
                    text: text.to_string(),
                    range: Range::maven(text).map(with_hotfix_versions),
                });
            ModInfo {
                id: id.map(str::to_string),
                version,
                minecraft,
                ..ModInfo::default()
            }
        })
        .collect()
}

// Forge and NeoForge's VersionSupportMatrix also lets a mod load on a hotfix release when its
// range names the previous one (JEI, Iris and MoreCulling declare `[1.21, 1.21.1)` and load
// on 1.21.1), so a range that contains the old version gets the new one as an alternative.
fn with_hotfix_versions(range: Range) -> Range {
    let mut extra = Vec::new();
    for (new, old) in [
        ("1.21.1", "1.21"),
        ("1.21.8", "1.21.7"),
        ("1.19.2", "1.19.1"),
    ] {
        if let (Some(new), Some(old)) = (Version::parse(new), Version::parse(old))
            && range.contains(&old)
            && !range.contains(&new)
        {
            extra.push(Range::exact(new));
        }
    }
    if extra.is_empty() {
        return range;
    }
    extra.insert(0, range);
    Range::any(extra)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::parse_manifest;

    fn v(s: &str) -> Version {
        Version::parse(s).unwrap()
    }

    fn one(file: MetadataFile, text: &str) -> (Loader, ModInfo) {
        let (l, mut mods) = parse(file, text.as_bytes(), None).unwrap();
        assert_eq!(mods.len(), 1, "{text}");
        (l, mods.remove(0))
    }

    fn contains(r: &Option<Requirement>, ver: &str) -> bool {
        r.as_ref()
            .unwrap()
            .range
            .as_ref()
            .unwrap()
            .contains(&v(ver))
    }

    const SODIUM: &str = r#"{"id":"sodium","version":"0.8.14-beta.3+mc1.21.1","provides":["indium"],
        "depends":{"minecraft":["1.21","1.21.1"],"fabricloader":">=0.16.0"}}"#;
    const FABRIC_API: &str = r#"{"id":"fabric-api","version":"0.116.18+1.21.1",
        "depends":{"fabricloader":">=0.15.11","java":">=21","minecraft":">=1.21- <1.21.2-"}}"#;
    const DYNAMIC_FPS: &str = r#"{"schema_version":1,"quilt_loader":{"id":"dynamic_fps","version":"3.11.4",
        "depends":[{"id":"quilt_loader","versions":">=0.25.0"},
        {"id":"minecraft","versions":{"all":[">=1.20.0","<=1.20.1"]}},
        {"id":"modmenu","versions":"*","optional":true}],"provides":null}}"#;
    const VOICECHAT_QUILT: &str = r#"{"quilt_loader":{"id":"voicechat","version":"1.20.1-2.6.27",
        "depends":[{"id":"minecraft","versions":"1.20.1"},{"id":"java","versions":">=17"}],
        "provides":[{"id":"voicechat_api","version":"2.6.27"},"plain_id"]}}"#;
    const JEI_FORGE: &str = r#"
modLoader="javafml"
[[mods]]
modId="jei"
version="15.75.0.244"
[[dependencies.jei]]
    modId="forge"
    versionRange="[47,)"
[[dependencies.jei]]
    modId="minecraft"
    mandatory=true
    versionRange="[1.20.1, 1.20.2)"
"#;
    const JEI_NEO: &str = r#"
modLoader="javafml"
[[mods]]
modId="jei"
version="19.76.1.484"
[[dependencies.jei]]
    modId="neoforge"
    versionRange="[21,)"
[[dependencies.jei]]
    modId="minecraft"
    versionRange="[1.21, 1.21.1)"
"#;
    const VOICECHAT_TOML: &str = r#"
[[mods]]
modId = "voicechat"
version = "1.20.1-2.6.27"
[[mods]]
modId = "voicechat_api"
version = "2.6.27"
[[dependencies.voicechat]]
modId = "minecraft"
versionRange = "[1.20,1.20.1]"
"#;
    const GECKOLIB_TOML: &str = r#"
[[mods]]
modId="geckolib3"
version="${file.jarVersion}"
[[dependencies.geckolib]]
    modId="minecraft"
    versionRange="[1.15, 1.16)"
"#;
    const JEI_OLD: &str = r#"[
{
  "modid": "jei",
  "name": "Just Enough Items",
  "version": "4.24.0.1043",
  "mcversion": "1.12.2",
  "authorList": ["mezz"],
  "dependencies": []
}
]"#;
    const CRASH_ASSISTANT: &str = r#"{
  "modListVersion": 2,
  "modList": [{"modid": "crash_assistant", "version": "1.11.12", "mcversion": "1.12.2"}]
}"#;
    const REPLAY: &str = r#"[
{"modid":"replaymod","version":"1.12.2-2.6.24","mcversion":"1.12.2"},
{"modid":"replaymod-recording","version":"1.12.2-2.6.24","mcversion":"1.12.2"},
{"modid":"replaymod-replay","version":"${version}","mcversion":"${mcversion}"}
]"#;

    #[test]
    fn names_and_loaders() {
        let names: Vec<&str> = MetadataFile::ALL.iter().map(|f| f.name()).collect();
        assert_eq!(
            names,
            [
                "fabric.mod.json",
                "quilt.mod.json",
                "META-INF/neoforge.mods.toml",
                "META-INF/mods.toml",
                "mcmod.info"
            ]
        );
        let loaders: Vec<&str> = [
            Loader::Fabric,
            Loader::Quilt,
            Loader::Forge,
            Loader::NeoForge,
        ]
        .iter()
        .map(|l| l.as_str())
        .collect();
        assert_eq!(loaders, ["fabric", "quilt", "forge", "neoforge"]);
    }

    #[test]
    fn fabric_sodium() {
        let (l, m) = one(MetadataFile::FabricModJson, SODIUM);
        assert_eq!(l, Loader::Fabric);
        assert_eq!(m.id.as_deref(), Some("sodium"));
        assert_eq!(m.version.as_deref(), Some("0.8.14-beta.3+mc1.21.1"));
        assert_eq!(m.provides, ["indium"]);
        let mc = m.minecraft.as_ref().unwrap();
        assert_eq!(mc.text, "1.21 || 1.21.1");
        assert!(contains(&m.minecraft, "1.21") && contains(&m.minecraft, "1.21.1"));
        assert!(!contains(&m.minecraft, "1.21.2"));
        assert!(m.java.is_none());
    }

    #[test]
    fn fabric_api_java() {
        let (_, m) = one(MetadataFile::FabricModJson, FABRIC_API);
        assert_eq!(m.minecraft.as_ref().unwrap().text, ">=1.21- <1.21.2-");
        assert!(contains(&m.minecraft, "1.21.1") && !contains(&m.minecraft, "1.21.2"));
        assert_eq!(m.java.as_ref().unwrap().text, ">=21");
        assert!(contains(&m.java, "21") && !contains(&m.java, "17"));
        assert!(m.provides.is_empty());
    }

    #[test]
    fn quilt_all_and_provides() {
        let (l, m) = one(MetadataFile::QuiltModJson, DYNAMIC_FPS);
        assert_eq!(l, Loader::Quilt);
        assert_eq!(m.id.as_deref(), Some("dynamic_fps"));
        assert_eq!(m.minecraft.as_ref().unwrap().text, ">=1.20.0 <=1.20.1");
        assert!(contains(&m.minecraft, "1.20.1") && !contains(&m.minecraft, "1.21"));
        assert!(m.provides.is_empty() && m.java.is_none());

        let (_, m) = one(MetadataFile::QuiltModJson, VOICECHAT_QUILT);
        assert_eq!(m.minecraft.as_ref().unwrap().text, "1.20.1");
        assert_eq!(m.java.as_ref().unwrap().text, ">=17");
        assert_eq!(m.provides, ["voicechat_api", "plain_id"]);
    }

    #[test]
    fn quilt_any_array_and_bare_ids() {
        let text = r#"{"quilt_loader":{"id":"x","version":"1","depends":[
            "bare_id", {"id":"java","versions":["8","17"]},
            {"id":"minecraft","versions":{"any":["1.20.1",{"all":[">=1.21","<1.21.2"]}]}}]}}"#;
        let (_, m) = one(MetadataFile::QuiltModJson, text);
        let mc = m.minecraft.as_ref().unwrap();
        assert_eq!(mc.text, "1.20.1 || >=1.21 <1.21.2");
        assert!(contains(&m.minecraft, "1.20.1") && contains(&m.minecraft, "1.21.1"));
        assert!(!contains(&m.minecraft, "1.20") && !contains(&m.minecraft, "1.21.2"));
        assert_eq!(m.java.as_ref().unwrap().text, "8 || 17");
        let text = r#"{"quilt_loader":{"depends":["minecraft", {"id":"minecraft"}]}}"#;
        let (_, m) = one(MetadataFile::QuiltModJson, text);
        assert!(m.minecraft.is_none() && m.id.is_none());
    }

    #[test]
    fn jei_forge_toml() {
        let (l, m) = one(MetadataFile::ModsToml, JEI_FORGE);
        assert_eq!(l, Loader::Forge);
        assert_eq!(m.id.as_deref(), Some("jei"));
        assert_eq!(m.version.as_deref(), Some("15.75.0.244"));
        assert_eq!(m.minecraft.as_ref().unwrap().text, "[1.20.1, 1.20.2)");
        assert!(contains(&m.minecraft, "1.20.1") && !contains(&m.minecraft, "1.20.2"));
        assert!(m.java.is_none() && m.provides.is_empty());
    }

    #[test]
    fn neoforge_hotfix_rule() {
        let (l, m) = one(MetadataFile::NeoForgeModsToml, JEI_NEO);
        assert_eq!(l, Loader::NeoForge);
        assert_eq!(m.minecraft.as_ref().unwrap().text, "[1.21, 1.21.1)");
        assert!(contains(&m.minecraft, "1.21") && contains(&m.minecraft, "1.21.1"));
        assert!(!contains(&m.minecraft, "1.21.2"));

        let text = JEI_NEO.replace("[1.21, 1.21.1)", "[1.20.1]");
        let (_, m) = one(MetadataFile::NeoForgeModsToml, &text);
        assert!(contains(&m.minecraft, "1.20.1") && !contains(&m.minecraft, "1.21.1"));

        let text = JEI_NEO.replace("[1.21, 1.21.1)", "[1.21.7,1.21.8)");
        let (_, m) = one(MetadataFile::NeoForgeModsToml, &text);
        assert!(contains(&m.minecraft, "1.21.8") && !contains(&m.minecraft, "1.21.1"));

        let text = JEI_NEO.replace("[1.21, 1.21.1)", "[1.19.1]");
        let (_, m) = one(MetadataFile::ModsToml, &text);
        assert!(contains(&m.minecraft, "1.19.2") && contains(&m.minecraft, "1.19.1"));
    }

    #[test]
    fn mods_toml_loader_detection() {
        let (l, _) = parse(MetadataFile::ModsToml, JEI_NEO.as_bytes(), None).unwrap();
        assert_eq!(l, Loader::NeoForge);
        let (l, _) = parse(MetadataFile::ModsToml, VOICECHAT_TOML.as_bytes(), None).unwrap();
        assert_eq!(l, Loader::Forge);
        let (l, _) = parse(MetadataFile::NeoForgeModsToml, b"", None).unwrap();
        assert_eq!(l, Loader::NeoForge);
    }

    #[test]
    fn two_mods_share_dependency_table() {
        let (_, mods) = parse(MetadataFile::ModsToml, VOICECHAT_TOML.as_bytes(), None).unwrap();
        assert_eq!(mods.len(), 2);
        assert_eq!(mods[0].id.as_deref(), Some("voicechat"));
        assert!(contains(&mods[0].minecraft, "1.20.1"));
        assert_eq!(mods[1].id.as_deref(), Some("voicechat_api"));
        assert!(mods[1].minecraft.is_none());
    }

    #[test]
    fn geckolib_dependency_key_mismatch() {
        let (_, m) = one(MetadataFile::ModsToml, GECKOLIB_TOML);
        assert_eq!(m.id.as_deref(), Some("geckolib3"));
        assert!(m.minecraft.is_none());
    }

    #[test]
    fn file_jar_version() {
        let with =
            parse_manifest(b"Manifest-Version: 1.0\nImplementation-Version: 11.13.3+forge\n");
        let (_, mods) = parse(
            MetadataFile::ModsToml,
            GECKOLIB_TOML.as_bytes(),
            Some(&with),
        )
        .unwrap();
        assert_eq!(mods[0].version.as_deref(), Some("11.13.3+forge"));
        let without = parse_manifest(b"Manifest-Version: 1.0\n");
        for mf in [Some(&without), None] {
            let (_, mods) = parse(MetadataFile::ModsToml, GECKOLIB_TOML.as_bytes(), mf).unwrap();
            assert_eq!(mods[0].version.as_deref(), Some("${file.jarVersion}"));
        }
        let text = GECKOLIB_TOML.replace("${file.jarVersion}", "${version}");
        let (_, mods) = parse(MetadataFile::ModsToml, text.as_bytes(), Some(&with)).unwrap();
        assert_eq!(mods[0].version.as_deref(), Some("${version}"));
    }

    #[test]
    fn placeholder_range_not_understood() {
        let text = JEI_FORGE.replace("[1.20.1, 1.20.2)", "${mcversion}");
        let (_, m) = one(MetadataFile::ModsToml, &text);
        let mc = m.minecraft.unwrap();
        assert_eq!(mc.text, "${mcversion}");
        assert!(mc.range.is_none());
    }

    #[test]
    fn mcmod_info_shapes() {
        let (l, m) = one(MetadataFile::McmodInfo, JEI_OLD);
        assert_eq!(l, Loader::Forge);
        assert_eq!(m.id.as_deref(), Some("jei"));
        assert_eq!(m.version.as_deref(), Some("4.24.0.1043"));
        let mc = m.minecraft.unwrap();
        assert_eq!(mc.text, "1.12.2");
        assert!(mc.range.is_none());

        let (_, m) = one(MetadataFile::McmodInfo, CRASH_ASSISTANT);
        assert_eq!(m.id.as_deref(), Some("crash_assistant"));

        let (_, mods) = parse(MetadataFile::McmodInfo, REPLAY.as_bytes(), None).unwrap();
        let ids: Vec<_> = mods.iter().map(|m| m.id.as_deref().unwrap()).collect();
        assert_eq!(
            ids,
            ["replaymod", "replaymod-recording", "replaymod-replay"]
        );
        assert_eq!(mods[2].version.as_deref(), Some("${version}"));
        assert_eq!(mods[2].minecraft.as_ref().unwrap().text, "${mcversion}");
    }

    #[test]
    fn odd_shapes_give_none() {
        let f = |text: &str| {
            parse(MetadataFile::FabricModJson, text.as_bytes(), None)
                .unwrap()
                .1
        };
        let m = &f(r#"{"id":5,"version":[],"depends":"x","provides":"y"}"#)[0];
        assert!(
            m.id.is_none() && m.version.is_none() && m.minecraft.is_none() && m.provides.is_empty()
        );
        let m = &f(r#"{"depends":{"minecraft":7,"java":[1,{}]}}"#)[0];
        assert!(m.minecraft.is_none() && m.java.is_none());
        let m = &f(r#"{"depends":{"minecraft":["garbage", "1.21"]}}"#)[0];
        assert_eq!(m.minecraft.as_ref().unwrap().text, "garbage || 1.21");
        assert!(m.minecraft.as_ref().unwrap().range.is_none());
        assert_eq!(f("[]").len(), 1);
        assert_eq!(f("null")[0].id, None);

        let q = |text: &str| {
            parse(MetadataFile::QuiltModJson, text.as_bytes(), None)
                .unwrap()
                .1
        };
        let m = &q(r#"{"id":"x"}"#)[0];
        assert!(m.id.is_none() && m.minecraft.is_none());
        let m = &q(r#"{"quilt_loader":{"id":3,"depends":{"id":"minecraft"}}}"#)[0];
        assert!(m.id.is_none() && m.minecraft.is_none());

        let t = |text: &str| {
            parse(MetadataFile::ModsToml, text.as_bytes(), None)
                .unwrap()
                .1
        };
        assert!(t("").is_empty());
        assert!(t("mods = 3").is_empty());
        let mods = t("[[mods]]\nmodId = 4\nversion = 2\n[dependencies]\njei = 1");
        assert_eq!(mods.len(), 1);
        assert!(mods[0].id.is_none() && mods[0].version.is_none());
        let mods = t(
            "[[mods]]\nmodId = \"a\"\n[[dependencies.a]]\nmodId = \"minecraft\"\nversionRange = 5",
        );
        assert!(mods[0].minecraft.is_none());

        let i = |text: &str| {
            parse(MetadataFile::McmodInfo, text.as_bytes(), None)
                .unwrap()
                .1
        };
        assert!(i(r#"{"modListVersion":2}"#).is_empty());
        assert!(i("42").is_empty());
        let mods = i(r#"[1, {"modid": 2}, "x"]"#);
        assert_eq!(mods.len(), 1);
        assert!(mods[0].id.is_none());
    }

    #[test]
    fn invalid_input_is_an_error() {
        for file in MetadataFile::ALL {
            assert!(parse(file, b"{ not valid [", None).is_err(), "{file:?}");
        }
        let missing_comma = br#"[{"modid":"a" "version":"1"}]"#;
        assert!(parse(MetadataFile::McmodInfo, missing_comma, None).is_err());
        let dup = b"[[mods]]\nmodId = \"a\"\nmodId = \"b\"\n";
        assert!(parse(MetadataFile::ModsToml, dup, None).is_err());
    }

    #[test]
    fn raw_control_characters_and_bom() {
        let text = "[{\"modid\":\"a\",\"description\":\"line1\nline2\ttabbed\",\"version\":\"1\"}]";
        let (_, m) = one(MetadataFile::McmodInfo, text);
        assert_eq!(m.id.as_deref(), Some("a"));
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(SODIUM.as_bytes());
        assert!(parse(MetadataFile::FabricModJson, &bom, None).is_ok());
        let mut bom = vec![0xEF, 0xBB, 0xBF];
        bom.extend_from_slice(JEI_FORGE.as_bytes());
        assert_eq!(
            parse(MetadataFile::ModsToml, &bom, None).unwrap().1.len(),
            1
        );
    }

    #[test]
    fn error_reports_real_line() {
        let text = "[\n{\"modid\":\"a\",\n\"version\":\"1\" \"x\":2}\n]";
        let err = parse(MetadataFile::McmodInfo, text.as_bytes(), None).unwrap_err();
        assert!(err.contains("line 3"), "{err}");
    }

    #[test]
    fn invalid_utf8_is_lossy() {
        let mut bytes = br#"{"id":"a","version":"1"#.to_vec();
        bytes.extend_from_slice(&[0xFF, 0xFE]);
        bytes.extend_from_slice(br#"2"}"#);
        let (_, mods) = parse(MetadataFile::FabricModJson, &bytes, None).unwrap();
        assert_eq!(mods[0].id.as_deref(), Some("a"));
    }

    const FILES: &[(MetadataFile, &str)] = &[
        (MetadataFile::FabricModJson, SODIUM),
        (MetadataFile::FabricModJson, FABRIC_API),
        (MetadataFile::QuiltModJson, DYNAMIC_FPS),
        (MetadataFile::QuiltModJson, VOICECHAT_QUILT),
        (MetadataFile::ModsToml, JEI_FORGE),
        (MetadataFile::NeoForgeModsToml, JEI_NEO),
        (MetadataFile::ModsToml, VOICECHAT_TOML),
        (MetadataFile::ModsToml, GECKOLIB_TOML),
        (MetadataFile::McmodInfo, JEI_OLD),
        (MetadataFile::McmodInfo, CRASH_ASSISTANT),
        (MetadataFile::McmodInfo, REPLAY),
    ];

    #[test]
    fn no_panic_on_truncations() {
        let manifest = parse_manifest(b"Implementation-Version: 1\n");
        for (file, text) in FILES {
            assert!(parse(*file, text.as_bytes(), Some(&manifest)).is_ok());
            for i in 0..=text.len() {
                let _ = parse(*file, &text.as_bytes()[..i], Some(&manifest));
                let _ = parse(*file, &text.as_bytes()[i..], None);
            }
        }
    }

    #[test]
    fn no_panic_on_random_bytes() {
        let mut state = 0x2545_F491_4F6C_DD1Du64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state
        };
        for _ in 0..200 {
            let len = (next() % 200) as usize;
            let bytes: Vec<u8> = (0..len).map(|_| next() as u8).collect();
            for file in MetadataFile::ALL {
                let _ = parse(file, &bytes, None);
            }
        }
    }
}
