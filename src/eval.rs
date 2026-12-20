//! Runs a checked script as one transaction: steps are done in order, and if anything fails, what was done is undone in
//! reverse. The rules (the failure rule, what `undo` sees) are written in README.md, "v0, edition 1".

use crate::ast::*;
use crate::exec;
use crate::journal::{FsUndo, Journal, resolve};
use std::collections::HashMap;
use std::fmt;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Int(i64),
    Str(String),
    Bool(bool),
    Unit,
    Ok(Box<Value>),
    Err(Box<Value>),
    Some(Box<Value>),
    None,
}

impl Value {
    fn kind(&self) -> &'static str {
        match self {
            Value::Int(_) => "Int",
            Value::Str(_) => "Str",
            Value::Bool(_) => "Bool",
            Value::Unit => "Unit",
            Value::Ok(_) => "Ok",
            Value::Err(_) => "Err",
            Value::Some(_) => "Some",
            Value::None => "None",
        }
    }
    fn word(&self) -> Result<String, String> {
        match self {
            Value::Int(_) | Value::Str(_) | Value::Bool(_) => Ok(self.to_string()),
            v => Err(format!("a {} cannot be put into text; take it apart with `case` first", v.kind())),
        }
    }
    fn ok(v: Value) -> Value {
        Value::Ok(Box::new(v))
    }
    fn err(msg: impl Into<String>) -> Value {
        Value::Err(Box::new(Value::Str(msg.into())))
    }
}

impl fmt::Display for Value {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::Str(s) => write!(f, "{s}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Unit => write!(f, "()"),
            Value::Ok(v) => write!(f, "Ok({v})"),
            Value::Err(v) => write!(f, "Err({v})"),
            Value::Some(v) => write!(f, "Some({v})"),
            Value::None => write!(f, "None"),
        }
    }
}

#[derive(Clone)]
pub struct Env {
    scopes: Vec<HashMap<String, (Value, bool)>>,
}

impl Env {
    fn new() -> Env {
        Env { scopes: vec![HashMap::new()] }
    }
    fn push(&mut self) {
        self.scopes.push(HashMap::new());
    }
    fn pop(&mut self) {
        self.scopes.pop();
    }
    fn declare(&mut self, name: &str, v: Value, mutable: bool) {
        if let Some(s) = self.scopes.last_mut() {
            s.insert(name.to_string(), (v, mutable));
        }
    }
    fn get(&self, name: &str) -> Option<&Value> {
        self.scopes.iter().rev().find_map(|s| s.get(name)).map(|(v, _)| v)
    }
    fn assign(&mut self, name: &str, v: Value) -> Result<(), String> {
        match self.scopes.iter_mut().rev().find_map(|s| s.get_mut(name)) {
            Some((_, false)) => Err(format!("'{name}' is not mutable")),
            Some(slot) => {
                slot.0 = v;
                Ok(())
            }
            None => Err(format!("unknown variable '{name}'")),
        }
    }
    /// A string or command word with its `$name` parts filled in.
    pub fn expand(&self, w: &[Part]) -> Result<String, String> {
        let mut out = String::new();
        for p in w {
            match p {
                Part::Lit(s) => out.push_str(s),
                Part::Var(n, _) => {
                    let v = self.get(n).ok_or_else(|| format!("unknown variable '{n}'"))?;
                    out.push_str(&v.word()?);
                }
            }
        }
        Ok(out)
    }
}

/// What a run needs besides variables.
pub struct Rt {
    pub journal: Journal,
    scopes: Vec<PathBuf>,
    cwd: PathBuf,
    jdir: PathBuf,
    /// The file changes of the step that is running now. `None` outside a step and inside `undo` blocks.
    rec: Option<Vec<FsUndo>>,
}

