//! Text to syntax tree. One pass over the characters, no separate lexer: what a word means (a command word or a
//! piece of an expression) depends on where it stands, so the parser decides while it reads.

use crate::ast::*;

type R<T> = Result<T, Diag>;

pub fn parse(src: &str) -> R<Vec<Stmt>> {
    let mut p = Parser { s: src.chars().collect(), i: 0, line: 1, col: 1, depth: 0 };
    let mut out = Vec::new();
    loop {
        p.skip_all();
        if p.peek().is_none() {
            return Ok(out);
        }
        out.push(p.stmt()?);
    }
}

struct Parser {
    s: Vec<char>,
    i: usize,
    line: u32,
    col: u32,
    /// Inside `( )` a newline is only white space.
    depth: u32,
}

fn is_id_start(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '_'
}
fn is_id(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}
/// Characters that end a bare command word.
fn is_stop(c: char) -> bool {
    c.is_whitespace() || matches!(c, ';' | '|' | '&' | '<' | '>')
}

impl Parser {
    fn pos(&self) -> Pos {
        Pos { line: self.line, col: self.col }
    }
    fn err<T>(&self, msg: impl Into<String>) -> R<T> {
        Err(Diag::new(self.pos(), msg))
    }
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }
    fn peek_at(&self, n: usize) -> Option<char> {
        self.s.get(self.i + n).copied()
    }
    fn bump(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.i += 1;
        if c == '\n' {
            self.line += 1;
            self.col = 1;
        } else {
            self.col += 1;
        }
        Some(c)
    }
    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.bump();
            true
        } else {
            false
        }
    }
    fn eat_str(&mut self, t: &str) -> bool {
        let n = t.chars().count();
        if self.s[self.i..].iter().take(n).copied().eq(t.chars()) {
            for _ in 0..n {
                self.bump();
            }
            true
        } else {
            false
        }
    }
    /// Spaces and tabs, and a `#` comment up to (not including) the newline. Newlines too inside parentheses.
    fn skip_inline(&mut self) {
        loop {
            match self.peek() {
                Some(' ' | '\t' | '\r') => {
                    self.bump();
                }
                Some('\n') if self.depth > 0 => {
                    self.bump();
                }
                Some('#') => {
                    while !matches!(self.peek(), None | Some('\n')) {
                        self.bump();
                    }
                }
                _ => return,
            }
        }
    }
    /// Also newlines and `;` between statements.
    fn skip_all(&mut self) {
        loop {
            self.skip_inline();
            if matches!(self.peek(), Some('\n' | ';')) {
                self.bump();
            } else {
                return;
            }
        }
    }
    fn expect(&mut self, c: char) -> R<()> {
        self.skip_inline();
        if self.eat(c) {
            Ok(())
        } else {
            let found = self.peek().map_or("end of file".to_string(), |c| format!("'{c}'"));
            self.err(format!("expected '{c}', found {found}"))
        }
    }
    /// The identifier at the cursor, not consumed.
    fn peek_ident(&self) -> Option<String> {
        let c = self.peek()?;
        if !is_id_start(c) {
            return None;
        }
        Some(self.s[self.i..].iter().take_while(|c| is_id(**c)).collect())
    }
    fn ident(&mut self) -> R<String> {
        self.skip_inline();
        match self.peek_ident() {
            Some(w) => {
                for _ in 0..w.chars().count() {
                    self.bump();
                }
                Ok(w)
            }
            None => self.err("expected a name"),
        }
    }
    fn at_kw(&self, kw: &str) -> bool {
        self.peek_ident().is_some_and(|w| w == kw)
    }
    fn eat_kw(&mut self, kw: &str) -> bool {
        self.skip_inline();
        if self.at_kw(kw) {
            self.eat_str(kw);
            true
        } else {
            false
        }
    }
    fn expect_kw(&mut self, kw: &str) -> R<()> {
        if self.eat_kw(kw) { Ok(()) } else { self.err(format!("expected '{kw}'")) }
    }
    /// After a statement: a newline, `;`, the end of a block or the end of the file.
    fn end_stmt(&mut self) -> R<()> {
        self.skip_inline();
        match self.peek() {
            None | Some('}') => Ok(()),
            Some('\n' | ';') => {
                self.bump();
                Ok(())
            }
            Some(c) => self.err(format!("unexpected '{c}' after the statement")),
        }
    }

    // ---- statements ----

    fn block(&mut self) -> R<Vec<Stmt>> {
        self.skip_inline();
        let open = self.pos();
        self.expect('{')?;
        let mut out = Vec::new();
        loop {
            self.skip_all();
            match self.peek() {
                Some('}') => {
                    self.bump();
                    return Ok(out);
                }
                None => return Err(Diag::new(open, "this '{' is never closed")),
                _ => out.push(self.stmt()?),
            }
        }
    }

    fn stmt(&mut self) -> R<Stmt> {
        self.skip_inline();
        let pos = self.pos();
        let kind = self.stmt_kind()?;
        self.end_stmt()?;
        Ok(Stmt { kind, pos })
    }

    fn stmt_kind(&mut self) -> R<StmtKind> {
        let word = self.peek_ident().unwrap_or_default();
        match word.as_str() {
            "edition" => {
                self.eat_kw("edition");
                self.skip_inline();
                match self.int_lit()? {
                    1 => Ok(StmtKind::Edition(1)),
                    n => self.err(format!("edition {n} does not exist; this is edition 1")),
                }
            }
            "use" => {
                self.eat_kw("use");
                self.expect_kw("cmd")?;
                self.skip_inline();
                let name: String = self.bare_chars();
                if name.is_empty() {
                    return self.err("expected a program name after 'use cmd'");
                }
                let pure = self.eat_kw("pure");
                Ok(StmtKind::Use { name, pure })
            }
            "scope" => {
                self.eat_kw("scope");
                self.skip_inline();
                let w = self.string_lit()?;
                match w.as_slice() {
                    [Part::Lit(s)] => Ok(StmtKind::Scope(s.clone())),
                    [] => self.err("a scope cannot be empty"),
                    _ => self.err("a scope is a fixed path, without $name"),
                }
            }
            "let" => {
                self.eat_kw("let");
                let mutable = self.eat_kw("mut");
                let name = self.ident()?;
                self.expect('=')?;
                let init = self.expr()?;
                Ok(StmtKind::Let { name, mutable, init })
            }
            "step" => {
                self.eat_kw("step");
                self.skip_inline();
                let name = self.plain_string("a step name")?;
                let irreversible = if self.eat_kw("irreversible") {
                    self.skip_inline();
                    Some(self.plain_string("the reason after 'irreversible'")?)
                } else {
                    None
                };
                let body = self.block()?;
                let undo = if self.eat_kw("undo") { Some(self.block()?) } else { None };
                Ok(StmtKind::Step { name, body, undo, irreversible })
            }
            "if" => {
                self.eat_kw("if");
                let cond = self.expr()?;
                self.expect_kw("then")?;
                let then = self.block()?;
                let els = if self.eat_kw("else") {
                    self.skip_inline();
                    if self.at_kw("if") {
                        let pos = self.pos();
                        let kind = self.stmt_kind()?;
                        Some(vec![Stmt { kind, pos }])
                    } else {
                        Some(self.block()?)
                    }
                } else {
                    None
                };
                Ok(StmtKind::If { cond, then, els })
            }
            "case" | "run" => Ok(StmtKind::Expr(self.expr()?)),
            "" => self.command_stmt(),
            _ => {
                // `name = expr`, `name(args)` / `fs.write(args)`, or a command line.
                let save = (self.i, self.line, self.col);
                let name = self.ident()?;
                self.skip_inline();
                if self.peek() == Some('=') && self.peek_at(1) != Some('=') {
                    self.bump();
                    let value = self.expr()?;
                    return Ok(StmtKind::Assign { name, value });
                }
                (self.i, self.line, self.col) = save;
                if self.is_call_ahead() {
                    return Ok(StmtKind::Expr(self.expr()?));
                }
                self.command_stmt()
            }
        }
    }

    /// `name(` or `a.b(` at the cursor.
    fn is_call_ahead(&self) -> bool {
        let mut j = self.i;
        while j < self.s.len() && (is_id(self.s[j]) || self.s[j] == '.') {
            j += 1;
        }
        j > self.i && self.s.get(j) == Some(&'(')
    }

    fn command_stmt(&mut self) -> R<StmtKind> {
        Ok(StmtKind::Cmd(self.and_or()?))
    }

    // ---- command lines ----

    fn and_or(&mut self) -> R<AndOr> {
        let first = self.pipeline()?;
        let mut rest = Vec::new();
        loop {
            self.skip_inline();
            let conn = if self.peek() == Some('&') && self.peek_at(1) == Some('&') {
                Conn::And
            } else if self.peek() == Some('|') && self.peek_at(1) == Some('|') {
                Conn::Or
            } else if self.peek() == Some('&') {
                return self.err("background jobs ('&') are not in edition 1 yet");
            } else {
                return Ok(AndOr { first, rest });
            };
            self.bump();
            self.bump();
            self.skip_inline();
            if self.peek() == Some('\n') {
                self.bump(); // a line may end with && or ||
            }
            rest.push((conn, self.pipeline()?));
        }
    }

    fn pipeline(&mut self) -> R<Pipeline> {
        let mut cmds = vec![self.command()?];
        loop {
            self.skip_inline();
            if self.peek() == Some('|') && self.peek_at(1) != Some('|') {
                self.bump();
                self.skip_inline();
                if self.peek() == Some('\n') {
                    self.bump();
                }
                cmds.push(self.command()?);
            } else {
                return Ok(Pipeline { cmds });
            }
        }
    }

    fn command(&mut self) -> R<Command> {
        self.skip_inline();
        let pos = self.pos();
        let mut words = Vec::new();
        let mut redirs = Vec::new();
        loop {
            self.skip_inline();
            match self.peek() {
                None | Some('\n' | ';' | '|' | '&' | '}') if self.at_command_end() => break,
                Some('>') => {
                    self.bump();
                    let kind = if self.eat('>') { RedirKind::Append } else { RedirKind::Out };
                    redirs.push(self.redir(kind)?);
                }
                Some('<') => {
                    self.bump();
                    redirs.push(self.redir(RedirKind::In)?);
                }
                Some('2') if self.peek_at(1) == Some('>') => {
                    self.bump();
                    self.bump();
                    redirs.push(self.redir(RedirKind::Err)?);
                }
                Some(_) => words.push(self.word()?),
                None => break,
            }
        }
        if words.is_empty() {
            return Err(Diag::new(pos, "expected a command"));
        }
        Ok(Command { words, redirs, pos })
    }

    /// A `}` ends the command only when it stands alone as a word; inside a word it is text.
    fn at_command_end(&self) -> bool {
        match self.peek() {
            Some('}') => self.peek_at(1).is_none_or(|c| c.is_whitespace() || c == ';'),
            _ => true,
        }
    }

    fn redir(&mut self, kind: RedirKind) -> R<Redir> {
        self.skip_inline();
        match self.peek() {
            None | Some('\n' | ';' | '|' | '&' | '<' | '>') => self.err("a redirect needs a file name"),
            _ => Ok(Redir { kind, target: self.word()? }),
        }
    }

    /// One command word: bare text, quoted strings and `$name`, glued together.
    fn word(&mut self) -> R<Word> {
        let mut parts: Vec<Part> = Vec::new();
        let mut lit = String::new();
        let flush = |lit: &mut String, parts: &mut Vec<Part>| {
            if !lit.is_empty() {
                parts.push(Part::Lit(std::mem::take(lit)));
            }
        };
        let mut quoted = false;
        while let Some(c) = self.peek() {
            match c {
                '"' => {
                    quoted = true;
                    flush(&mut lit, &mut parts);
                    parts.extend(self.string_lit()?);
                }
                '\'' => {
                    quoted = true;
                    self.bump();
                    while let Some(c) = self.bump() {
                        if c == '\'' {
                            break;
                        }
                        lit.push(c);
                    }
                }
                '$' => {
                    flush(&mut lit, &mut parts);
                    let pos = self.pos();
                    self.bump();
                    match self.peek() {
                        Some('{' | '(') => return self.err("'${...}' and '$(...)' are not in edition 1; use 'run' and $name"),
                        Some(c) if is_id_start(c) => {
                            let n = self.peek_ident().unwrap_or_default();
                            self.eat_str(&n);
                            parts.push(Part::Var(n, pos));
                        }
                        _ => lit.push('$'),
                    }
                }
                '\\' => {
                    self.bump();
                    if let Some(c) = self.bump() {
                        lit.push(c);
                    }
                }
                '}' if lit.is_empty() && parts.is_empty() && self.at_command_end() => break,
                c if is_stop(c) => break,
                c => {
                    self.bump();
                    lit.push(c);
                }
            }
        }
        flush(&mut lit, &mut parts);
        if parts.is_empty() && quoted {
            parts.push(Part::Lit(String::new()));
        }
        Ok(parts)
    }

    /// Bare characters up to white space: a program name for `use cmd`.
    fn bare_chars(&mut self) -> String {
        let mut out = String::new();
        while let Some(c) = self.peek() {
            if c.is_whitespace() || matches!(c, ';' | '#' | '{' | '}') {
                break;
            }
            out.push(c);
            self.bump();
        }
        out
    }

    // ---- strings and numbers ----

    fn int_lit(&mut self) -> R<i64> {
        let neg = self.eat('-');
        let mut n: i64 = 0;
        let mut any = false;
        while let Some(c) = self.peek() {
            let Some(d) = c.to_digit(10) else { break };
            any = true;
            n = match n.checked_mul(10).and_then(|n| n.checked_add(d as i64)) {
                Some(n) => n,
                None => return self.err("this number does not fit in 64 bits"),
            };
            self.bump();
        }
        if !any {
            return self.err("expected a number");
        }
        Ok(if neg { -n } else { n })
    }

    /// `"..."` with `$name` and escapes, or `'...'` raw.
    fn string_lit(&mut self) -> R<Vec<Part>> {
        let start = self.pos();
        let unclosed = || Diag::new(start, "this string is never closed");
        let mut parts = Vec::new();
        let mut lit = String::new();
        match self.peek() {
            Some('\'') => {
                self.bump();
                loop {
                    match self.bump() {
                        Some('\'') => break,
                        Some(c) => lit.push(c),
                        None => return Err(unclosed()),
                    }
                }
                return Ok(vec![Part::Lit(lit)]);
            }
            Some('"') => {
                self.bump();
            }
            _ => return self.err("expected a string"),
        }
        loop {
            let pos = self.pos();
            match self.bump() {
                None => return Err(unclosed()),
                Some('"') => break,
                Some('\\') => match self.bump() {
                    Some('n') => lit.push('\n'),
                    Some('t') => lit.push('\t'),
                    Some(c @ ('"' | '\\' | '$')) => lit.push(c),
                    Some(c) => return self.err(format!("unknown escape '\\{c}'")),
                    None => return Err(unclosed()),
                },
                Some('$') => match self.peek() {
                    Some('{' | '(') => return self.err("'${...}' and '$(...)' are not in edition 1; use 'run' and $name"),
                    Some(c) if is_id_start(c) => {
                        if !lit.is_empty() {
                            parts.push(Part::Lit(std::mem::take(&mut lit)));
                        }
                        let n = self.peek_ident().unwrap_or_default();
                        self.eat_str(&n);
                        parts.push(Part::Var(n, pos));
                    }
                    _ => lit.push('$'),
                },
                Some(c) => lit.push(c),
            }
        }
        if !lit.is_empty() || parts.is_empty() {
            parts.push(Part::Lit(lit));
        }
        Ok(parts)
    }

    /// A string without `$name`.
    fn plain_string(&mut self, what: &str) -> R<String> {
        let pos = self.pos();
        let parts = self.string_lit()?;
        match parts.as_slice() {
            [Part::Lit(s)] => Ok(s.clone()),
            _ => Err(Diag::new(pos, format!("{what} is a fixed string, without $name"))),
        }
    }

    // ---- expressions ----

    fn expr(&mut self) -> R<Expr> {
        self.or()
    }

    fn or(&mut self) -> R<Expr> {
        let mut l = self.and()?;
        loop {
            self.skip_inline();
            let pos = self.pos();
            if self.peek() == Some('|') && self.peek_at(1) == Some('|') {
                self.bump();
                self.bump();
                let r = self.and()?;
                l = Expr::Bin(BinOp::Or, Box::new(l), Box::new(r), pos);
            } else {
                return Ok(l);
            }
        }
    }

    fn and(&mut self) -> R<Expr> {
        let mut l = self.cmp()?;
        loop {
            self.skip_inline();
            let pos = self.pos();
            if self.peek() == Some('&') && self.peek_at(1) == Some('&') {
                self.bump();
                self.bump();
                let r = self.cmp()?;
                l = Expr::Bin(BinOp::And, Box::new(l), Box::new(r), pos);
            } else {
                return Ok(l);
            }
        }
    }

    fn cmp(&mut self) -> R<Expr> {
        let l = self.add()?;
        self.skip_inline();
        let pos = self.pos();
        let op = if self.eat_str("==") {
            BinOp::Eq
        } else if self.eat_str("!=") {
            BinOp::Ne
        } else if self.eat_str("<=") {
            BinOp::Le
        } else if self.eat_str(">=") {
            BinOp::Ge
        } else if self.peek() == Some('<') {
            self.bump();
            BinOp::Lt
        } else if self.peek() == Some('>') {
            self.bump();
            BinOp::Gt
        } else {
            return Ok(l);
        };
        let r = self.add()?;
        Ok(Expr::Bin(op, Box::new(l), Box::new(r), pos))
    }

    fn add(&mut self) -> R<Expr> {
        let mut l = self.mul()?;
        loop {
            self.skip_inline();
            let pos = self.pos();
            let op = match self.peek() {
                Some('+') => BinOp::Add,
                Some('-') => BinOp::Sub,
                _ => return Ok(l),
            };
            self.bump();
            let r = self.mul()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r), pos);
        }
    }

    fn mul(&mut self) -> R<Expr> {
        let mut l = self.unary()?;
        loop {
            self.skip_inline();
            let pos = self.pos();
            let op = match self.peek() {
                Some('*') => BinOp::Mul,
                Some('/') => BinOp::Div,
                Some('%') => BinOp::Rem,
                _ => return Ok(l),
            };
            self.bump();
            let r = self.unary()?;
            l = Expr::Bin(op, Box::new(l), Box::new(r), pos);
        }
    }

    fn unary(&mut self) -> R<Expr> {
        self.skip_inline();
        if self.peek() == Some('!') && self.peek_at(1) != Some('=') {
            self.bump();
            return Ok(Expr::Not(Box::new(self.unary()?)));
        }
        if self.peek() == Some('-') {
            self.bump();
            return Ok(Expr::Neg(Box::new(self.unary()?)));
        }
        self.primary()
    }

    fn primary(&mut self) -> R<Expr> {
        self.skip_inline();
        let pos = self.pos();
        match self.peek() {
            Some(c) if c.is_ascii_digit() => Ok(Expr::Int(self.int_lit()?)),
            Some('"' | '\'') => Ok(Expr::Str(self.string_lit()?)),
            Some('(') => {
                self.bump();
                self.depth += 1;
                let e = self.expr();
                self.skip_inline();
                self.depth -= 1;
                let e = e?;
                self.expect(')')?;
                Ok(e)
            }
            Some(c) if is_id_start(c) => self.word_expr(pos),
            Some(c) => self.err(format!("unexpected '{c}' in an expression")),
            None => self.err("the expression is cut off by the end of the file"),
        }
    }

    fn word_expr(&mut self, pos: Pos) -> R<Expr> {
        let w = self.peek_ident().unwrap_or_default();
        match w.as_str() {
            "true" | "false" => {
                self.eat_kw(&w);
                Ok(Expr::Bool(w == "true"))
            }
            "None" => {
                self.eat_kw("None");
                Ok(Expr::None)
            }
            "Ok" | "Err" | "Some" => {
                self.eat_kw(&w);
                self.expect('(')?;
                self.depth += 1;
                let inner = self.expr();
                self.skip_inline();
                self.depth -= 1;
                let inner = Box::new(inner?);
                self.expect(')')?;
                Ok(match w.as_str() {
                    "Ok" => Expr::Ok(inner),
                    "Err" => Expr::Err(inner),
                    _ => Expr::Some(inner),
                })
            }
            "if" => {
                self.eat_kw("if");
                let c = self.expr()?;
                self.expect_kw("then")?;
                let a = self.expr()?;
                self.expect_kw("else")?;
                let b = self.expr()?;
                Ok(Expr::If(Box::new(c), Box::new(a), Box::new(b)))
            }
            "case" => self.case_expr(pos),
            "run" => {
                self.eat_kw("run");
                let line = self.and_or()?;
                Ok(Expr::Run(Box::new(line), pos))
            }
            _ => {
                if self.is_call_ahead() {
                    let mut name = String::new();
                    while let Some(c) = self.peek() {
                        if is_id(c) || c == '.' {
                            name.push(c);
                            self.bump();
                        } else {
                            break;
                        }
                    }
                    self.expect('(')?;
                    self.depth += 1;
                    let mut args = Vec::new();
                    let res = (|| -> R<()> {
                        self.skip_inline();
                        if self.peek() == Some(')') {
                            return Ok(());
                        }
                        loop {
                            args.push(self.expr()?);
                            self.skip_inline();
                            if !self.eat(',') {
                                return Ok(());
                            }
                        }
                    })();
                    self.skip_inline();
                    self.depth -= 1;
                    res?;
                    self.expect(')')?;
                    Ok(Expr::Call(name, args, pos))
                } else {
                    let n = self.ident()?;
                    Ok(Expr::Var(n, pos))
                }
            }
        }
    }

    fn case_expr(&mut self, pos: Pos) -> R<Expr> {
        self.eat_kw("case");
        let scrut = self.expr()?;
        self.expect('{')?;
        let mut arms = Vec::new();
        loop {
            loop {
                self.skip_inline();
                if matches!(self.peek(), Some('\n' | ',' | ';')) {
                    self.bump();
                } else {
                    break;
                }
            }
            if self.eat('}') {
                break;
            }
            if self.peek().is_none() {
                return self.err("this 'case {' is never closed");
            }
            let apos = self.pos();
            let pat = self.pat()?;
            self.expect_arrow()?;
            self.skip_inline();
            let body = if self.peek() == Some('{') { Body::Block(self.block()?) } else { Body::Expr(self.expr()?) };
            arms.push(Arm { pat, body, pos: apos });
        }
        if arms.is_empty() {
            return Err(Diag::new(pos, "a case needs at least one arm"));
        }
        Ok(Expr::Case(Box::new(scrut), arms, pos))
    }

    fn expect_arrow(&mut self) -> R<()> {
        self.skip_inline();
        if self.eat_str("=>") { Ok(()) } else { self.err("expected '=>' after the pattern") }
    }

    fn bind(&mut self) -> R<Option<String>> {
        self.expect('(')?;
        let n = self.ident()?;
        self.expect(')')?;
        Ok(if n == "_" { None } else { Some(n) })
    }

    fn pat(&mut self) -> R<Pat> {
        self.skip_inline();
        match self.peek() {
            Some(c) if c.is_ascii_digit() || c == '-' => Ok(Pat::Int(self.int_lit()?)),
            Some('"' | '\'') => {
                let pos = self.pos();
                match self.string_lit()?.as_slice() {
                    [Part::Lit(s)] => Ok(Pat::Str(s.clone())),
                    _ => Err(Diag::new(pos, "a string pattern is fixed text, without $name")),
                }
            }
            Some(c) if is_id_start(c) => {
                let w = self.ident()?;
                match w.as_str() {
                    "_" => Ok(Pat::Wild),
                    "None" => Ok(Pat::None),
                    "true" => Ok(Pat::Bool(true)),
                    "false" => Ok(Pat::Bool(false)),
                    "Ok" => Ok(Pat::Ok(self.bind()?)),
                    "Err" => Ok(Pat::Err(self.bind()?)),
                    "Some" => Ok(Pat::Some(self.bind()?)),
                    _ => Ok(Pat::Bind(w)),
                }
            }
            _ => self.err("expected a pattern"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(src: &str) -> Vec<StmtKind> {
        parse(src).unwrap().into_iter().map(|s| s.kind).collect()
    }
    fn fails(src: &str) -> String {
        parse(src).unwrap_err().msg
    }

    #[test]
    fn let_and_assign() {
        let k = kinds("let a = 1 + 2 * 3\nlet mut b = \"x\"\nb = \"y\"\n");
        assert!(matches!(&k[0], StmtKind::Let { name, mutable: false, .. } if name == "a"));
        assert!(matches!(&k[1], StmtKind::Let { mutable: true, .. }));
        assert!(matches!(&k[2], StmtKind::Assign { name, .. } if name == "b"));
    }

    #[test]
    fn precedence() {
        let k = kinds("let a = 1 + 2 * 3");
        let StmtKind::Let { init, .. } = &k[0] else { panic!() };
        let Expr::Bin(BinOp::Add, l, r, _) = init else { panic!("{init:?}") };
        assert_eq!(**l, Expr::Int(1));
        assert!(matches!(**r, Expr::Bin(BinOp::Mul, ..)));
    }

    #[test]
    fn pipeline_and_lists() {
        let k = kinds("cat a | grep x && echo yes || echo no\n");
        let StmtKind::Cmd(ao) = &k[0] else { panic!() };
        assert_eq!(ao.first.cmds.len(), 2);
        assert_eq!(ao.rest.len(), 2);
        assert_eq!(ao.rest[0].0, Conn::And);
        assert_eq!(ao.rest[1].0, Conn::Or);
    }

    #[test]
    fn words_are_not_split_and_vars_are_parts() {
        let k = kinds("echo \"a b\" $x pre$y.txt 'raw $z'\n");
        let StmtKind::Cmd(ao) = &k[0] else { panic!() };
        let w = &ao.first.cmds[0].words;
        assert_eq!(w.len(), 5);
        assert_eq!(w[1], vec![Part::Lit("a b".into())]);
        assert!(matches!(w[2][0], Part::Var(..)));
        assert_eq!(w[3].len(), 3);
        assert_eq!(w[4], vec![Part::Lit("raw $z".into())]);
    }

    #[test]
    fn redirects() {
        let k = kinds("echo hi > out.txt 2> err.txt\nsort < in >> log\n");
        let StmtKind::Cmd(a) = &k[0] else { panic!() };
        assert_eq!(a.first.cmds[0].redirs.len(), 2);
        assert_eq!(a.first.cmds[0].redirs[1].kind, RedirKind::Err);
        let StmtKind::Cmd(b) = &k[1] else { panic!() };
        assert_eq!(b.first.cmds[0].redirs[0].kind, RedirKind::In);
        assert_eq!(b.first.cmds[0].redirs[1].kind, RedirKind::Append);
    }

    #[test]
    fn step_with_undo_and_irreversible() {
        let k = kinds("step \"a\" {\n  echo 1\n} undo {\n  echo 2\n}\nstep \"b\" irreversible \"mail sent\" {\n  echo 3\n}\n");
        assert!(matches!(&k[0], StmtKind::Step { undo: Some(_), irreversible: None, .. }));
        assert!(matches!(&k[1], StmtKind::Step { undo: None, irreversible: Some(r), .. } if r == "mail sent"));
    }

    #[test]
    fn case_and_if_expression() {
        let k = kinds("let r = run ls\ncase r { Ok(n) => say(n), Err(_) => say(\"no\") }\nlet y = if 1 < 2 then \"a\" else \"b\"\n");
        let StmtKind::Expr(Expr::Case(_, arms, _)) = &k[1] else { panic!() };
        assert_eq!(arms.len(), 2);
        assert!(matches!(arms[1].pat, Pat::Err(None)));
        assert!(matches!(&k[2], StmtKind::Let { init: Expr::If(..), .. }));
    }

    #[test]
    fn statement_if_with_else_if() {
        let k = kinds("if a then {\n echo 1\n} else if b then {\n echo 2\n} else {\n echo 3\n}\n");
        let StmtKind::If { els: Some(e), .. } = &k[0] else { panic!() };
        assert!(matches!(e[0].kind, StmtKind::If { els: Some(_), .. }));
    }

    #[test]
    fn builtin_call_statement() {
        let k = kinds("fs.write(\"a\", \"b\")\nsay(\"x\")\n");
        assert!(matches!(&k[0], StmtKind::Expr(Expr::Call(n, a, _)) if n == "fs.write" && a.len() == 2));
    }

    #[test]
    fn errors_say_where_and_what() {
        assert!(fails("echo ${x}\n").contains("not in edition 1"));
        assert!(fails("echo $(ls)\n").contains("not in edition 1"));
        assert!(fails("sleep 1 &\n").contains("background"));
        assert!(fails("let = 1\n").contains("name"));
        assert!(fails("step \"a\" {\n echo 1\n").contains("never closed"));
        assert!(fails("edition 2\n").contains("does not exist"));
        assert!(fails("let a = \"abc\n").contains("never closed"));
        let d = parse("\n\nlet = 1").unwrap_err();
        assert_eq!(d.pos.line, 3);
        let d = parse("let a = 1\nlet s = \"abc\n\n").unwrap_err();
        assert_eq!((d.pos.line, d.pos.col), (2, 9));
        let d = parse("step \"a\" {\n echo 1\n").unwrap_err();
        assert_eq!((d.pos.line, d.pos.col), (1, 10));
    }

    #[test]
    fn comments_and_semicolons() {
        let k = kinds("# first\necho a; echo b # tail\n");
        assert_eq!(k.len(), 2);
    }

    #[test]
    fn use_and_scope() {
        let k = kinds("use cmd git\nuse cmd grep pure\nscope \"./site\"\n");
        assert!(matches!(&k[0], StmtKind::Use { pure: false, .. }));
        assert!(matches!(&k[1], StmtKind::Use { pure: true, .. }));
        assert!(matches!(&k[2], StmtKind::Scope(s) if s == "./site"));
    }
}
