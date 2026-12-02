# jarscope

Fast JAR inspector for the command line. Answers questions about Java JAR files
instantly, without starting a JVM: what Java a JAR needs, what is inside it, which JAR in
a whole folder contains a class, and what a Minecraft mods folder contains.

```
$ jarscope version guava-33.5.0-jre.jar
Requires: Java 8 (major 52)

Classes by Java version:
  Java 8  1961

module-info.class: Java 9 (META-INF/versions/9/module-info.class)
```

## Install

```sh
cargo install --locked jarscope
```

Requires Rust 1.88 or newer. No Java installation is needed to run it.

## Usage

### `jarscope version <jar>`

Shows the minimum Java version a JAR needs, and how many classes target each version.

It reads only the first 8 bytes of each class file, so it handles JARs with thousands of
classes in milliseconds. It also handles the cases where a naive check gives the wrong
answer:

| Case | How it's reported |
|---|---|
| Multi-release JARs (`META-INF/versions/N/`) | Listed per release, not counted toward the base requirement |
| `META-INF/versions/` without `Multi-Release: true` | Reported as ignored, as the JVM ignores them |
| `module-info.class` | Listed separately (Java 8 libraries often ship a Java 9 one) |
| Preview classes (`--enable-preview`) | Flagged: they run only on that exact Java version |
| Corrupt or truncated class files | Listed with the reason; the rest of the JAR is still checked |

A multi-release JAR with a preview class:

```
$ jarscope version app.jar
Requires: Java 17 (major 61)

Classes by Java version:
  Java 8   120
  Java 17    3

Multi-release (Multi-Release: true):
  META-INF/versions/21/   4 classes (Java 21)

Preview classes: 1 — need exactly Java 17 with --enable-preview
  com/example/P.class
```

### `jarscope list <jar>`

Lists the entries of a JAR, one name per line like `jar tf`, with each directory's entries
together. It reads only the ZIP central directory, so nothing is decompressed.

```
$ jarscope list guava-33.5.0-jre.jar | head -8
META-INF/
META-INF/LICENSE
META-INF/MANIFEST.MF
META-INF/maven/
META-INF/maven/com.google.guava/
META-INF/maven/com.google.guava/guava/
META-INF/maven/com.google.guava/guava/pom.properties
META-INF/maven/com.google.guava/guava/pom.xml
```

`--classes-only` prints only classes, as dotted names. Classes under
`META-INF/versions/N/` get a `(META-INF/versions/N)` suffix:

```
$ jarscope list guava-33.5.0-jre.jar --classes-only | tail -2
com.google.thirdparty.publicsuffix.TrieParser
module-info (META-INF/versions/9)
```

### `jarscope info <jar>`

Shows selected manifest fields, entry and class counts, and sizes. Only the manifest is
decompressed.

```
$ jarscope info guava-33.5.0-jre.jar
Created-By:      Apache Maven Bundle Plugin 5.1.9
Build-Jdk-Spec:  11
Multi-Release:   true
Entries:         2,002 (1,962 classes)
Compressed:      2.6 MB (2,610,717 bytes)
Uncompressed:    6.7 MB (6,727,760 bytes)
```

### `jarscope find <class> <dir>`

Finds which JARs in a folder contain a class. It walks `<dir>` recursively and searches
the JARs in parallel, reading only each ZIP central directory, so nothing is decompressed.
`<dir>` can also be a single JAR. Results are sorted by path.

```
$ jarscope find org.slf4j.Logger ~/.m2
~/.m2/repository/org/slf4j/slf4j-api/1.7.33/slf4j-api-1.7.33.jar
~/.m2/repository/org/slf4j/slf4j-api/1.7.36/slf4j-api-1.7.36.jar
…
9 matches in 1,004 jars (0.03 s)
```

The summary goes to stderr, so stdout is only the paths.

