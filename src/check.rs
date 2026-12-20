//! The checker: everything that can be known before a script starts. A script with one problem here does not run at all.

use crate::ast::*;
use crate::journal::resolve;
use std::collections::HashMap;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

pub struct Report {
    pub diags: Vec<Diag>,
    /// Steps that cannot be undone and say so: (where, step name, reason).
    pub irreversible: Vec<(Pos, String, String)>,
}

/// Name, number of arguments, and what it does to the world.
pub const BUILTINS: &[(&str, usize, Effect)] = &[
    ("fs.write", 2, Effect::Journaled),
    ("fs.read", 1, Effect::None),
    ("fs.remove", 1, Effect::Journaled),
    ("fs.mkdir", 1, Effect::Journaled),
    ("fs.exists", 1, Effect::None),
    ("len", 1, Effect::None),
    ("int", 1, Effect::None),
    ("env", 1, Effect::None),
    ("say", 1, Effect::None),
];

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Effect {
    None,
    /// Changes files, and the journal can put them back.
    Journaled,
    /// A program with effects: only an `undo` block (or `irreversible`) can answer for it.
    External,
}

#[derive(Clone, Copy)]
enum Ctx {
    Top,
    Step { undo: bool, irreversible: bool },
    Undo,
}

struct Checker {
    cmds: HashMap<String, bool>,
    scopes: Vec<PathBuf>,
    cwd: PathBuf,
    vars: Vec<HashMap<String, bool>>,
    ctx: Ctx,
    diags: Vec<Diag>,
    irreversible: Vec<(Pos, String, String)>,
}

pub fn check(prog: &[Stmt], cwd: &Path) -> Report {
    let mut c = Checker {
        cmds: HashMap::new(),
        scopes: Vec::new(),
        cwd: cwd.to_path_buf(),
        vars: vec![HashMap::new()],
        ctx: Ctx::Top,
        diags: Vec::new(),
        irreversible: Vec::new(),
    };
    // `use` and `scope` are read first, so a script may name them anywhere at the top.
    for s in prog {
        match &s.kind {
            StmtKind::Use { name, pure } => {
                if c.cmds.insert(name.clone(), *pure).is_some() {
                    c.err(s.pos, format!("'{name}' is declared twice"));
                }
                if !on_path(name) {
                    c.err(s.pos, format!("'{name}' is not on PATH"));
                }
            }
            StmtKind::Scope(p) => {
                let r = resolve(Path::new(p), cwd);
                c.scopes.push(r);
            }
            _ => {}
        }
    }
    c.stmts(prog, true);
    Report { diags: c.diags, irreversible: c.irreversible }
}

/// Is `name` a program that can be started? A name with a slash is a path.
pub fn on_path(name: &str) -> bool {
    let is_exe = |p: &Path| p.metadata().is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0);
    if name.contains('/') {
        return is_exe(Path::new(name));
    }
    std::env::var_os("PATH").is_some_and(|paths| std::env::split_paths(&paths).any(|d| is_exe(&d.join(name))))
}

impl Checker {
    fn err(&mut self, pos: Pos, msg: impl Into<String>) {
        self.diags.push(Diag::new(pos, msg));
    }

    fn declared(&self, name: &str) -> Option<bool> {
        self.vars.iter().rev().find_map(|s| s.get(name).copied())
    }

    fn effect(&mut self, pos: Pos, e: Effect, what: &str) {
        match (self.ctx, e) {
            (_, Effect::None) | (Ctx::Undo, _) => {}
            (Ctx::Top, _) => self.err(pos, format!("{what} changes things, so it belongs in a step")),
            (Ctx::Step { .. }, Effect::Journaled) => {}
            (Ctx::Step { undo, irreversible }, Effect::External) => {
                if !undo && !irreversible {
                    self.err(pos, format!("{what} cannot be undone by the journal: give the step an `undo {{ }}` block or mark it `irreversible \"why\"`"));
                }
            }
        }
    }