impl Rt {
    pub fn record(&mut self, u: FsUndo) {
        if let Some(v) = &mut self.rec {
            v.push(u);
        }
    }
    /// The real path of something a script wants to change: it must be inside a scope, and not in the journal.
    pub fn check_path(&self, s: &str) -> Result<PathBuf, String> {
        let r = resolve(Path::new(s), &self.cwd);
        if r.starts_with(&self.jdir) {
            return Err(format!("'{s}' is the journal; scripts may not touch it"));
        }
        if !self.scopes.iter().any(|sc| r.starts_with(sc)) {
            return Err(format!("'{s}' is outside every scope"));
        }
        Ok(r)
    }
}

struct Fail {
    pos: Option<Pos>,
    msg: String,
}

impl From<&str> for Fail {
    fn from(msg: &str) -> Fail {
        Fail { pos: None, msg: msg.to_string() }
    }
}

impl From<String> for Fail {
    fn from(msg: String) -> Fail {
        Fail { pos: None, msg }
    }
}

type R<T> = Result<T, Fail>;

struct Done {
    name: String,
    undo: Option<(Vec<Stmt>, Env)>,
    fs: Vec<FsUndo>,
}

struct Interp {
    rt: Rt,
    env: Env,
    done: Vec<Done>,
}

/// Exit codes: 0 done, 1 failed and rolled back, 3 failed and the rollback itself failed somewhere.
pub fn run(prog: &[Stmt], cwd: &Path) -> i32 {
    let scopes = prog
        .iter()
        .filter_map(|s| match &s.kind {
            StmtKind::Scope(p) => Some(resolve(Path::new(p), cwd)),
            _ => None,
        })
        .collect();
    let journal = Journal::new(cwd);
    let jdir = resolve(&cwd.join(".bleed"), cwd);
    let mut it = Interp { rt: Rt { journal, scopes, cwd: cwd.to_path_buf(), jdir, rec: None }, env: Env::new(), done: Vec::new() };
    for s in prog {
        let (res, failing) = match &s.kind {
            StmtKind::Step { name, body, undo, .. } => {
                let (r, d) = it.step(name, body, undo.as_deref());
                (r.map_err(|mut f| {
                    f.pos.get_or_insert(s.pos);
                    f
                }), Some(d))
            }
            _ => (it.stmt(s), None),
        };
        match res {
            Ok(()) => it.done.extend(failing),
            Err(f) => {
                match f.pos {
                    Some(p) => eprintln!("bleed: line {}: {}", p.line, f.msg),
                    None => eprintln!("bleed: {}", f.msg),
                }
                let bad = it.rollback(failing);
                return if bad == 0 { 1 } else { 3 };
            }
        }
    }
    if it.rt.journal.used() {
        eprintln!("bleed: replaced and removed files are kept in {}", it.rt.journal.root().display());
    }
    0
}

impl Interp {
    fn step(&mut self, name: &str, body: &[Stmt], undo: Option<&[Stmt]>) -> (R<()>, Done) {
        let snap = undo.map(|u| (u.to_vec(), self.env.clone()));
        self.rt.rec = Some(Vec::new());
        let r = self.block(body);
        let fs = self.rt.rec.take().unwrap_or_default();
        (r, Done { name: name.to_string(), undo: snap, fs })
    }

    /// Undo the failing step (if any) and then every finished one, newest first. Returns how many undos failed.
    fn rollback(&mut self, failing: Option<Done>) -> usize {
        let all: Vec<Done> = failing.into_iter().chain(std::mem::take(&mut self.done).into_iter().rev()).collect();
        let mut bad = 0;
        self.rt.rec = None;
        for d in all {
            eprintln!("bleed: undoing step \"{}\"", d.name);
            if let Some((stmts, env)) = &d.undo {
                let saved = std::mem::replace(&mut self.env, env.clone());
                if let Err(f) = self.block(stmts) {
                    eprintln!("bleed: undo of step \"{}\" failed: {}", d.name, f.msg);
                    bad += 1;
                }
                self.env = saved;
            }
            for u in d.fs.iter().rev() {
                if let Err(e) = self.rt.journal.undo(u) {
                    eprintln!("bleed: undo of step \"{}\" failed: {e}", d.name);
                    bad += 1;
                }
            }
        }
        if bad == 0 {
            eprintln!("bleed: rolled back");
        } else {
            eprintln!("bleed: rollback is incomplete: {bad} undo(s) failed; look at what is left before running again");
        }
        bad
    }