**Names.** `org.slf4j.Logger`, `org/slf4j/Logger` and `org/slf4j/Logger.class` are the
same query. A nested class can be written `Outer.Inner`, which also matches
`Outer$Inner.class`.

**Patterns.** `*` matches within one package segment; `**` matches across packages.
A pattern lists the matching classes under each JAR:

```
$ jarscope find 'org.slf4j.*Factory' ~/.m2
~/.m2/repository/org/slf4j/slf4j-api/1.7.33/slf4j-api-1.7.33.jar
  org.slf4j.ILoggerFactory
  org.slf4j.IMarkerFactory
  org.slf4j.LoggerFactory
  org.slf4j.MarkerFactory
…
9 matches in 1,004 jars (0.05 s)
```

Other examples: `'com.foo.*Service'` (one package), `'**.Logger'` (a `Logger` in any
package), `'com.foo.**'` (everything under `com.foo`).

**Where classes are found.** Besides the JAR root, `find` matches `META-INF/versions/N/`,
`BOOT-INF/classes/` and `WEB-INF/classes/`. In pattern mode the location is shown as a
suffix, like `module-info (META-INF/versions/9)`. `find` never reads the manifest, so
versioned classes match even without `Multi-Release: true`.

**`--nested`** also searches JARs inside JARs (`META-INF/jars/`, `META-INF/jarjar/`,
`BOOT-INF/lib/`, `WEB-INF/lib/`), as used by Fabric, Spring Boot and WAR files. An inner
JAR is shown as `outer.jar!/inner.jar`. Inner JARs are read into memory, so there are
limits on size, depth and the total per JAR; when one is hit, a warning is printed instead
of silently dropping results.

```
$ jarscope find --nested com.llamalad7.mixinextras.MixinExtrasBootstrap ~/Library/Application\ Support/minecraft
~/Library/Application Support/minecraft/.fabric/processedMods/mixinextras-0.4.1-215bdc40eef77b8f.jar
~/Library/Application Support/minecraft/libraries/net/fabricmc/fabric-loader/0.16.9/fabric-loader-0.16.9.jar!/META-INF/jars/mixinextras-fabric-0.4.1.jar
2 matches in 93 jars (0.01 s)
```

### `jarscope mods <folder>`

Summarizes a Minecraft mods folder: one row per mod with its loader, mod id, version, the
Minecraft and Java versions it needs, and the file. It reads Fabric (`fabric.mod.json`),
Quilt (`quilt.mod.json`), Forge (`META-INF/mods.toml`), NeoForge
(`META-INF/neoforge.mods.toml`) and old Forge (`mcmod.info`) mods, and warns about what
would stop the game from starting. In one pass over each JAR it reads the ZIP central
directory, the first 8 bytes of each class (like `version`) and the metadata files, and it
scans the JARs in parallel (like `find`).

```
$ jarscope mods ~/.minecraft/mods
LOADER  MOD ID                     VERSION           MINECRAFT                   JAVA  FILE
fabric  appleskin                  2.5.0+mc1.20      -                           17    appleskin-fabric-mc1.20-2.5.0.jar
fabric  architectury               9.2.14            ~1.20-                      16    architectury-9.2.14-fabric.jar
quilt   dynamic_fps                3.11.4            >=1.20.0 <=1.20.1           17    dynamic-fps-3.11.4+minecraft-1.20.0-quilt.jar
fabric  veinminer                  2.0.7             >=1.20.1                    21    Veinminer-2.0.7.jar
quilt   voicechat                  1.20.1-2.6.27     1.20.1                      17    voicechat-quilt-1.20.1-2.6.27.jar
…
warning: Veinminer-2.0.7.jar needs Java 21, most mods here need Java 17
40 mods in 40 jars: quilt, Minecraft 1.20.1, Java 17 (0.01 s)
```

The table is on stdout. The warnings and the summary line go to stderr.