    fn stmts(&mut self, list: &[Stmt], top: bool) {
        for s in list {
            self.stmt(s, top);
        }
    }

    fn block(&mut self, list: &[Stmt]) {
        self.vars.push(HashMap::new());
        self.stmts(list, false);
        self.vars.pop();
    }

    fn stmt(&mut self, s: &Stmt, top: bool) {
        match &s.kind {
            StmtKind::Edition(_) | StmtKind::Use { .. } | StmtKind::Scope(_) => {
                if !top {
                    self.err(s.pos, "this line is only allowed at the top of the script, outside blocks");
                }
            }
            StmtKind::Let { name, mutable, init } => {
                self.expr(init);
                if let Some(scope) = self.vars.last_mut() {
                    scope.insert(name.clone(), *mutable);
                }
            }
            StmtKind::Assign { name, value } => {
                self.expr(value);
                match self.declared(name) {
                    None => self.err(s.pos, format!("unknown variable '{name}'")),
                    Some(false) => self.err(s.pos, format!("'{name}' is not mutable; declare it with `let mut {name}`")),
                    Some(true) => {}
                }
            }
            StmtKind::Step { name, body, undo, irreversible } => {
                if !matches!(self.ctx, Ctx::Top) {
                    self.err(s.pos, "steps do not nest, and a step cannot be inside an undo block");
                    return;
                }
                if undo.is_none() && irreversible.is_none() {
                    // Fine as long as the body has no external effect: the effect check below says which line.
                }
                if let Some(why) = irreversible {
                    self.irreversible.push((s.pos, name.clone(), why.clone()));
                }
                self.ctx = Ctx::Step { undo: undo.is_some(), irreversible: irreversible.is_some() };
                self.block(body);
                self.ctx = Ctx::Top;
                if let Some(u) = undo {
                    self.ctx = Ctx::Undo;
                    self.block(u);
                    self.ctx = Ctx::Top;
                }
            }
            StmtKind::If { cond, then, els } => {
                self.expr(cond);
                self.block(then);
                if let Some(e) = els {
                    self.block(e);
                }
            }
            StmtKind::Expr(e) => self.expr(e),
            StmtKind::Cmd(ao) => self.and_or(ao),
        }
    }

    fn and_or(&mut self, ao: &AndOr) {
        for p in std::iter::once(&ao.first).chain(ao.rest.iter().map(|(_, p)| p)) {
            for c in &p.cmds {
                self.command(c);
            }
        }
    }

    fn command(&mut self, c: &Command) {
        for w in c.words.iter().chain(c.redirs.iter().map(|r| &r.target)) {
            self.word(w);
        }
        match c.words[0].as_slice() {
            [Part::Lit(name)] => match self.cmds.get(name).copied() {
                None => self.err(c.pos, format!("unknown command '{name}'; declare it with `use cmd {name}`")),
                Some(true) => {}
                Some(false) => self.effect(c.pos, Effect::External, &format!("the command '{name}'")),
            },
            _ => self.err(c.pos, "the command name must be plain text, not built from a variable"),
        }
        for r in &c.redirs {
            if matches!(r.kind, RedirKind::In) {
                continue;
            }
            if matches!(r.target.as_slice(), [Part::Lit(p)] if p == "/dev/null") {
                continue;
            }
            self.effect(c.pos, Effect::Journaled, "a redirect to a file");
            self.literal_in_scope(c.pos, &r.target);
        }
    }

    fn word(&mut self, w: &[Part]) {
        for p in w {
            if let Part::Var(n, pos) = p
                && self.declared(n).is_none()
            {
                self.err(*pos, format!("unknown variable '{n}'"));
            }
        }
    }

    /// A fixed path must lie inside a declared scope. A path made at run time is checked then.
    fn literal_in_scope(&mut self, pos: Pos, w: &[Part]) {
        let [Part::Lit(p)] = w else { return };
        if self.scopes.is_empty() {
            self.err(pos, "changing files needs a scope: add `scope \"./dir\"` at the top");
            return;
        }
        let r = resolve(Path::new(p), &self.cwd);
        if !self.scopes.iter().any(|s| r.starts_with(s)) {
            self.err(pos, format!("'{p}' is outside every scope"));
        }
    }

