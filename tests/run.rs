//! Runs every `tests/cases/NAME.bl` in a fresh folder with `work/a.txt` ("old") and `work/keep.txt` ("keep").
//! Files beside the script say what is expected: `NAME.out` (stdout), `NAME.rc` (exit code, default 0), `NAME.err`
//! (stderr, only compared when the file exists), `NAME.after` (a dump of `work/` after the run, only when it exists),
//! `NAME.flags` (extra arguments for `bleed run`).

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn dump(root: &Path, dir: &Path, out: &mut String) {
    let mut names: Vec<_> = fs::read_dir(dir).unwrap().map(|e| e.unwrap().path()).collect();
    names.sort();
    for p in names {
        let rel = p.strip_prefix(root).unwrap().display().to_string();
        if p.is_dir() {
            out.push_str(&format!("== {rel}/\n"));
            dump(root, &p, out);
        } else {
            out.push_str(&format!("== {rel}\n{}", fs::read_to_string(&p).unwrap()));
        }
    }
}

fn read(p: &Path) -> Option<String> {
    fs::read_to_string(p).ok()
}

fn run_case(script: &Path) -> Result<(), String> {
    let name = script.file_stem().unwrap().to_string_lossy().into_owned();
    let dir = std::env::temp_dir().join(format!("bleed-case-{name}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(dir.join("work")).unwrap();
    fs::write(dir.join("work/a.txt"), "old\n").unwrap();
    fs::write(dir.join("work/keep.txt"), "keep\n").unwrap();
    fs::copy(script, dir.join(format!("{name}.bl"))).unwrap();

    let mut args = vec!["run".to_string()];
    if let Some(f) = read(&script.with_extension("flags")) {
        args.extend(f.split_whitespace().map(String::from));
    }
    args.push(format!("{name}.bl"));
    let o = Command::new(env!("CARGO_BIN_EXE_bleed")).args(&args).current_dir(&dir).output().unwrap();

    let mut bad = Vec::new();
    let stdout = String::from_utf8_lossy(&o.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&o.stderr).into_owned();
    let want_out = read(&script.with_extension("out")).unwrap_or_default();
    if stdout != want_out {
        bad.push(format!("stdout\n--- want\n{want_out}--- got\n{stdout}"));
    }
    let want_rc: i32 = read(&script.with_extension("rc")).map_or(0, |s| s.trim().parse().unwrap());
    if o.status.code() != Some(want_rc) {
        bad.push(format!("exit code: want {want_rc}, got {:?}\nstderr: {stderr}", o.status.code()));
    }
    if let Some(want) = read(&script.with_extension("err")).filter(|w| *w != stderr) {
        bad.push(format!("stderr\n--- want\n{want}--- got\n{stderr}"));
    }
    if let Some(want) = read(&script.with_extension("after")) {
        let mut got = String::new();
        dump(&dir, &dir.join("work"), &mut got);
        if got != want {
            bad.push(format!("work/ after the run\n--- want\n{want}--- got\n{got}"));
        }
    }
    let _ = fs::remove_dir_all(&dir);
    if bad.is_empty() { Ok(()) } else { Err(format!("{name}:\n{}", bad.join("\n"))) }
}

#[test]
fn all_cases() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/cases");
    let mut scripts: Vec<_> = fs::read_dir(&root).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|e| e == "bl")).collect();
    scripts.sort();
    assert!(scripts.len() >= 20, "only {} cases found in {}", scripts.len(), root.display());
    let failed: Vec<String> = scripts.iter().filter_map(|s| run_case(s).err()).collect();
    assert!(failed.is_empty(), "{} of {} cases failed:\n\n{}", failed.len(), scripts.len(), failed.join("\n\n"));
}
