//! The generated C made into a program by the C compiler on this machine.

use std::path::{Path, PathBuf};

use crate::ast::Program;
use crate::native_build::{detect_toolchain, run_with_path};

/// What was built: the program's size, and the compiler that made it.
pub struct Built {
    pub compiler: String,
    pub bytes: u64,
}

/// Write the C of a checked program beside where the program goes, `out`, as
/// one file any C compiler with GNU's extensions builds.
pub fn write_c(program: &Program, out: &Path) -> Result<PathBuf, String> {
    let code = super::to_c(program).map_err(|missing| {
        let mut lines = vec![
            "this program uses what a built program does not have yet; `fgx run` runs it:"
                .to_string(),
        ];
        lines.extend(missing.into_iter().map(|what| format!("  - {what}")));
        lines.join("\n")
    })?;
    if let Some(folder) = out.parent().filter(|folder| !folder.as_os_str().is_empty()) {
        std::fs::create_dir_all(folder)
            .map_err(|error| format!("cannot make {}: {error}", folder.display()))?;
    }
    let source = out.with_extension("c");
    if source.exists() && !is_ours(&source) {
        return Err(format!(
            "{} is there already and was not made by `fgx build`; choose another `--out`",
            source.display()
        ));
    }
    std::fs::write(&source, code)
        .map_err(|error| format!("cannot write {}: {error}", source.display()))?;
    Ok(source)
}

/// Build a checked program as an executable at `out`.
pub fn build(program: &Program, out: &Path) -> Result<Built, String> {
    let (command, compiler) = compiler()?;
    let source = write_c(program, out)?;
    let mut argv = command;
    argv.extend(FLAGS.iter().map(|flag| flag.to_string()));
    argv.extend([
        source.display().to_string(),
        "-o".to_string(),
        out.display().to_string(),
        "-lm".to_string(),
    ]);
    if cfg!(windows) {
        // Room for calls within calls, as other systems give.
        argv.extend(["-lshell32".to_string(), "-Wl,--stack,67108864".to_string()]);
    }
    let run = run_with_path(&argv, None);
    let _ = std::fs::remove_file(&source);
    let run = run.map_err(|error| format!("cannot start {}: {error}", argv[0]))?;
    if !run.status.success() {
        let said = String::from_utf8_lossy(&run.stderr);
        let said = said.lines().take(20).collect::<Vec<_>>().join("\n");
        return Err(format!(
            "{compiler} did not accept the generated C:\n{said}"
        ));
    }
    let bytes = std::fs::metadata(out)
        .map_err(|error| format!("cannot find {} after building it: {error}", out.display()))?
        .len();
    Ok(Built { compiler, bytes })
}

/// Results are the same everywhere, so a product and a sum are not made one
/// operation where the processor could.
const FLAGS: &[&str] = &["-std=gnu11", "-O2", "-ffp-contract=off", "-w"];

/// Whether a C file was written here before.
fn is_ours(source: &Path) -> bool {
    std::fs::read_to_string(source).is_ok_and(|text| {
        text.starts_with("/* The runtime of a program built by `fgx build --exe`.")
    })
}

/// The host's C compiler, or Zig's.
fn compiler() -> Result<(Vec<String>, String), String> {
    if let Some(found) = detect_toolchain() {
        return Ok((vec![found.name.clone()], found.version));
    }
    let zig = ["zig".to_string(), "version".to_string()];
    match run_with_path(&zig, None) {
        Ok(run) if run.status.success() => {
            let version = String::from_utf8_lossy(&run.stdout).trim().to_string();
            Ok((
                vec!["zig".to_string(), "cc".to_string()],
                format!("zig cc {version}"),
            ))
        }
        _ => Err("building a program needs a C compiler, and none was found: install gcc, clang, or zig, or name one in the CC environment variable".to_string()),
    }
}