    fn expr(&mut self, e: &Expr) {
        match e {
            Expr::Int(_) | Expr::Bool(_) | Expr::None => {}
            Expr::Str(parts) => self.word(parts),
            Expr::Var(n, pos) => {
                if self.declared(n).is_none() {
                    self.err(*pos, format!("unknown variable '{n}'"));
                }
            }
            Expr::Ok(x) | Expr::Err(x) | Expr::Some(x) | Expr::Not(x) | Expr::Neg(x) => self.expr(x),
            Expr::Bin(_, a, b, _) => {
                self.expr(a);
                self.expr(b);
            }
            Expr::If(c, a, b) => {
                self.expr(c);
                self.expr(a);
                self.expr(b);
            }
            Expr::Case(scrut, arms, pos) => {
                self.expr(scrut);
                self.exhaustive(arms, *pos);
                for a in arms {
                    self.vars.push(HashMap::new());
                    let bound = match &a.pat {
                        Pat::Ok(Some(n)) | Pat::Err(Some(n)) | Pat::Some(Some(n)) | Pat::Bind(n) => Some(n.clone()),
                        _ => None,
                    };
                    if let (Some(n), Some(scope)) = (bound, self.vars.last_mut()) {
                        scope.insert(n, false);
                    }
                    match &a.body {
                        Body::Expr(x) => self.expr(x),
                        Body::Block(b) => self.block(b),
                    }
                    self.vars.pop();
                }
            }
            Expr::Call(name, args, pos) => {
                for a in args {
                    self.expr(a);
                }
                match BUILTINS.iter().find(|(n, ..)| n == name) {
                    None => self.err(*pos, format!("unknown function '{name}'")),
                    Some((_, arity, eff)) => {
                        if args.len() != *arity {
                            self.err(*pos, format!("{name} takes {arity} argument(s), got {}", args.len()));
                        }
                        self.effect(*pos, *eff, &format!("{name}(...)"));
                        if *eff == Effect::Journaled
                            && let Some(Expr::Str(w)) = args.first()
                        {
                            self.literal_in_scope(*pos, w);
                        }
                    }
                }
            }
            Expr::Run(ao, _) => self.and_or(ao),
        }
    }