| Column | Meaning |
|---|---|
| `LOADER` | `fabric`, `quilt`, `forge` or `neoforge`, from the metadata file that is shown |
| `MOD ID`, `VERSION` | as declared; `-` when unknown |
| `MINECRAFT` | the Minecraft version range the mod declares, as written; `-` when it declares none |
| `JAVA` | the Java version its classes need, as `jarscope version` computes it. A JAR with no classes of its own (Fabric API keeps them all in nested JARs) shows the declared Java instead, e.g. `>=21` |
| `FILE` | the file name |

A JAR with several mods (Replay Mod ships 8) gets one row per mod. A JAR with no metadata
(a library) or with metadata that can't be read still gets a row, with `-`. Rows are
sorted by mod id.

**Warnings.** The folder's loader, Minecraft version and Java version are the ones that
more than half of the JARs agree on; a JAR that differs is named. With fewer than two JARs
to compare, or no majority, nothing is compared. In the order printed:

| Warning | Meaning |
|---|---|
| `warning: 2 jars provide mod id "sodium": a.jar, b.jar` | Two JARs have the same mod id (or one lists it under `provides`): usually two versions of one mod, which the game refuses to load |
| `warning: x.jar is a forge mod, most mods here are fabric` | A mod for another loader |
| `warning: x.jar is for Minecraft [1.16.4], most mods here are for 1.16.5` | The mod's declared range doesn't contain the folder's Minecraft version |
| `warning: x.jar needs Java 21, most mods here need Java 17` | The mod's classes need a newer Java than the rest |
| `warning: x.jar: cannot parse mcmod.info: …` | The metadata is malformed (the JAR is still listed); a bad JAR is `warning`ed and skipped |

On Forge 1.16.5 a mod that declares `[1.16.4]` is flagged:

```
$ jarscope mods ~/.minecraft/mods
LOADER  MOD ID                   VERSION               MINECRAFT          JAVA  FILE
forge   ambientsounds            3.0.3                 -                  8     AmbientSounds_v3.1.9_mc1.16.5.jar
forge   architectury             1.32.68               [1.16.2,)          8     architectury-1.32.68.jar
forge   bookshelf                10.4.33               [1.16.5]           8     Bookshelf-Forge-1.16.5-10.4.33.jar
…
warning: EnchantmentDescriptions-1.16.5-7.1.20.jar is for Minecraft [1.16.4], most mods here are for 1.16.5
42 mods in 40 jars: forge, Minecraft 1.16.5, Java 8 (0.02 s)
```

Rules worth knowing:

- **Top level only.** Loaders read `mods/*.jar`, not subfolders, so `mods` does the same.
  Hidden files (`._x.jar` from macOS) and `x.jar.disabled` are skipped. A single JAR can be
  given instead of a folder. If a folder has no JARs but has a `mods/` subfolder, a warning
  says so.
- **`${file.jarVersion}`.** Forge replaces it with the manifest's `Implementation-Version`
  at load time, and so does `mods`.
- **A bare version in a Forge range means exactly that version.** `versionRange = "1.20.1"`
  is shown and checked as `[1.20.1]`. Forge's Maven rules would treat it as a soft
  recommendation that matches anything, but a mod author who writes it means that version.
- **Quilt loads Fabric mods**, so a `fabric.mod.json` counts for both loaders. A folder of
  Fabric mods is reported as `fabric`; add one Quilt-only mod (`quilt.mod.json`) and the
  folder is reported as `quilt` (its Fabric mods still show as `fabric` rows, with no
  warning).
- **Several metadata files in one JAR.** Many mods ship `fabric.mod.json`, `mods.toml` and
  `neoforge.mods.toml` together. The file for the folder's loader is shown; with no folder
  loader, the first of Fabric, Quilt, NeoForge, Forge, old Forge. `--json` lists all the
  loaders a JAR has metadata for.