    fn block(&mut self, list: &[Stmt]) -> R<()> {
        self.env.push();
        let r = list.iter().try_for_each(|s| self.stmt(s));
        self.env.pop();
        r
    }

    fn stmt(&mut self, s: &Stmt) -> R<()> {
        self.stmt_inner(s).map_err(|mut f| {
            f.pos.get_or_insert(s.pos);
            f
        })
    }

    fn stmt_inner(&mut self, s: &Stmt) -> R<()> {
        match &s.kind {
            StmtKind::Edition(_) | StmtKind::Use { .. } | StmtKind::Scope(_) => Ok(()),
            StmtKind::Let { name, mutable, init } => {
                let v = self.eval(init)?;
                self.env.declare(name, v, *mutable);
                Ok(())
            }
            StmtKind::Assign { name, value } => {
                let v = self.eval(value)?;
                Ok(self.env.assign(name, v)?)
            }
            StmtKind::Step { .. } => Err("a step cannot be inside another step".to_string().into()),
            StmtKind::If { cond, then, els } => {
                if self.cond(cond)? {
                    self.block(then)
                } else if let Some(e) = els {
                    self.block(e)
                } else {
                    Ok(())
                }
            }
            StmtKind::Expr(e) => match self.eval(e)? {
                Value::Err(x) => Err(format!("unhandled error: {x}").into()),
                _ => Ok(()),
            },
            StmtKind::Cmd(ao) => {
                let o = exec::run_and_or(&mut self.rt, &self.env, ao, false)?;
                if o.status != 0 && o.last_ran {
                    return Err(format!("command failed with exit status {}", o.status).into());
                }
                Ok(())
            }
        }
    }

    fn cond(&mut self, e: &Expr) -> R<bool> {
        match self.eval(e)? {
            Value::Bool(b) => Ok(b),
            v => Err(format!("a condition must be Bool, this is {}", v.kind()).into()),
        }
    }