    /// Syntactic: a `_` or a name catches everything; otherwise both halves of Ok/Err, Some/None or true/false.
    fn exhaustive(&mut self, arms: &[Arm], pos: Pos) {
        let has = |f: fn(&Pat) -> bool| arms.iter().any(|a| f(&a.pat));
        if has(|p| matches!(p, Pat::Wild | Pat::Bind(_))) {
            return;
        }
        let (ok, er) = (has(|p| matches!(p, Pat::Ok(_))), has(|p| matches!(p, Pat::Err(_))));
        let (so, no) = (has(|p| matches!(p, Pat::Some(_))), has(|p| matches!(p, Pat::None)));
        let (t, f) = (has(|p| matches!(p, Pat::Bool(true))), has(|p| matches!(p, Pat::Bool(false))));
        if ok && er || so && no || t && f {
            return;
        }
        let missing = if ok != er {
            if ok { "Err(_)" } else { "Ok(_)" }
        } else if so != no {
            if so { "None" } else { "Some(_)" }
        } else if t != f {
            if t { "false" } else { "true" }
        } else {
            "a catch-all `_`"
        };
        self.err(pos, format!("this case does not cover everything: add {missing}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parse::parse;

    fn diags(src: &str) -> Vec<String> {
        let prog = parse(src).unwrap();
        let cwd = std::env::current_dir().unwrap();
        check(&prog, &cwd).diags.into_iter().map(|d| d.msg).collect()
    }
    fn clean(src: &str) {
        let d = diags(src);
        assert!(d.is_empty(), "{d:?}");
    }
    fn says(src: &str, what: &str) {
        let d = diags(src);
        assert!(d.iter().any(|m| m.contains(what)), "wanted '{what}', got {d:?}");
    }

    #[test]
    fn unknown_command() {
        says("step \"a\" irreversible \"x\" {\n nosuchprogram\n}\n", "unknown command");
    }

    #[test]
    fn use_not_on_path() {
        says("use cmd definitely-not-a-program-xyz\n", "not on PATH");
        says("use cmd true\nuse cmd true\n", "declared twice");
    }

    #[test]
    fn effect_outside_a_step() {
        says("use cmd touch\ntouch a\n", "belongs in a step");
        says("scope \"./x\"\nfs.mkdir(\"./x/d\")\n", "belongs in a step");
        clean("use cmd echo pure\necho hi\n");
    }

    #[test]
    fn external_effect_needs_undo_or_irreversible() {
        says("use cmd touch\nstep \"a\" {\n touch f\n}\n", "cannot be undone");
        clean("use cmd touch\nstep \"a\" {\n touch f\n} undo {\n touch g\n}\n");
        clean("use cmd touch\nstep \"a\" irreversible \"why\" {\n touch f\n}\n");
    }

    #[test]
    fn journaled_effects_need_no_undo_but_a_scope() {
        clean("scope \"./x\"\nstep \"a\" {\n fs.write(\"./x/f\", \"1\")\n}\n");
        says("step \"a\" {\n fs.write(\"./x/f\", \"1\")\n}\n", "needs a scope");
        says("scope \"./x\"\nstep \"a\" {\n fs.write(\"./y/f\", \"1\")\n}\n", "outside every scope");
        says("scope \"./x\"\nstep \"a\" {\n fs.remove(\"./x/../y\")\n}\n", "outside every scope");
        says("scope \"./x\"\nuse cmd echo pure\nstep \"a\" {\n echo hi > ./y/f\n}\n", "outside every scope");
        clean("use cmd echo pure\nstep \"a\" {\n echo hi > /dev/null\n}\n");
    }

    #[test]
    fn steps_do_not_nest() {
        says("step \"a\" {\n step \"b\" {\n }\n}\n", "do not nest");
    }

    #[test]
    fn variables() {
        says("let a = b\n", "unknown variable 'b'");
        says("let a = 1\na = 2\n", "not mutable");
        clean("let mut a = 1\na = 2\n");
        says("a = 1\n", "unknown variable");
        says("use cmd echo pure\necho $nope\n", "unknown variable 'nope'");
    }

    #[test]
    fn case_must_be_exhaustive() {
        says("let r = Ok(1)\nlet x = case r { Ok(a) => a }\n", "add Err(_)");
        says("let r = Some(1)\nlet x = case r { None => 0 }\n", "add Some(_)");
        says("let x = case 3 { 1 => 1, 2 => 2 }\n", "catch-all");
        says("let x = case true { true => 1 }\n", "add false");
        clean("let r = Ok(1)\nlet x = case r { Ok(a) => a, Err(_) => 0 }\n");
        clean("let x = case 3 { 1 => 1, n => n }\n");
    }

    #[test]
    fn case_binding_is_scoped_to_its_arm() {
        says("let r = Ok(1)\nlet x = case r { Ok(a) => a, Err(_) => a }\n", "unknown variable 'a'");
    }

    #[test]
    fn calls_are_checked() {
        says("let x = len(1, 2)\n", "takes 1");
        says("let x = nope(1)\n", "unknown function");
    }

    #[test]
    fn top_lines_not_in_blocks() {
        says("step \"a\" irreversible \"x\" {\n use cmd true\n}\n", "only allowed at the top");
    }

    #[test]
    fn irreversible_steps_are_listed() {
        let prog = parse("use cmd touch\nstep \"mail\" irreversible \"sent\" {\n touch f\n}\n").unwrap();
        let r = check(&prog, &std::env::current_dir().unwrap());
        assert_eq!(r.irreversible.len(), 1);
        assert_eq!(r.irreversible[0].1, "mail");
    }
}
