//! The syntax tree. Plain data, no behaviour.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Pos {
    pub line: u32,
    pub col: u32,
}

/// A piece of a string or of a command word: literal text or `$name`.
#[derive(Clone, Debug, PartialEq)]
pub enum Part {
    Lit(String),
    Var(String, Pos),
}

/// One shell word: never split after expansion.
pub type Word = Vec<Part>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Int(i64),
    Bool(bool),
    Str(Vec<Part>),
    Var(String, Pos),
    Ok(Box<Expr>),
    Err(Box<Expr>),
    Some(Box<Expr>),
    None,
    Bin(BinOp, Box<Expr>, Box<Expr>, Pos),
    Not(Box<Expr>),
    Neg(Box<Expr>),
    If(Box<Expr>, Box<Expr>, Box<Expr>),
    Case(Box<Expr>, Vec<Arm>, Pos),
    Call(String, Vec<Expr>, Pos),
    /// `run LINE`: the command line is the rest of the source line.
    Run(Box<AndOr>, Pos),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Arm {
    pub pat: Pat,
    pub body: Body,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Body {
    Expr(Expr),
    Block(Vec<Stmt>),
}

/// `None` as a binding means `_`.
#[derive(Clone, Debug, PartialEq)]
pub enum Pat {
    Ok(Option<String>),
    Err(Option<String>),
    Some(Option<String>),
    None,
    Wild,
    Bind(String),
    Int(i64),
    Str(String),
    Bool(bool),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Conn {
    And,
    Or,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RedirKind {
    Out,
    Append,
    In,
    Err,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Redir {
    pub kind: RedirKind,
    pub target: Word,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Command {
    pub words: Vec<Word>,
    pub redirs: Vec<Redir>,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pipeline {
    pub cmds: Vec<Command>,
}

/// `a | b && c || d`: the first pipeline, then each connector with its pipeline.
#[derive(Clone, Debug, PartialEq)]
pub struct AndOr {
    pub first: Pipeline,
    pub rest: Vec<(Conn, Pipeline)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Stmt {
    pub kind: StmtKind,
    pub pos: Pos,
}

#[derive(Clone, Debug, PartialEq)]
pub enum StmtKind {
    Edition(i64),
    Use { name: String, pure: bool },
    Scope(String),
    Let { name: String, mutable: bool, init: Expr },
    Assign { name: String, value: Expr },
    Step { name: String, body: Vec<Stmt>, undo: Option<Vec<Stmt>>, irreversible: Option<String> },
    If { cond: Expr, then: Vec<Stmt>, els: Option<Vec<Stmt>> },
    Expr(Expr),
    Cmd(AndOr),
}

/// A problem found in a script, with where it is. Used by the parser and the checker.
#[derive(Clone, Debug, PartialEq)]
pub struct Diag {
    pub pos: Pos,
    pub msg: String,
}

impl Diag {
    pub fn new(pos: Pos, msg: impl Into<String>) -> Diag {
        Diag { pos, msg: msg.into() }
    }
}