    fn eval(&mut self, e: &Expr) -> R<Value> {
        Ok(match e {
            Expr::Int(n) => Value::Int(*n),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Str(parts) => Value::Str(self.env.expand(parts)?),
            Expr::Var(n, _) => self.env.get(n).cloned().ok_or_else(|| format!("unknown variable '{n}'"))?,
            Expr::Ok(x) => Value::Ok(Box::new(self.eval(x)?)),
            Expr::Err(x) => Value::Err(Box::new(self.eval(x)?)),
            Expr::Some(x) => Value::Some(Box::new(self.eval(x)?)),
            Expr::None => Value::None,
            Expr::Not(x) => match self.eval(x)? {
                Value::Bool(b) => Value::Bool(!b),
                v => return Err(format!("'!' needs Bool, this is {}", v.kind()).into()),
            },
            Expr::Neg(x) => match self.eval(x)? {
                Value::Int(n) => Value::Int(n.checked_neg().ok_or("integer overflow")?),
                v => return Err(format!("'-' needs Int, this is {}", v.kind()).into()),
            },
            Expr::Bin(BinOp::And, a, b, _) => {
                let l = self.cond(a)?;
                Value::Bool(l && self.cond(b)?)
            }
            Expr::Bin(BinOp::Or, a, b, _) => {
                let l = self.cond(a)?;
                Value::Bool(l || self.cond(b)?)
            }
            Expr::Bin(op, a, b, pos) => {
                let (l, r) = (self.eval(a)?, self.eval(b)?);
                bin(*op, l, r).map_err(|m| Fail { pos: Some(*pos), msg: m })?
            }
            Expr::If(c, a, b) => {
                if self.cond(c)? { self.eval(a)? } else { self.eval(b)? }
            }
            Expr::Case(scrut, arms, _) => {
                let v = self.eval(scrut)?;
                for arm in arms {
                    if let Some(binds) = matches(&arm.pat, &v) {
                        self.env.push();
                        for (n, x) in binds {
                            self.env.declare(&n, x, false);
                        }
                        let r = match &arm.body {
                            Body::Expr(x) => self.eval(x),
                            Body::Block(b) => self.block(b).map(|()| Value::Unit),
                        };
                        self.env.pop();
                        return r;
                    }
                }
                return Err(format!("no arm of the case fits {}", v.kind()).into());
            }
            Expr::Call(name, args, pos) => {
                let mut vals = Vec::new();
                for a in args {
                    vals.push(self.eval(a)?);
                }
                self.call(name, vals).map_err(|mut f| {
                    f.pos.get_or_insert(*pos);
                    f
                })?
            }
            Expr::Run(ao, _) => {
                let o = exec::run_and_or(&mut self.rt, &self.env, ao, true)?;
                if o.status == 0 || !o.last_ran {
                    Value::ok(Value::Str(o.stdout))
                } else if o.stderr.trim().is_empty() {
                    Value::err(format!("exit {}", o.status))
                } else {
                    Value::err(format!("exit {}: {}", o.status, o.stderr.trim()))
                }
            }
        })
    }

    fn call(&mut self, name: &str, a: Vec<Value>) -> R<Value> {
        let s = |i: usize| -> Result<String, String> {
            match a.get(i) {
                Some(Value::Str(s)) => Ok(s.clone()),
                Some(v) => Err(format!("{name} needs Str, this is {}", v.kind())),
                None => Err(format!("{name} is missing an argument")),
            }
        };
        Ok(match name {
            "say" => {
                let mut out = std::io::stdout();
                let _ = writeln!(out, "{}", a[0]);
                let _ = out.flush();
                Value::Unit
            }
            "len" => Value::Int(s(0)?.chars().count() as i64),
            "int" => match s(0)?.trim().parse::<i64>() {
                Ok(n) => Value::Some(Box::new(Value::Int(n))),
                Err(_) => Value::None,
            },
            "env" => match std::env::var(s(0)?) {
                Ok(v) => Value::Some(Box::new(Value::Str(v))),
                Err(_) => Value::None,
            },
            "fs.exists" => Value::Bool(Path::new(&s(0)?).exists()),
            "fs.read" => match fs::read_to_string(s(0)?) {
                Ok(t) => Value::ok(Value::Str(t)),
                Err(e) => Value::err(e.to_string()),
            },
            "fs.write" => {
                let p = self.rt.check_path(&s(0)?)?;
                let text = a[1].word()?;
                match write_file(&mut self.rt.journal, &p, &text) {
                    Ok(u) => {
                        self.rt.record(u);
                        Value::ok(Value::Unit)
                    }
                    Err(e) => Value::err(e),
                }
            }
            "fs.remove" => {
                let p = self.rt.check_path(&s(0)?)?;
                match self.rt.journal.remove(&p) {
                    Ok(u) => {
                        self.rt.record(u);
                        Value::ok(Value::Unit)
                    }
                    Err(e) => Value::err(e),
                }
            }
            "fs.mkdir" => {
                let p = self.rt.check_path(&s(0)?)?;
                match self.rt.journal.mkdir(&p) {
                    Ok(u) => {
                        if let Some(u) = u {
                            self.rt.record(u);
                        }
                        Value::ok(Value::Unit)
                    }
                    Err(e) => Value::err(e),
                }
            }
            _ => return Err(format!("unknown function '{name}'").into()),
        })
    }
}