- **Old Forge (1.12.2 and older).** `mcmod.info` is free text and Forge never checks its
  `mcversion`, so it is shown but not compared: an old-Forge folder has no Minecraft
  version and no Minecraft warnings. In such a folder `mcmod.info` also wins over a stale
  `mods.toml` that some JARs carry. A universal JAR that only ships `fabric.mod.json`
  (CustomSkinLoader) is shown as a Fabric mod and warned about.
- **The NeoForge hotfix rule.** NeoForge on Minecraft 1.21.1 also accepts a range that
  contains 1.21 (Forge 1.19.2 does the same for 1.19.1), so JEI, Iris and MoreCulling with
  `[1.21,1.21.1)` are not flagged.
- Declared Java is shown but not compared with the classes. Mods, Fabric API's nested
  JARs, dependencies and `provides` between mods are not checked, and mods inside mods
  are not read.

### Errors and warnings

Errors go to stderr with an `error: ` prefix and exit code 2. Bad inputs get one clear line:

| Input | Message |
|---|---|
| a missing file | `error: cannot open missing.jar: No such file or directory (os error 2)` |
| a directory | `error: cannot open dir.jar: is a directory` |
| a 0-byte file | `error: empty.jar is not a valid JAR/ZIP file: file is empty` |
| a cut-off ZIP | `error: t.jar is not a valid JAR/ZIP file: truncated (no end of central directory record)` |
| anything else | `error: x.jar is not a valid JAR/ZIP file: not a ZIP file (no end of central directory record)` |

A corrupt ZIP that gets past these checks names what is wrong, e.g. `truncated or corrupt
central directory`. In a `find` folder scan the same messages appear as `warning: …`, the
JAR is skipped and counted in the summary (`3 skipped`).

Some problems are warnings, not errors. The report is still printed and the exit code is 0:

```
warning: res.jar: no classes and no manifest, probably not a JAR
warning: bz.jar: cannot read META-INF/MANIFEST.MF: unsupported compression method 12
```

- **No classes and no manifest** (`version` and `info` only). Such a ZIP is valid and
  common: empty JARs in Gradle caches, resource-only JARs (251 of the 5,010 JARs on the
  test machine). `list` and `find` don't warn about it.
- **Unreadable manifest.** The report is made as if there were no manifest, so
  `Multi-Release` counts as false.
- **Truncated or corrupt class files** are not an error. `version` lists them under
  `Invalid class files:` with the reason, and checks the rest of the JAR.

jarscope never panics on bad input. Tests feed it every truncation and many byte
mutations of small JARs (stored, deflated, Zip64, nested, with prepended data), extreme
values in every size and offset field, and random files, in debug builds where integer
overflow is caught.

### Exit codes

`version`, `list` and `info`:

| Code | Meaning |
|---|---|
| 0 | Success (also when some classes are invalid; they are listed) |
| 2 | Error: file missing, a directory, not a JAR/ZIP, empty or truncated |

`find`:

| Code | Meaning |
|---|---|
| 0 | At least one match |
| 1 | No match |
| 2 | Error: empty query, path missing or unreadable, or a single file that isn't a JAR |

`mods`:

| Code | Meaning |
|---|---|
| 0 | Success, also with warnings, skipped JARs or an empty folder (it is a report, not a search) |
| 2 | Error: path missing or unreadable, or a single file that isn't a JAR |

Warnings go to stderr. `version`, `list` and `info` count every entry, duplicates
included, like `unzip`. In a folder scan, a bad JAR is warned about and skipped, and the
scan continues.

## JSON output

Every command takes `--json` and prints one JSON document instead of text. The flag works
before or after the subcommand: `jarscope --json version x.jar` and
`jarscope version x.jar --json` are the same.

Only stdout changes. Errors, warnings and `find`'s summary line still go to stderr as text,
and exit codes are the same. On an error stdout is empty. Warnings are also in the
document's `warnings` array, so a script that drops stderr still sees them. Lists are
complete; the text output shows only the first 10 preview and invalid classes.

`version --json`:

