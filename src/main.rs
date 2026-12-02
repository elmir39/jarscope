use std::io::{self, BufWriter, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use clap::{Parser, Subcommand};
use jarscope::find::{Query, find};
use jarscope::jar::{read_info, read_names, scan_jar};
use jarscope::json::{write_find, write_info, write_list, write_mods, write_version};
use jarscope::mods::{analyze, scan_mods};
use jarscope::render::{
    render_find, render_find_summary, render_info, render_list, render_mods, render_mods_summary,
    render_version,
};

#[derive(Parser)]
#[command(version, about)]
struct Cli {
    #[arg(long, global = true, help = "Print JSON instead of text")]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    #[command(about = "Show the Java version a JAR requires, with a per-version class breakdown")]
    Version {
        #[arg(help = "Path to the JAR file")]
        jar: PathBuf,
    },
    #[command(about = "List the entries of a JAR, one per line, grouped by package")]
    List {
        #[arg(help = "Path to the JAR file")]
        jar: PathBuf,
        #[arg(long, help = "List only classes, as dotted names")]
        classes_only: bool,
    },
    #[command(about = "Show manifest fields, entry counts and sizes of a JAR")]
    Info {
        #[arg(help = "Path to the JAR file")]
        jar: PathBuf,
    },
    #[command(about = "Find which JARs in a folder contain a class")]
    Find {
        #[arg(
            help = "Class name (com.foo.Bar or com/foo/Bar) or pattern ('com.foo.*Service', '**.Logger')"
        )]
        class: String,
        #[arg(help = "Folder to search recursively (or a single JAR)")]
        dir: PathBuf,
        #[arg(
            long,
            help = "Also search JARs inside JARs (META-INF/jars, META-INF/jarjar, BOOT-INF/lib, WEB-INF/lib)"
        )]
        nested: bool,
    },
    #[command(
        about = "List the Minecraft mods in a folder: loader, id, version, Minecraft and Java"
    )]
    Mods {
        #[arg(help = "Mods folder (or a single JAR)")]
        dir: PathBuf,
    },
}

fn write_stdout(text: &str, success: ExitCode) -> ExitCode {
    let mut out = io::stdout().lock();
    stdout_result(
        out.write_all(text.as_bytes()).and_then(|()| out.flush()),
        success,
    )
}

fn stdout_result(result: io::Result<()>, success: ExitCode) -> ExitCode {
    match result {
        Ok(()) => success,
        Err(e) if e.kind() == io::ErrorKind::BrokenPipe => success,
        Err(e) => {
            stderr_line(&format!("error: {e}"));
            ExitCode::from(2)
        }
    }
}

fn write_json(
    write: impl FnOnce(&mut BufWriter<io::StdoutLock<'static>>) -> io::Result<()>,
) -> ExitCode {
    let mut out = BufWriter::new(io::stdout().lock());
    stdout_result(
        write(&mut out).and_then(|()| out.flush()),
        ExitCode::SUCCESS,
    )
}

// eprintln! panics when stderr is closed; find can emit hundreds of lines.
fn stderr_line(line: &str) {
    let _ = writeln!(io::stderr().lock(), "{line}");
}

fn warn_all(path: &std::path::Path, warnings: &[String]) {
    for w in warnings {
        stderr_line(&format!("warning: {}: {w}", path.display()));
    }
}

fn fail(err: &anyhow::Error) -> ExitCode {
    stderr_line(&format!("error: {err:#}"));
    ExitCode::from(2)
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let json = cli.json;
    match cli.command {
        Command::Version { jar } => match scan_jar(&jar) {
            Ok(report) => {
                let code = if json {
                    write_json(|out| write_version(out, &jar, &report))
                } else {
                    write_stdout(&render_version(&report), ExitCode::SUCCESS)
                };
                warn_all(&jar, &report.warnings);
                code
            }
            Err(err) => fail(&err),
        },
        Command::List { jar, classes_only } => match read_names(&jar) {
            Ok(names) => {
                if json {
                    write_json(|out| write_list(out, &jar, &names, classes_only))
                } else {
                    let mut out = BufWriter::new(io::stdout().lock());
                    let result =
                        render_list(&mut out, &names, classes_only).and_then(|()| out.flush());
                    stdout_result(result, ExitCode::SUCCESS)
                }
            }
            Err(err) => fail(&err),
        },
        Command::Info { jar } => match read_info(&jar) {
            Ok(info) => {
                let code = if json {
                    write_json(|out| write_info(out, &jar, &info))
                } else {
                    write_stdout(&render_info(&info), ExitCode::SUCCESS)
                };
                warn_all(&jar, &info.warnings);
                code
            }
            Err(err) => fail(&err),
        },
        Command::Find { class, dir, nested } => {
            let query = match Query::parse(&class) {
                Ok(q) => q,
                Err(err) => return fail(&err),
            };
            let start = Instant::now();
            let report = match find(&dir, &query, nested) {
                Ok(r) => r,
                Err(err) => return fail(&err),
            };
            let elapsed = start.elapsed();
            for w in &report.warnings {
                stderr_line(&format!("warning: {w}"));
            }
            let code = if report.matches.is_empty() {
                ExitCode::from(1)
            } else {
                ExitCode::SUCCESS
            };
            let code = if json {
                let mut out = BufWriter::new(io::stdout().lock());
                let result =
                    write_find(&mut out, &class, &query, &report).and_then(|()| out.flush());
                stdout_result(result, code)
            } else {
                write_stdout(&render_find(&report, &query), code)
            };
            let summary = render_find_summary(&report, elapsed);
            let _ = write!(io::stderr().lock(), "{summary}");
            code
        }
        Command::Mods { dir } => {
            let start = Instant::now();
            let report = match scan_mods(&dir) {
                Ok(scan) => analyze(scan),
                Err(err) => return fail(&err),
            };
            let elapsed = start.elapsed();
            let code = if json {
                write_json(|out| write_mods(out, &dir, &report))
            } else {
                let single = std::fs::metadata(&dir).is_ok_and(|m| m.is_file());
                write_stdout(&render_mods(&report, single), ExitCode::SUCCESS)
            };
            for w in &report.warnings {
                stderr_line(&format!("warning: {w}"));
            }
            let summary = render_mods_summary(&report, elapsed);
            let _ = write!(io::stderr().lock(), "{summary}");
            code
        }
    }
}
