# jarscope

Fast JAR inspector for the command line. Answers questions about Java JAR files
instantly, without starting a JVM: what Java a JAR needs, what is inside it, and which
JAR in a whole folder contains a class.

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

**Stability.** Field names and types won't change. New fields may be added. The text of
errors and warnings is not part of the format.

Examples with [jq](https://jqlang.org/):

```sh
# JARs under the current folder that need a Java newer than 17 (zsh)
for j in **/*.jar; do jarscope version --json "$j"; done | jq -r 'select(.requires.major > 61) | .path'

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

On `~/.gradle` (3,913 JARs among 99k files) `find` takes 0.93 s and 7.7 MiB.

jarscope is faster than `unzip` and uses about the same memory on normal JARs. On huge JARs `info` uses less than `unzip` and `find` about the same; `list` uses more (7.17 vs 2.35 MiB for 50k entries) because it sorts the names.

Checking 1,004 JARs, one process per JAR: `jarscope version` takes 1.77 s; `jar tf` (which
only lists entries) takes 38.9 s.

The release binary is about 0.95 MiB (999,344 bytes).

## Roadmap

- Minecraft mod metadata (Fabric, Quilt, Forge, NeoForge)

## License

MIT