/// Replace a file by writing a new one beside it and renaming it over: readers see the old or the new, never half.
fn write_file(j: &mut Journal, path: &Path, text: &str) -> Result<FsUndo, String> {
    let undo = j.snapshot(path, false)?;
    let name = path.file_name().map_or_else(String::new, |n| n.to_string_lossy().into_owned());
    let tmp = path.with_file_name(format!("{name}.bleed-tmp"));
    let res = (|| -> std::io::Result<()> {
        let mut f = fs::OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(text.as_bytes())?;
        f.sync_all()?;
        if let Ok(m) = fs::metadata(path) {
            fs::set_permissions(&tmp, m.permissions())?;
        }
        fs::rename(&tmp, path)
    })();
    match res {
        Ok(()) => Ok(undo),
        Err(e) => {
            // `tmp` was made by this call and holds only what this call wrote.
            if e.kind() != std::io::ErrorKind::AlreadyExists {
                let _ = fs::remove_file(&tmp);
            }
            Err(format!("cannot write {}: {e}", path.display()))
        }
    }
}

fn matches(p: &Pat, v: &Value) -> Option<Vec<(String, Value)>> {
    let inner = |b: &Option<String>, x: &Value| Some(b.iter().map(|n| (n.clone(), x.clone())).collect());
    match (p, v) {
        (Pat::Wild, _) => Some(Vec::new()),
        (Pat::Bind(n), v) => Some(vec![(n.clone(), v.clone())]),
        (Pat::Ok(b), Value::Ok(x)) | (Pat::Err(b), Value::Err(x)) | (Pat::Some(b), Value::Some(x)) => inner(b, x),
        (Pat::None, Value::None) => Some(Vec::new()),
        (Pat::Int(a), Value::Int(b)) if a == b => Some(Vec::new()),
        (Pat::Str(a), Value::Str(b)) if a == b => Some(Vec::new()),
        (Pat::Bool(a), Value::Bool(b)) if a == b => Some(Vec::new()),
        _ => None,
    }
}

fn bin(op: BinOp, l: Value, r: Value) -> Result<Value, String> {
    use BinOp::*;
    use Value::{Bool, Int, Str};
    if matches!(op, Eq | Ne) {
        if std::mem::discriminant(&l) != std::mem::discriminant(&r) {
            return Err(format!("cannot compare {} with {}", l.kind(), r.kind()));
        }
        return Ok(Bool((l == r) == (op == Eq)));
    }
    Ok(match (op, &l, &r) {
        (Add, Int(a), Int(b)) => Int(a.checked_add(*b).ok_or("integer overflow")?),
        (Sub, Int(a), Int(b)) => Int(a.checked_sub(*b).ok_or("integer overflow")?),
        (Mul, Int(a), Int(b)) => Int(a.checked_mul(*b).ok_or("integer overflow")?),
        (Div | Rem, Int(_), Int(0)) => return Err("division by zero".into()),
        (Div, Int(a), Int(b)) => Int(a.checked_div(*b).ok_or("integer overflow")?),
        (Rem, Int(a), Int(b)) => Int(a.checked_rem(*b).ok_or("integer overflow")?),
        (Add, Str(a), Str(b)) => Str(format!("{a}{b}")),
        (Lt, Int(a), Int(b)) => Bool(a < b),
        (Le, Int(a), Int(b)) => Bool(a <= b),
        (Gt, Int(a), Int(b)) => Bool(a > b),
        (Ge, Int(a), Int(b)) => Bool(a >= b),
        (Lt, Str(a), Str(b)) => Bool(a < b),
        (Le, Str(a), Str(b)) => Bool(a <= b),
        (Gt, Str(a), Str(b)) => Bool(a > b),
        (Ge, Str(a), Str(b)) => Bool(a >= b),
        _ => return Err(format!("{op:?} does not work on {} and {}", l.kind(), r.kind())),
    })
}