```
$ jarscope version --json guava-33.5.0-jre.jar
{
  "path": "guava-33.5.0-jre.jar",
  "requires": {
    "major": 52,
    "java": "8"
  },
  "classes": [
    {
      "major": 52,
      "java": "8",
      "count": 1961
    }
  ],
  "multi_release": true,
  "versioned": [],
  "ignored_versioned": 0,
  "module_info": [
    {
      "path": "META-INF/versions/9/module-info.class",
      "major": 53,
      "java": "9"
    }
  ],
  "preview": [],
  "invalid": [],
  "warnings": []
}
```

| Field | Type |
|---|---|
| `path` | string, the path as given |
| `requires` | `{ "major": number, "java": string }`, or `null` when no class was counted |
| `classes` | array of `{ "major": number, "java": string, "count": number }`, by major |
| `multi_release` | boolean, `Multi-Release: true` in the manifest |
| `versioned` | array of `{ "release": number, "classes": [...] }` (`classes` as above), by release |
| `ignored_versioned` | number of `META-INF/versions/` classes ignored without `Multi-Release: true` |
| `module_info` | array of `{ "path": string, "major": number, "java": string }` |
| `preview` | array of `{ "path": string, "major": number, "java": string }` |
| `invalid` | array of `{ "path": string, "error": string }` |
| `warnings` | array of strings |

`java` is `"1.0/1.1"`, `"1.4"`, `"8"`, `"21"` and so on, or `null` for a major below 45.

`info --json` (shortened):

```
$ jarscope info --json guava-33.5.0-jre.jar
{
  "path": "guava-33.5.0-jre.jar",
  "manifest": {
    "Manifest-Version": "1.0",
    "Build-Jdk-Spec": "11",
    …
    "Tool": "Bnd-6.3.1.202206071316"
  },
  "multi_release": true,
  "entries": 2002,
  "classes": 1962,
  "compressed_size": 2610717,
  "uncompressed_size": 6727760,
  "warnings": []
}
```

| Field | Type |
|---|---|
| `path` | string |
| `manifest` | object of strings: every main-section attribute, in file order; `null` without a manifest, `{}` when it can't be read |
| `multi_release` | boolean |
| `entries`, `classes` | number |
| `compressed_size`, `uncompressed_size` | number, in bytes |
| `warnings` | array of strings |

`list --json` (shortened):

```
$ jarscope list --json guava-33.5.0-jre.jar
{
  "path": "guava-33.5.0-jre.jar",
  "entries": [
    "META-INF/",
    "META-INF/LICENSE",
    "META-INF/MANIFEST.MF",
    …
  ]
}
```

`entries` is an array of strings, in the same order as the text output. With
`--classes-only` it is `classes` instead, an array of `{ "name": string, "location":
string or null }`:

```
$ jarscope list --classes-only --json guava-33.5.0-jre.jar
{
  "path": "guava-33.5.0-jre.jar",
  "classes": [
    {
      "name": "com.google.common.annotations.Beta",
      "location": null
    },
    …
    {
      "name": "module-info",
      "location": "META-INF/versions/9"
    }
  ]
}
```

`find --json` (shortened):

```
$ jarscope find --json org.slf4j.Logger ~/.m2
{
  "query": "org.slf4j.Logger",
  "pattern": false,
  "matches": [
    {
      "path": "~/.m2/repository/org/slf4j/slf4j-api/1.7.33/slf4j-api-1.7.33.jar",
      "classes": [
        {
          "name": "org.slf4j.Logger",
          "location": null
        }
      ]
    },
    …
  ],
  "jars": 1004,
  "skipped": 0,
  "warnings": []
}
```

| Field | Type |
|---|---|
| `query` | string, as typed |
| `pattern` | boolean, `true` for a `*` / `**` pattern |
| `matches` | array of `{ "path": string, "classes": [{ "name": string, "location": string or null }] }`, sorted by path |
| `jars` | number of JARs searched |
| `skipped` | number of JARs skipped because they could not be read |
| `warnings` | array of strings |

