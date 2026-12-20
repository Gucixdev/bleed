//! Starting programs: pipelines, redirects and `&&` / `||` lists. Nothing here decides what a failure means; it only
//! reports exit statuses (the rule lives in `eval.rs`).

use crate::ast::*;
use crate::eval::{Env, Rt};
use std::fs::{File, OpenOptions};
use std::os::unix::process::ExitStatusExt;
use std::process::{Child, ChildStdout, Command as Proc, ExitStatus, Stdio};

pub struct Out {
    pub status: i32,
    /// False when the last pipeline of the list was skipped (`false && x`): its status is then not a failure.
    pub last_ran: bool,
    pub stdout: String,
    pub stderr: String,
}

fn code(s: ExitStatus) -> i32 {
    s.code().unwrap_or_else(|| 128 + s.signal().unwrap_or(0))
}

fn text(b: &[u8]) -> String {
    String::from_utf8_lossy(b).into_owned()
}

/// Run `a | b && c || d`. With `capture`, stdout of every pipeline run is collected, and so is the stderr of the last.
pub fn run_and_or(rt: &mut Rt, env: &Env, ao: &AndOr, capture: bool) -> Result<Out, String> {
    let mut out = Out { status: 0, last_ran: true, stdout: String::new(), stderr: String::new() };
    let step = |rt: &mut Rt, p: &Pipeline, out: &mut Out| -> Result<(), String> {
        let (status, so, se) = run_pipeline(rt, env, p, capture)?;
        out.status = status;
        if !out.stdout.is_empty() && !so.is_empty() {
            out.stdout.push('\n');
        }
        out.stdout.push_str(&so);
        out.stderr = se;
        Ok(())
    };
    step(rt, &ao.first, &mut out)?;
    for (conn, p) in &ao.rest {
        let skip = match conn {
            Conn::And => out.status != 0,
            Conn::Or => out.status == 0,
        };
        out.last_ran = !skip;
        if !skip {
            step(rt, p, &mut out)?;
        }
    }
    Ok(out)
}

/// A started pipeline, so that a later failure can stop what already runs.
struct Started(Vec<Child>);

impl Started {
    fn stop(mut self) {
        for c in &mut self.0 {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

fn open_out(rt: &mut Rt, target: &str, append: bool) -> Result<File, String> {
    let mut o = OpenOptions::new();
    o.write(true).create(true);
    if append {
        o.append(true);
    } else {
        o.truncate(true);
    }
    if target == "/dev/null" {
        return o.open(target).map_err(|e| format!("cannot open {target}: {e}"));
    }
    let path = rt.check_path(target)?;
    let undo = rt.journal.snapshot(&path, true)?;
    rt.record(undo);
    o.open(&path).map_err(|e| format!("cannot open {target}: {e}"))
}

fn run_pipeline(rt: &mut Rt, env: &Env, p: &Pipeline, capture: bool) -> Result<(i32, String, String), String> {
    let mut started = Started(Vec::new());
    match spawn_all(rt, env, p, capture, &mut started) {
        Ok(()) => finish(started, capture),
        Err(e) => {
            started.stop();
            Err(e)
        }
    }
}

fn spawn_all(rt: &mut Rt, env: &Env, p: &Pipeline, capture: bool, started: &mut Started) -> Result<(), String> {
    let n = p.cmds.len();
    let mut prev: Option<ChildStdout> = None;
    for (i, c) in p.cmds.iter().enumerate() {
        let last = i + 1 == n;
        let words = c.words.iter().map(|w| env.expand(w)).collect::<Result<Vec<_>, _>>()?;
        let mut pc = Proc::new(&words[0]);
        pc.args(&words[1..]);
        let (mut fin, mut fout, mut ferr) = (None, None, None);
        for r in &c.redirs {
            let t = env.expand(&r.target)?;
            match r.kind {
                RedirKind::In => fin = Some(File::open(&t).map_err(|e| format!("cannot open {t}: {e}"))?),
                RedirKind::Out => fout = Some(open_out(rt, &t, false)?),
                RedirKind::Append => fout = Some(open_out(rt, &t, true)?),
                RedirKind::Err => ferr = Some(open_out(rt, &t, false)?),
            }
        }
        match (fin, prev.take()) {
            (Some(f), _) => pc.stdin(f),
            (None, Some(o)) => pc.stdin(Stdio::from(o)),
            (None, None) if i == 0 => pc.stdin(Stdio::inherit()),
            (None, None) => pc.stdin(Stdio::null()),
        };
        let piped_out = fout.is_none() && (!last || capture);
        match fout {
            Some(f) => pc.stdout(f),
            None if piped_out => pc.stdout(Stdio::piped()),
            None => pc.stdout(Stdio::inherit()),
        };
        match ferr {
            Some(f) => pc.stderr(f),
            None if last && capture => pc.stderr(Stdio::piped()),
            None => pc.stderr(Stdio::inherit()),
        };
        let mut child = pc.spawn().map_err(|e| format!("cannot start '{}': {e}", words[0]))?;
        if piped_out && !last {
            prev = child.stdout.take();
        }
        started.0.push(child);
    }
    Ok(())
}

/// Wait for all. The status is that of the right-most command that failed (`pipefail`, always on).
fn finish(started: Started, capture: bool) -> Result<(i32, String, String), String> {
    let mut children = started.0;
    let Some(last) = children.pop() else { return Ok((0, String::new(), String::new())) };
    let mut statuses = Vec::new();
    for mut c in children {
        statuses.push(c.wait().map(code).map_err(|e| format!("wait failed: {e}"))?);
    }
    let (st, so, se) = if capture {
        let o = last.wait_with_output().map_err(|e| format!("wait failed: {e}"))?;
        let so = text(&o.stdout);
        (code(o.status), so.trim_end_matches('\n').to_string(), text(&o.stderr))
    } else {
        let mut last = last;
        (code(last.wait().map_err(|e| format!("wait failed: {e}"))?), String::new(), String::new())
    };
    statuses.push(st);
    let status = statuses.iter().rev().find(|s| **s != 0).copied().unwrap_or(0);
    Ok((status, so, se))
}
