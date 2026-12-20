//! bleed: a shell where a script is one transaction. See README.md.

mod ast;
mod check;
mod eval;
mod exec;
mod journal;
mod parse;

use std::process::ExitCode;

const USAGE: &str = "usage: bleed run [--allow-irreversible] FILE\n       bleed check FILE\n\n\
exit codes: 0 done, 1 failed and rolled back, 2 the script was refused (syntax or checker), 3 failed and the rollback is incomplete";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let code = match args.iter().map(String::as_str).collect::<Vec<_>>().as_slice() {
        ["run", "--allow-irreversible", file] => go(file, true, true),
        ["run", file] => go(file, true, false),
        ["check", file] => go(file, false, false),
        ["--version"] => {
            println!("bleed {}", env!("CARGO_PKG_VERSION"));
            0
        }
        ["--help" | "-h" | "help"] => {
            println!("{USAGE}");
            0
        }
        _ => {
            eprintln!("{USAGE}");
            2
        }
    };
    ExitCode::from(code)
}

/// Read, parse and check FILE; then run it when `execute` is set.
fn go(file: &str, execute: bool, allow_irreversible: bool) -> u8 {
    let src = match std::fs::read_to_string(file) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("bleed: cannot read {file}: {e}");
            return 2;
        }
    };
    let prog = match parse::parse(&src) {
        Ok(p) => p,
        Err(d) => {
            eprintln!("{file}:{}:{}: {}", d.pos.line, d.pos.col, d.msg);
            return 2;
        }
    };
    let cwd = match std::env::current_dir() {
        Ok(c) => c,
        Err(e) => {
            eprintln!("bleed: no current folder: {e}");
            return 2;
        }
    };
    let report = check::check(&prog, &cwd);
    for d in &report.diags {
        eprintln!("{file}:{}:{}: {}", d.pos.line, d.pos.col, d.msg);
    }
    if !report.diags.is_empty() {
        eprintln!("bleed: {} problem(s); nothing was run", report.diags.len());
        return 2;
    }
    if !report.irreversible.is_empty() {
        eprintln!("bleed: steps that cannot be undone:");
        for (pos, name, why) in &report.irreversible {
            eprintln!("  {file}:{}: \"{name}\": {why}", pos.line);
        }
        if execute && !allow_irreversible {
            eprintln!("bleed: refused; run again with --allow-irreversible if that is meant");
            return 2;
        }
    }
    if !execute {
        println!("{file}: ok");
        return 0;
    }
    eval::run(&prog, &cwd) as u8
}