`classes` is filled for exact names too: it shows which class matched (`Outer$Inner` for
`Outer.Inner`). `location` is `null` for classes at the JAR root, otherwise
`"META-INF/versions/N"`, `"BOOT-INF/classes"` or `"WEB-INF/classes"`. No match gives
`"matches": []` and exit code 1. The time is only in the summary line on stderr.

`mods --json` (shortened):

```
$ jarscope mods --json mods
{
  "path": "mods",
  "loader": "forge",
  "minecraft": "1.16.5",
  "java": {
    "major": 52,
    "java": "8"
  },
  "jars": [
    {
      "path": "mods/Bookshelf-Forge-1.16.5-10.4.33.jar",
      "loader": "forge",
      "metadata": "META-INF/mods.toml",
      "loaders": [
        "forge"
      ],
      "requires": {
        "major": 52,
        "java": "8"
      },
      "mods": [
        {
          "id": "bookshelf",
          "version": "10.4.33",
          "minecraft": "[1.16.5]",
          "java": null,
          "provides": []
        }
      ]
    },
    …
  ],
  "skipped": 0,
  "warnings": [
    "EnchantmentDescriptions-1.16.5-7.1.20.jar is for Minecraft [1.16.4], most mods here are for 1.16.5"
  ]
}
```

| Field | Type |
|---|---|
| `path` | string, the folder as given |
| `loader`, `minecraft` | string, the folder's value (as in the summary line), or `null` when there is none |
| `java` | `{ "major": number, "java": string }`, the folder's Java, or `null` |
| `jars` | array, in the same order as the text rows |
| `jars[].path` | string |
| `jars[].loader`, `jars[].metadata` | string, the loader and file name of the metadata that is shown, or `null` without metadata |
| `jars[].loaders` | array of strings, every loader the JAR has a metadata file for (a `fabric.mod.json` gives `fabric` only; the Quilt rule is not applied here) |
| `jars[].requires` | `{ "major": number, "java": string }` as in `version --json`, or `null` for a JAR with no classes |
| `jars[].mods` | array of `{ "id", "version", "minecraft", "java": string or null, "provides": [string] }`; `minecraft` and `java` are the declared ranges as written |
| `skipped` | number of JARs that could not be read |
| `warnings` | array of strings |

**Stability.** Field names and types won't change. New fields may be added. The text of
errors and warnings is not part of the format.

Examples with [jq](https://jqlang.org/):

```sh
# JARs under the current folder that need a Java newer than 17 (zsh)
for j in **/*.jar; do jarscope version --json "$j"; done | jq -r 'select(.requires.major > 61) | .path'

# the mod ids in a folder that need a Java newer than 17
jarscope mods --json ~/.minecraft/mods | jq -r '.jars[] | select(.requires.major > 61) | .mods[].id'

# just the paths of the JARs that contain a class
jarscope find --json org.slf4j.Logger ~/.m2 | jq -r '.matches[].path'
```

## Performance

Measured on 2026-12-01 on an Apple M4 (10 cores) with
[hyperfine](https://github.com/sharkdp/hyperfine) (`-N --warmup 3`, mean); peak memory is
max RSS. Guava 33.5.0 (1,961 classes):

| Command | Time | Peak memory |
|---|---|---|
| `jarscope version guava.jar` (all classes) | 5.9 ms | 2.03 MiB |
| `jarscope version --json guava.jar` | 5.94 ms | 2.04 MiB |
| `jarscope list guava.jar` | 1.54 ms | 1.96 MiB |
| `jarscope info guava.jar` | 1.42 ms | 1.96 MiB |
| `jarscope find <exact name> guava.jar` | 1.54 ms | 2.47 MiB |
| `unzip -Z1 guava.jar` (list) | 3.3 ms | 2.35 MiB |
| `unzip -v guava.jar` (info) | 5.11 ms | 2.35 MiB |
| `jar tf guava.jar` | 43.9 ms | 41.6 MiB |
| `javap -v` on one class | 146 ms | 72.9 MiB |
| `javap -v` on all 1,961 classes | 1.63 s | ~196 MiB |

On a huge JAR (`gradle-api-9.6.0.jar`, 50,776 entries):

| Command | Time | Peak memory |
|---|---|---|
| `jarscope version` | 15.29 ms | 1.90 MiB |
| `jarscope info` | 3.62 ms | 1.78 MiB |
| `jarscope list` | 25.23 ms | 7.17 MiB |
| `jarscope list --json` | 26.73 ms | 7.17 MiB |
| `jarscope find <missing name>` | 4.24 ms | 2.46 MiB |
| `unzip -Z1` (list) | 57.3 ms | 2.35 MiB |
| `unzip -v` (info) | 103.2 ms | 2.35 MiB |

`version`, `info` and `find` read the central directory one record at a time, so their
memory does not grow with the JAR. `list` keeps the names it has to sort. `--json` costs
nothing measurable on `version`, `info` and `find`; `list --json` writes the names straight
to stdout, so it uses the same memory as `list`.

Finding `org.slf4j.Logger` in the 1,004 JARs of `~/.m2` (9 hits):

| Command | Time | Peak memory |
|---|---|---|
| `jarscope find org.slf4j.Logger ~/.m2` | 27.7 ms | 3.82 MiB |
| `jarscope find --json org.slf4j.Logger ~/.m2` | 27.8 ms | 3.82 MiB |
| `jarscope find --nested org.slf4j.Logger ~/.m2` | 27.9 ms | 3.83 MiB |
| loop of `unzip -Z1` per JAR | 4.05 s | |
| loop of `jar tf` per JAR | 42.4 s | |

`mods` on folders of 40 real mods from Modrinth (measured on 2026-12-02, same setup):

| Command | Time | Peak memory |
|---|---|---|
| `jarscope mods` Fabric 1.21.1 (40 JARs) | 14.3 ms | 7.2 MiB |
| `jarscope mods` Quilt 1.20.1 (40 JARs) | 8.1 ms | 6.9 MiB |
| `jarscope mods` Forge 1.20.1 (40 JARs) | 15.9 ms | 7.1 MiB |
| `jarscope mods` NeoForge 1.21.1 (40 JARs) | 13.7 ms | 7.0 MiB |
| `jarscope mods` Forge 1.12.2 (40 JARs, Replay Mod has 7,466 classes) | 23.4 ms | 7.2 MiB |
| `jarscope mods` Forge 1.16.5 (40 JARs) | 15.3 ms | 7.0 MiB |
| `jarscope mods` all 238 JARs in one folder | 48.0 ms | 8.5 MiB |
| `jarscope mods --json`, same 238 JARs | 48.5 ms | 8.5 MiB |
| `jarscope version` once per JAR, 40-JAR folders | 86 to 116 ms | |

On `~/.gradle` (3,913 JARs among 99k files) `find` takes 0.93 s and 7.7 MiB.

jarscope is faster than `unzip` and uses about the same memory on normal JARs. On huge JARs `info` uses less than `unzip` and `find` about the same; `list` uses more (7.17 vs 2.35 MiB for 50k entries) because it sorts the names.

Checking 1,004 JARs, one process per JAR: `jarscope version` takes 1.77 s; `jar tf` (which
only lists entries) takes 38.9 s.

The release binary is about 1.25 MiB (1,313,792 bytes); the `toml` parser for `mods` adds about 150 KB.

## Roadmap

- Mods inside mods (Fabric `META-INF/jars/`, Forge `META-INF/jarjar/`) and dependency
  checks (missing or too old required mods)
- `dupes`: the same class in several JARs
- Show a class's methods and fields (javap-lite)

## License

MIT
