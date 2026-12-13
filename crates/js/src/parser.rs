//! Recursive-descent parser: source -> `ast::Program`.

use alloc::boxed::Box;
use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use alloc::sync::Arc;

use crate::ast::*;
use crate::lazy::*;
use crate::lexer::{p, LexError, Lexer, Tok, Token, PUNCT_TEXT};
use crate::numconv::num_to_str;
use crate::util::fx_set;

/// A syntax error, boxed: every parse function returns a `Result`, and with the error in a
/// box `Result<(), ParseError>` is one word and `Result<Expr, ParseError>` no bigger than
/// an `Expr`.
#[derive(Debug, Clone)]
pub struct ParseError(Box<ParseErrorInfo>);

#[derive(Debug, Clone)]
pub struct ParseErrorInfo {
    pub msg: String,
    pub line: u32,
    pub pos: usize,
}

impl ParseError {
    #[cold]
    pub fn new(msg: String, line: u32, pos: usize) -> ParseError {
        ParseError(Box::new(ParseErrorInfo { msg, line, pos }))
    }
}

impl core::ops::Deref for ParseError {
    type Target = ParseErrorInfo;
    fn deref(&self) -> &ParseErrorInfo {
        &self.0
    }
}

impl From<LexError> for ParseError {
    #[cold]
    fn from(e: LexError) -> ParseError {
        let i = e.into_info();
        ParseError::new(i.msg, i.line, i.pos)
    }
}

type PResult<T> = Result<T, ParseError>;

struct FnCtx {
    refs: NameSet,
    inner: NameSet,
    is_arrow: bool,
    is_async: bool,
    is_generator: bool,
    strict: bool,
    uses_arguments: bool,
    uses_this: bool,
    arrow_uses_this: bool,
    has_eval: bool,
    /// class field initializer / static block: `arguments` is an error, await/yield identifiers
    in_class_field: bool,
    /// lazy functions found inside this function (and inside its eager inner functions),
    /// in source order: they become the skel children of the nearest lazy ancestor
    skels: Vec<Arc<Skel>>,
}

impl FnCtx {
    fn new(is_arrow: bool, is_async: bool, is_generator: bool, strict: bool) -> FnCtx {
        FnCtx {
            refs: fx_set(),
            inner: fx_set(),
            is_arrow,
            is_async,
            is_generator,
            strict,
            uses_arguments: false,
            uses_this: false,
            arrow_uses_this: false,
            has_eval: false,
            in_class_field: false,
            skels: Vec::new(),
        }
    }
}

pub struct Parser<'a> {
    lx: Lexer<'a>,
    cur: Token,
    peeked: Option<(Token, usize, u32)>,
    prev_end: usize,
    fns: Vec<FnCtx>,
    /// set when the last parsed primary was an arrow function (no postfix/binary continuation)
    bare_arrow: bool,
    no_in: bool,
    is_module: bool,
    in_class: u32,
    /// nesting depth (expressions + statements): deep input must not overflow the stack
    depth: u32,
    /// first parse of a script: functions that are not called right away keep only a skel
    lazy_on: bool,
    names_b: NamesBuilder,
    /// re-parse of one lazy function: the skels of its lazy inner functions (jumped over)
    replay: Vec<Arc<Skel>>,
    replay_at: usize,
    names_r: Option<Arc<Names>>,
    /// inside `with`: names may resolve dynamically, so nothing there is lazy
    with_depth: u32,
    /// source position of the last host yield (`vm::compile_hook`): a big script's parse is
    /// one long step otherwise
    hook_at: usize,
}

/// Deeper nesting than this is a SyntaxError (keeps the kernel stack safe).
const MAX_NESTING: u32 = 1000;

const RESERVED: &[&str] = &[
    "break", "case", "catch", "class", "const", "continue", "debugger", "default", "delete", "do", "else", "export", "extends",
    "finally", "for", "function", "if", "import", "in", "instanceof", "new", "return", "super", "switch", "this", "throw", "try",
    "typeof", "var", "void", "while", "with", "null", "true", "false", "enum",
];

fn is_reserved(s: &str) -> bool {
    // reserved words are 2-10 letters from `b` to `y`: most names stop here
    let b = s.as_bytes();
    if b.len() < 2 || b.len() > 10 || !(b'b'..=b'y').contains(&b[0]) {
        return false;
    }
    RESERVED.contains(&s)
}

pub fn parse_program(src: &str, is_module: bool) -> PResult<Program> {
    parse_program_opts(src, is_module, false)
}

/// `lazy`: functions that are not called right away keep only a skel (classic scripts only).
pub fn parse_program_opts(src: &str, is_module: bool, lazy: bool) -> PResult<Program> {
    let mut p = Parser::new(src, is_module)?;
    p.lazy_on = lazy && !is_module;
    p.fns.push(FnCtx::new(false, is_module, false, is_module));
    let body = p.parse_body_until_eof()?;
    let ctx = p.fns.pop().unwrap();
    let mut func = Function::default();
    func.body = body.0;
    func.strict = body.1 || is_module;
    func.inner_refs = ctx.inner;
    func.uses_arguments = false;
    func.arrow_uses_this = ctx.arrow_uses_this;
    func.has_eval = ctx.has_eval;
    func.simple_params = true;
    func.src_end = src.len();
    func.is_async = is_module;
    let names = if p.lazy_on { Some(Arc::new(core::mem::take(&mut p.names_b).finish())) } else { None };
    Ok(Program { func, is_module, names })
}

/// Parses one lazy function again (its first call): the function's own tree is built, the
/// lazy functions inside it are jumped over with their skels.
pub fn parse_lazy(src: &str, sk: &Skel, names: &Arc<Names>) -> PResult<Function> {
    let arrow = sk.has(F_ARROW);
    let pos = if arrow { sk.start } else { sk.key } as usize;
    let mut p = Parser::new_at(src, pos, sk.line)?;
    p.names_r = Some(names.clone());
    p.replay = sk.children.clone();
    // the parent's context (an arrow's parameters are parsed there; strictness is inherited)
    p.fns.push(FnCtx::new(false, sk.has(F_P_ASYNC), sk.has(F_P_GEN), sk.has(F_P_STRICT)));
    let f = if arrow {
        match p.parse_assign()? {
            Expr::Arrow(f) => *f,
            _ => return Err(ParseError::new(String::from("lazy re-parse: not an arrow"), sk.line, pos)),
        }
    } else {
        let kind = fn_kind_of(sk.kind_bits());
        *p.parse_function_rest(sk.has(F_ASYNC), sk.has(F_GEN), sk.has(F_METHOD), kind, sk.start as usize)?
    };
    if f.src_end != sk.end as usize {
        return Err(ParseError::new(format!("lazy re-parse ended at {} instead of {}", f.src_end, sk.end), sk.line, pos));
    }
    Ok(f)
}

fn fn_kind_bits(k: FnKind) -> u32 {
    match k {
        FnKind::Normal => 0,
        FnKind::Getter => 1,
        FnKind::Setter => 2,
        FnKind::ClassConstructor => 3,
        FnKind::DerivedConstructor => 4,
        FnKind::ClassField => 5,
    }
}

fn fn_kind_of(b: u32) -> FnKind {
    match b {
        1 => FnKind::Getter,
        2 => FnKind::Setter,
        3 => FnKind::ClassConstructor,
        4 => FnKind::DerivedConstructor,
        5 => FnKind::ClassField,
        _ => FnKind::Normal,
    }
}

/// Names a function declares for its whole body (parameters, vars, top-level lexical
/// declarations): references to them never reach an outer function.
fn own_names(f: &Function) -> Vec<Name> {
    let mut out = Vec::new();
    for p in &f.params {
        crate::visit::bound_names(p, &mut out);
    }
    if let Some(r) = &f.rest {
        crate::visit::bound_names(r, &mut out);
    }
    crate::visit::var_names(&f.body, &mut out);
    if !f.strict {
        crate::visit::block_function_names(&f.body, &mut out, true);
    }
    let mut lex = Vec::new();
    crate::visit::lexical_names(&f.body, &mut lex);
    out.extend(lex.into_iter().map(|x| x.0));
    out
}

/// Parses `new Function(params, body)` sources.
pub fn parse_function_ctor(params: &str, body: &str, is_async: bool, is_gen: bool) -> PResult<Function> {
    let src = format!("({}function{} anonymous({}\n) {{\n{}\n}})", if is_async { "async " } else { "" }, if is_gen { "*" } else { "" }, params, body);
    let prog = parse_program(&src, false)?;
    let mut body = prog.func.body;
    if let Some(Stmt::Expr(Expr::Function(f))) = body.pop() {
        return Ok(*f);
    }
    Err(ParseError::new(String::from("bad function"), 1, 0))
}

impl<'a> Parser<'a> {
    fn new(src: &'a str, is_module: bool) -> PResult<Parser<'a>> {
        let mut lx = Lexer::new(src);
        let cur = lx.next_token()?;
        Ok(Parser {
            lx,
            cur,
            peeked: None,
            prev_end: 0,
            fns: Vec::new(),
            bare_arrow: false,
            no_in: false,
            is_module,
            in_class: 0,
            depth: 0,
            lazy_on: false,
            names_b: NamesBuilder::default(),
            replay: Vec::new(),
            replay_at: 0,
            names_r: None,
            with_depth: 0,
            hook_at: 0,
        })
    }

    /// Lets the host breathe every 32 KB of source (downloads, the frame loop).
    #[inline]
    fn maybe_hook(&mut self) {
        if self.lx.pos.wrapping_sub(self.hook_at) > 32 * 1024 {
            self.hook_at = self.lx.pos;
            crate::vm::compile_hook();
        }
    }

    /// A parser that starts at byte `pos` (on line `line`) of `src`.
    fn new_at(src: &'a str, pos: usize, line: u32) -> PResult<Parser<'a>> {
        let mut p = Parser::new(src, false)?;
        p.peeked = None;
        p.lx.pos = pos.min(src.len());
        p.lx.line = line;
        p.prev_end = pos;
        p.cur = p.lx.next_token()?;
        Ok(p)
    }

    // ---------------------------------------------------------------- lazy functions

    /// The skel of the lazy function whose jump point (`(` or `=>`) is at `pos`, if this is a
    /// re-parse and the next skel is that one.
    fn replay_match(&mut self, pos: usize) -> Option<Arc<Skel>> {
        let sk = self.replay.get(self.replay_at)?;
        if sk.key as usize != pos {
            return None;
        }
        self.replay_at += 1;
        Some(sk.clone())
    }

    /// Continues lexing at `end` (on line `line`): the source between was a lazy function.
    fn jump_to(&mut self, end: usize, line: u32) -> PResult<()> {
        self.peeked = None;
        self.lx.pos = end.min(self.lx.src.len());
        self.lx.line = line;
        self.prev_end = end;
        self.cur = self.lx.next_token()?;
        Ok(())
    }

    /// Line of the end of the previous token (the current token's line minus the line
    /// breaks between them).
    fn prev_end_line(&self) -> u32 {
        let a = self.prev_end.min(self.cur.start);
        let gap = &self.lx.src.as_bytes()[a..self.cur.start];
        let mut n = 0u32;
        let mut i = 0;
        while i < gap.len() {
            match gap[i] {
                b'\n' => n += 1,
                b'\r' => {
                    n += 1;
                    if gap.get(i + 1) == Some(&b'\n') {
                        i += 1;
                    }
                }
                0xE2 if gap.get(i + 1) == Some(&0x80) && matches!(gap.get(i + 2), Some(&0xA8) | Some(&0xA9)) => {
                    n += 1;
                    i += 2;
                }
                _ => {}
            }
            i += 1;
        }
        self.cur.line.saturating_sub(n)
    }

    /// May the function that just ended (its context already popped) be compiled later?
    fn lazy_ok(&mut self, f: &Function, ctx: &FnCtx) -> bool {
        if !self.lazy_on || self.is_module || self.in_class > 0 || self.with_depth > 0 || ctx.has_eval || ctx.in_class_field {
            return false;
        }
        if self.fns.is_empty() || f.src_end.saturating_sub(f.src_start) < MIN_LAZY_BYTES {
            return false;
        }
        // called right away: `function(){..}(`, `(function(){..})(`, `(function(){..}).call(`
        if self.is(p!("(")) {
            return false;
        }
        if self.is(p!(")")) {
            if let Ok(t) = self.peek() {
                if matches!(t.tok, Tok::Punct(p!("(")) | Tok::Punct(p!("."))) {
                    return false;
                }
            }
        }
        true
    }

    /// What a function hands to its parent: the names it uses that it does not declare
    /// itself (a non-arrow function's own `this` / `arguments` included).
    fn refs_up(f: &Function, ctx: &FnCtx) -> Vec<Name> {
        let own = own_names(f);
        // a function with many names of its own: a set instead of a scan per name
        let own_set = if own.len() > 8 { Some(own.iter().map(|o| o.as_str()).collect::<crate::util::FxSet<&str>>()) } else { None };
        let mut out: Vec<Name> = Vec::with_capacity(ctx.refs.len() + f.inner_refs.len());
        let mut keep = |n: &Name| {
            let s = n.as_str();
            if !f.is_arrow && (s == "this" || s == "arguments") {
                return;
            }
            if match &own_set {
                Some(set) => set.contains(s),
                None => own.iter().any(|o| o == s),
            } {
                return;
            }
            out.push(n.clone());
        };
        // both are sets: the names of the second one that the first has were handed up
        // already (same order as one pass over both with a set of names seen)
        for n in ctx.refs.iter() {
            keep(n);
        }
        for n in f.inner_refs.iter() {
            if !ctx.refs.contains(n.as_str()) {
                keep(n);
            }
        }
        out
    }

    /// Turns a function that was just parsed into a lazy stub: its tree is dropped, a skel
    /// remembers what a later parse and compile need. `key` / `line`: jump point and the
    /// line a re-parse starts on.
    fn make_lazy(&mut self, f: Function, ctx: FnCtx, key: usize, line: u32) -> Function {
        let refs = Self::refs_up(&f, &ctx);
        if let Some(parent) = self.fns.last_mut() {
            for n in &refs {
                parent.inner.get_or_insert_with(n.as_str(), Name::new);
            }
        }
        let ids: Vec<u32> = refs.iter().map(|n| self.names_b.id(n)).collect();
        let (p_async, p_gen, p_strict) = match self.fns.last() {
            Some(p) => (p.is_async, p.is_generator, p.strict),
            None => (false, false, false),
        };
        let mut flags = fn_kind_bits(f.kind) << KIND_SHIFT;
        let mut set = |c: bool, b: u32| {
            if c {
                flags |= b;
            }
        };
        set(f.is_arrow, F_ARROW);
        set(f.is_async, F_ASYNC);
        set(f.is_generator, F_GEN);
        set(f.is_method, F_METHOD);
        set(f.strict, F_STRICT);
        set(f.uses_arguments, F_USES_ARGS);
        set(f.arrow_uses_this, F_ARROW_THIS);
        set(f.is_arrow && ctx.uses_this, F_THIS_UP);
        set(f.is_arrow && ctx.uses_arguments, F_ARGS_UP);
        set(p_async, F_P_ASYNC);
        set(p_gen, F_P_GEN);
        set(p_strict, F_P_STRICT);
        set(f.simple_params, F_SIMPLE);
        let nparams = f.params.iter().take_while(|p| !matches!(p, Pat::Default(..))).count() as u16;
        let end_line = self.prev_end_line();
        let mut children = ctx.skels;
        children.shrink_to_fit();
        let sk = Arc::new(Skel {
            key: key as u32,
            start: f.src_start as u32,
            end: f.src_end as u32,
            line,
            end_line,
            flags,
            nparams,
            refs_up: ids.into_boxed_slice(),
            children,
        });
        crate::lazy::STUBS_MADE.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
        self.maybe_hook();
        if let Some(parent) = self.fns.last_mut() {
            parent.skels.push(sk.clone());
        }
        Self::stub_from(&sk, f.name)
    }

    fn stub_from(sk: &Arc<Skel>, name: Option<Name>) -> Function {
        let mut g = Function::default();
        g.name = name;
        g.is_arrow = sk.has(F_ARROW);
        g.is_async = sk.has(F_ASYNC);
        g.is_generator = sk.has(F_GEN);
        g.is_method = sk.has(F_METHOD);
        g.strict = sk.has(F_STRICT);
        g.uses_arguments = sk.has(F_USES_ARGS);
        g.arrow_uses_this = sk.has(F_ARROW_THIS);
        g.simple_params = sk.has(F_SIMPLE);
        g.kind = fn_kind_of(sk.kind_bits());
        g.src_start = sk.start as usize;
        g.src_end = sk.end as usize;
        g.lazy = Some(sk.clone());
        g
    }

    /// Re-parse: a lazy inner function is jumped over; the parent gets what the first parse
    /// gave it (names used from outside, lexical this / arguments of arrows).
    fn skip_lazy(&mut self, sk: Arc<Skel>) -> PResult<Function> {
        if let Some(names) = self.names_r.clone() {
            if let Some(parent) = self.fns.last_mut() {
                for &id in sk.refs_up.iter() {
                    parent.inner.get_or_insert_with(names.get(id), Name::new);
                }
            }
        }
        if sk.has(F_ARGS_UP) {
            // `arguments` inside an arrow belongs to the nearest non-arrow function
            for f in self.fns.iter_mut().rev() {
                f.uses_arguments = true;
                if !f.is_arrow {
                    break;
                }
            }
        }
        if sk.has(F_THIS_UP) {
            if let Some(p) = self.fns.last_mut() {
                p.uses_this = true;
                if !p.is_arrow {
                    p.arrow_uses_this = true;
                }
                p.refs.get_or_insert_with("this", Name::new);
            }
        }
        self.jump_to(sk.end as usize, sk.end_line)?;
        Ok(Self::stub_from(&sk, None))
    }

    // ---------------------------------------------------------------- tokens

    #[cold]
    #[inline(never)]
    fn err<T>(&self, msg: &str) -> PResult<T> {
        Err(ParseError::new(format!("{} (at {:?})", msg, tok_desc(&self.cur.tok)), self.cur.line, self.cur.start))
    }

    /// Moves to the next token (lexed straight over the current one).
    fn advance(&mut self) -> PResult<()> {
        self.prev_end = self.cur.end;
        if let Some((t, pos, line)) = self.peeked.take() {
            self.lx.pos = pos;
            self.lx.line = line;
            self.cur = t;
        } else {
            self.lx.next_into(&mut self.cur)?;
        }
        Ok(())
    }

    /// `advance` that hands back the kind of the token it left.
    fn advance_take(&mut self) -> PResult<Tok> {
        let tok = core::mem::replace(&mut self.cur.tok, Tok::Eof);
        self.advance()?;
        Ok(tok)
    }

    fn peek(&mut self) -> PResult<&Token> {
        if self.peeked.is_none() {
            let save = (self.lx.pos, self.lx.line);
            let t = self.lx.next_token()?;
            let after = (self.lx.pos, self.lx.line);
            self.lx.pos = save.0;
            self.lx.line = save.1;
            self.peeked = Some((t, after.0, after.1));
        }
        Ok(&self.peeked.as_ref().unwrap().0)
    }

    #[inline]
    fn is(&self, p: u8) -> bool {
        matches!(&self.cur.tok, Tok::Punct(q) if *q == p)
    }

    fn is_ident(&self, name: &str) -> bool {
        matches!(&self.cur.tok, Tok::Ident(n, false) if n == name)
    }

    fn eat(&mut self, p: u8) -> PResult<bool> {
        if self.is(p) {
            self.advance()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn expect(&mut self, p: u8) -> PResult<()> {
        if self.is(p) {
            self.advance()?;
            Ok(())
        } else {
            self.err(&format!("expected '{}'", PUNCT_TEXT[p as usize]))
        }
    }

    fn eat_ident(&mut self, name: &str) -> PResult<bool> {
        if self.is_ident(name) {
            self.advance()?;
            Ok(true)
        } else {
            Ok(false)
        }
    }

    fn semicolon(&mut self) -> PResult<()> {
        if self.eat(p!(";"))? {
            return Ok(());
        }
        if self.is(p!("}")) || self.cur.tok == Tok::Eof || self.cur.nl_before {
            return Ok(());
        }
        self.err("expected ';'")
    }

    fn ctx(&mut self) -> &mut FnCtx {
        self.fns.last_mut().unwrap()
    }

    fn strict(&self) -> bool {
        self.fns.last().map(|f| f.strict).unwrap_or(false)
    }

    fn in_async(&self) -> bool {
        self.fns.last().map(|f| f.is_async).unwrap_or(false)
    }

    fn in_generator(&self) -> bool {
        self.fns.last().map(|f| f.is_generator).unwrap_or(false)
    }

    fn note_ref(&mut self, name: &str) {
        self.ctx().refs.get_or_insert_with(name, Name::new);
        if name == "arguments" {
            // arguments inside arrows belongs to the nearest non-arrow function
            for f in self.fns.iter_mut().rev() {
                f.uses_arguments = true;
                if !f.is_arrow {
                    break;
                }
            }
        }
    }

    fn note_this(&mut self) {
        self.note_ref("this");
        let n = self.fns.len();
        if n >= 1 && self.fns[n - 1].is_arrow {
            // mark every enclosing function up to the first non-arrow one
            for f in self.fns.iter_mut().rev() {
                f.uses_this = true;
                if !f.is_arrow {
                    f.arrow_uses_this = true;
                    break;
                }
            }
        } else {
            self.ctx().uses_this = true;
        }
    }

    /// Current token as a binding identifier (not reserved).
    fn binding_ident(&mut self) -> PResult<Name> {
        match &self.cur.tok {
            Tok::Ident(n, esc) => {
                if !*esc && is_reserved(n) {
                    return self.err("unexpected reserved word");
                }
                if (n == "yield" && self.in_generator()) || (n == "await" && (self.in_async() || self.is_module) && !*esc) {
                    return self.err("unexpected keyword");
                }
                let n = n.clone();
                self.advance()?;
                Ok(n)
            }
            _ => self.err("expected identifier"),
        }
    }

    fn ident_name(&mut self) -> PResult<Name> {
        match &self.cur.tok {
            Tok::Ident(n, _) => {
                let n = n.clone();
                self.advance()?;
                Ok(n)
            }
            _ => self.err("expected name"),
        }
    }

    fn cur_is_keyword(&self, kw: &str) -> bool {
        matches!(&self.cur.tok, Tok::Ident(n, false) if n == kw)
    }

    // ---------------------------------------------------------------- statements

    fn parse_body_until_eof(&mut self) -> PResult<(Vec<Stmt>, bool)> {
        let mut out = Vec::new();
        let strict = self.parse_directives(&mut out)?;
        while self.cur.tok != Tok::Eof {
            self.maybe_hook();
            { out.push(Stmt::Line(self.cur.line, self.cur.start as u32)); out.push(self.parse_statement_list_item()?); }
        }
        Ok((out, strict))
    }

    /// Parses leading "use strict" directives. Returns true if strict.
    fn parse_directives(&mut self, out: &mut Vec<Stmt>) -> PResult<bool> {
        let mut strict = false;
        loop {
            if let Tok::Str(s) = &self.cur.tok {
                let raw = &self.lx.src[self.cur.start..self.cur.end];
                let is_use_strict = raw == "\"use strict\"" || raw == "'use strict'";
                let s = s.clone();
                // must be a whole expression statement
                let save_cur = self.cur.clone();
                let save = (self.lx.pos, self.lx.line, self.peeked.clone());
                self.advance()?;
                if self.is(p!(";")) || self.is(p!("}")) || self.cur.tok == Tok::Eof || self.cur.nl_before {
                    let _ = self.eat(p!(";"))?;
                    if is_use_strict {
                        strict = true;
                        self.ctx().strict = true;
                    }
                    out.push(Stmt::Expr(Expr::Str(s)));
                    continue;
                }
                // not a directive: rewind
                self.cur = save_cur;
                self.lx.pos = save.0;
                self.lx.line = save.1;
                self.peeked = save.2;
                break;
            }
            break;
        }
        Ok(strict)
    }

    fn parse_statement_list_item(&mut self) -> PResult<Stmt> {
        if let Tok::Ident(n, false) = &self.cur.tok {
            match n.as_str() {
                "function" => {
                    let f = self.parse_function(false, false, true)?;
                    return Ok(Stmt::Function(f));
                }
                "class" => {
                    let c = self.parse_class(true)?;
                    return Ok(Stmt::Class(c));
                }
                "const" => {
                    self.advance()?;
                    let d = self.parse_var_decls(VarKind::Const)?;
                    self.semicolon()?;
                    return Ok(Stmt::Var(VarKind::Const, d));
                }
                "let" => {
                    let nt = self.peek()?.clone();
                    let decl = match &nt.tok {
                        Tok::Ident(n2, _) => !(n2 == "in" || n2 == "instanceof") || nt.nl_before && false,
                        Tok::Punct(p!("[")) | Tok::Punct(p!("{")) => true,
                        _ => false,
                    };
                    if decl {
                        self.advance()?;
                        let d = self.parse_var_decls(VarKind::Let)?;
                        self.semicolon()?;
                        return Ok(Stmt::Var(VarKind::Let, d));
                    }
                }
                "async" => {
                    let nt = self.peek()?.clone();
                    if !nt.nl_before && matches!(&nt.tok, Tok::Ident(n2, false) if n2 == "function") {
                        self.advance()?;
                        let f = self.parse_function(true, false, true)?;
                        return Ok(Stmt::Function(f));
                    }
                }
                "import" if self.is_module => {
                    let nt = self.peek()?.clone();
                    if !matches!(nt.tok, Tok::Punct(p!("(")) | Tok::Punct(p!("."))) {
                        return self.parse_import();
                    }
                }
                "export" if self.is_module => return self.parse_export(),
                _ => {}
            }
        }
        self.parse_statement()
    }

    fn parse_statement(&mut self) -> PResult<Stmt> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            self.depth -= 1;
            return self.err("statement nested too deeply");
        }
        let r = self.parse_statement_inner();
        self.depth -= 1;
        r
    }

    fn parse_statement_inner(&mut self) -> PResult<Stmt> {
        match &self.cur.tok {
            Tok::Punct(p!("{")) => {
                self.advance()?;
                let b = self.parse_block_body()?;
                Ok(Stmt::Block(b))
            }
            Tok::Punct(p!(";")) => {
                self.advance()?;
                Ok(Stmt::Empty)
            }
            Tok::Ident(n, false) => match n.as_str() {
                "var" => {
                    self.advance()?;
                    let d = self.parse_var_decls(VarKind::Var)?;
                    self.semicolon()?;
                    Ok(Stmt::Var(VarKind::Var, d))
                }
                "if" => {
                    self.advance()?;
                    self.expect(p!("("))?;
                    let t = self.parse_expression()?;
                    self.expect(p!(")"))?;
                    let cons = self.parse_sub_statement()?;
                    let alt = if self.eat_ident("else")? { Some(Box::new(self.parse_sub_statement()?)) } else { None };
                    Ok(Stmt::If(t, Box::new(cons), alt))
                }
                "for" => self.parse_for(),
                "while" => {
                    self.advance()?;
                    self.expect(p!("("))?;
                    let t = self.parse_expression()?;
                    self.expect(p!(")"))?;
                    let body = self.parse_sub_statement()?;
                    Ok(Stmt::While(t, Box::new(body)))
                }
                "do" => {
                    self.advance()?;
                    let body = self.parse_sub_statement()?;
                    if !self.eat_ident("while")? {
                        return self.err("expected 'while'");
                    }
                    self.expect(p!("("))?;
                    let t = self.parse_expression()?;
                    self.expect(p!(")"))?;
                    let _ = self.eat(p!(";"))?;
                    Ok(Stmt::DoWhile(Box::new(body), t))
                }
                "return" => {
                    self.advance()?;
                    let arg = if self.is(p!(";")) || self.is(p!("}")) || self.cur.tok == Tok::Eof || self.cur.nl_before {
                        None
                    } else {
                        Some(self.parse_expression()?)
                    };
                    self.semicolon()?;
                    Ok(Stmt::Return(arg))
                }
                "break" | "continue" => {
                    let is_break = n == "break";
                    self.advance()?;
                    let label = match &self.cur.tok {
                        Tok::Ident(l, _) if !self.cur.nl_before && !is_reserved(l) => {
                            let l = l.clone();
                            self.advance()?;
                            Some(l)
                        }
                        _ => None,
                    };
                    self.semicolon()?;
                    Ok(if is_break { Stmt::Break(label) } else { Stmt::Continue(label) })
                }
                "throw" => {
                    self.advance()?;
                    if self.cur.nl_before {
                        return self.err("newline after throw");
                    }
                    let e = self.parse_expression()?;
                    self.semicolon()?;
                    Ok(Stmt::Throw(e))
                }
                "try" => self.parse_try(),
                "switch" => self.parse_switch(),
                "debugger" => {
                    self.advance()?;
                    self.semicolon()?;
                    Ok(Stmt::Debugger)
                }
                "with" => {
                    self.advance()?;
                    self.expect(p!("("))?;
                    let o = self.parse_expression()?;
                    self.expect(p!(")"))?;
                    self.with_depth += 1;
                    let body = self.parse_sub_statement();
                    self.with_depth -= 1;
                    Ok(Stmt::With(o, Box::new(body?)))
                }
                "function" => {
                    // function declaration in statement position (sloppy if-body etc.)
                    let f = self.parse_function(false, false, true)?;
                    Ok(Stmt::Function(f))
                }
                "class" | "const" => self.parse_statement_list_item(),
                "let" => {
                    let nt = self.peek()?.clone();
                    if matches!(nt.tok, Tok::Punct(p!("[")) | Tok::Punct(p!("{"))) || matches!(&nt.tok, Tok::Ident(n2, _) if n2 != "in" && n2 != "instanceof") {
                        return self.parse_statement_list_item();
                    }
                    self.parse_expr_or_labeled()
                }
                "async" => {
                    let nt = self.peek()?.clone();
                    if !nt.nl_before && matches!(&nt.tok, Tok::Ident(n2, false) if n2 == "function") {
                        return self.parse_statement_list_item();
                    }
                    self.parse_expr_or_labeled()
                }
                _ => self.parse_expr_or_labeled(),
            },
            _ => self.parse_expr_or_labeled(),
        }
    }

    fn parse_sub_statement(&mut self) -> PResult<Stmt> {
        self.parse_statement()
    }

    fn parse_expr_or_labeled(&mut self) -> PResult<Stmt> {
        if let Tok::Ident(n, esc) = &self.cur.tok {
            if !is_reserved(n) || *esc {
                let n = n.clone();
                if matches!(self.peek()?.tok, Tok::Punct(p!(":"))) {
                    self.advance()?;
                    self.advance()?;
                    let body = if self.cur_is_keyword("function") {
                        Stmt::Function(self.parse_function(false, false, true)?)
                    } else {
                        self.parse_statement()?
                    };
                    return Ok(Stmt::Labeled(n, Box::new(body)));
                }
            }
        }
        let e = self.parse_expression()?;
        self.semicolon()?;
        Ok(Stmt::Expr(e))
    }

    fn parse_block_body(&mut self) -> PResult<Vec<Stmt>> {
        let mut out = Vec::new();
        while !self.is(p!("}")) {
            if self.cur.tok == Tok::Eof {
                return self.err("unexpected end of input");
            }
            { out.push(Stmt::Line(self.cur.line, self.cur.start as u32)); out.push(self.parse_statement_list_item()?); }
        }
        self.advance()?;
        Ok(out)
    }

    fn parse_var_decls(&mut self, kind: VarKind) -> PResult<Vec<VarDecl>> {
        let mut out = Vec::new();
        loop {
            let target = self.parse_binding_target()?;
            let init = if self.eat(p!("="))? { Some(self.parse_assign()?) } else { None };
            out.push(VarDecl { target, init });
            if !self.eat(p!(","))? {
                break;
            }
        }
        Ok(out)
    }

    /// Binding pattern: identifier, [..] or {..}.
    fn parse_binding_target(&mut self) -> PResult<Pat> {
        if self.is(p!("[")) {
            self.advance()?;
            let mut elems = Vec::new();
            let mut rest = None;
            loop {
                if self.eat(p!("]"))? {
                    break;
                }
                if self.is(p!(",")) {
                    self.advance()?;
                    elems.push(None);
                    continue;
                }
                if self.eat(p!("..."))? {
                    rest = Some(Box::new(self.parse_binding_target()?));
                    let _ = self.eat(p!(","))?;
                    self.expect(p!("]"))?;
                    break;
                }
                let t = self.parse_binding_element()?;
                elems.push(Some(t));
                if !self.is(p!("]")) {
                    self.expect(p!(","))?;
                }
            }
            return Ok(Pat::Array(elems, rest));
        }
        if self.is(p!("{")) {
            self.advance()?;
            let mut props = Vec::new();
            let mut rest = None;
            loop {
                if self.eat(p!("}"))? {
                    break;
                }
                if self.eat(p!("..."))? {
                    rest = Some(Box::new(Pat::Ident(self.binding_ident()?)));
                    let _ = self.eat(p!(","))?;
                    self.expect(p!("}"))?;
                    break;
                }
                let (key, shorthand) = self.parse_prop_key()?;
                let value = if self.eat(p!(":"))? {
                    self.parse_binding_element()?
                } else {
                    let Some(name) = shorthand else { return self.err("expected ':'") };
                    let mut p = Pat::Ident(name);
                    if self.eat(p!("="))? {
                        let d = self.parse_assign()?;
                        p = Pat::Default(Box::new(p), Box::new(d));
                    }
                    p
                };
                props.push((key, value));
                if !self.is(p!("}")) {
                    self.expect(p!(","))?;
                }
            }
            return Ok(Pat::Object(props, rest));
        }
        Ok(Pat::Ident(self.binding_ident()?))
    }

    fn parse_binding_element(&mut self) -> PResult<Pat> {
        let t = self.parse_binding_target()?;
        if self.eat(p!("="))? {
            let d = self.parse_assign()?;
            return Ok(Pat::Default(Box::new(t), Box::new(d)));
        }
        Ok(t)
    }

    fn parse_for(&mut self) -> PResult<Stmt> {
        self.advance()?;
        let mut is_await = false;
        if self.is_ident("await") {
            self.advance()?;
            is_await = true;
        }
        self.expect(p!("("))?;
        // init
        let mut init: Option<ForInit> = None;
        if self.is(p!(";")) {
            // no init
        } else {
            let decl_kind = match &self.cur.tok {
                Tok::Ident(n, false) if n == "var" => Some(VarKind::Var),
                Tok::Ident(n, false) if n == "const" => Some(VarKind::Const),
                Tok::Ident(n, false) if n == "let" => {
                    let nt = self.peek()?.clone();
                    if matches!(nt.tok, Tok::Punct(p!("[")) | Tok::Punct(p!("{"))) || matches!(&nt.tok, Tok::Ident(n2, _) if n2 != "in" && n2 != "of") {
                        Some(VarKind::Let)
                    } else {
                        None
                    }
                }
                _ => None,
            };
            if let Some(k) = decl_kind {
                self.advance()?;
                let target = self.parse_binding_target()?;
                if self.is_ident("of") || self.is_ident("in") {
                    let is_of = self.is_ident("of");
                    self.advance()?;
                    let right = if is_of { self.parse_assign()? } else { self.parse_expression()? };
                    self.expect(p!(")"))?;
                    let body = self.parse_sub_statement()?;
                    let left = ForHead::Var(k, target);
                    return Ok(if is_of {
                        Stmt::ForOf { left, right: Box::new(right), body: Box::new(body), is_await }
                    } else {
                        Stmt::ForIn { left, right: Box::new(right), body: Box::new(body) }
                    });
                }
                // regular declaration list
                let old = self.no_in;
                self.no_in = true;
                let first_init = if self.eat(p!("="))? { Some(self.parse_assign()?) } else { None };
                let mut decls = vec![VarDecl { target, init: first_init }];
                while self.eat(p!(","))? {
                    let t = self.parse_binding_target()?;
                    let i = if self.eat(p!("="))? { Some(self.parse_assign()?) } else { None };
                    decls.push(VarDecl { target: t, init: i });
                }
                self.no_in = old;
                // legacy `for (var x = 1 in o)`
                if self.is_ident("in") && k == VarKind::Var && decls.len() == 1 {
                    self.advance()?;
                    let right = self.parse_expression()?;
                    self.expect(p!(")"))?;
                    let body = self.parse_sub_statement()?;
                    let d = decls.pop().unwrap();
                    return Ok(Stmt::ForIn { left: ForHead::Var(k, d.target), right: Box::new(right), body: Box::new(body) });
                }
                init = Some(ForInit::Var(k, decls));
            } else {
                let old = self.no_in;
                self.no_in = true;
                let start_tok = self.cur.clone();
                let e = self.parse_expression()?;
                self.no_in = old;
                if self.is_ident("of") || self.is_ident("in") {
                    let is_of = self.is_ident("of");
                    // `for (async of ...)` is not allowed; ignore
                    let _ = start_tok;
                    self.advance()?;
                    let pat = self.to_pattern(e)?;
                    let right = if is_of { self.parse_assign()? } else { self.parse_expression()? };
                    self.expect(p!(")"))?;
                    let body = self.parse_sub_statement()?;
                    let left = ForHead::Pat(pat);
                    return Ok(if is_of {
                        Stmt::ForOf { left, right: Box::new(right), body: Box::new(body), is_await }
                    } else {
                        Stmt::ForIn { left, right: Box::new(right), body: Box::new(body) }
                    });
                }
                init = Some(ForInit::Expr(e));
            }
        }
        self.expect(p!(";"))?;
        let test = if self.is(p!(";")) { None } else { Some(self.parse_expression()?) };
        self.expect(p!(";"))?;
        let update = if self.is(p!(")")) { None } else { Some(self.parse_expression()?) };
        self.expect(p!(")"))?;
        let body = self.parse_sub_statement()?;
        Ok(Stmt::For { init: init.map(Box::new), test: test.map(Box::new), update: update.map(Box::new), body: Box::new(body) })
    }

    fn parse_try(&mut self) -> PResult<Stmt> {
        self.advance()?;
        self.expect(p!("{"))?;
        let block = self.parse_block_body()?;
        let mut param = None;
        let mut handler = None;
        let mut finalizer = None;
        if self.eat_ident("catch")? {
            if self.eat(p!("("))? {
                param = Some(self.parse_binding_target()?);
                self.expect(p!(")"))?;
            }
            self.expect(p!("{"))?;
            handler = Some(self.parse_block_body()?);
        }
        if self.eat_ident("finally")? {
            self.expect(p!("{"))?;
            finalizer = Some(self.parse_block_body()?);
        }
        if handler.is_none() && finalizer.is_none() {
            return self.err("missing catch or finally");
        }
        Ok(Stmt::Try { block, param: param.map(Box::new), handler: handler.map(Box::new), finalizer: finalizer.map(Box::new) })
    }

    fn parse_switch(&mut self) -> PResult<Stmt> {
        self.advance()?;
        self.expect(p!("("))?;
        let d = self.parse_expression()?;
        self.expect(p!(")"))?;
        self.expect(p!("{"))?;
        let mut cases = Vec::new();
        while !self.eat(p!("}"))? {
            let test = if self.eat_ident("case")? {
                Some(self.parse_expression()?)
            } else if self.eat_ident("default")? {
                None
            } else {
                return self.err("expected case");
            };
            self.expect(p!(":"))?;
            let mut body = Vec::new();
            while !(self.is(p!("}")) || self.is_ident("case") || self.is_ident("default")) {
                if self.cur.tok == Tok::Eof {
                    return self.err("unexpected end of input");
                }
                { body.push(Stmt::Line(self.cur.line, self.cur.start as u32)); body.push(self.parse_statement_list_item()?); }
            }
            cases.push(Case { test, body });
        }
        Ok(Stmt::Switch(Box::new(d), cases))
    }

    fn parse_import(&mut self) -> PResult<Stmt> {
        self.advance()?; // import
        let mut specs = Vec::new();
        if let Tok::Str(s) = &self.cur.tok {
            let s = s.clone();
            self.advance()?;
            self.skip_import_attributes()?;
            self.semicolon()?;
            return Ok(Stmt::Import(Box::new(ImportDecl { source: s, specifiers: specs })));
        }
        if let Tok::Ident(_, _) = &self.cur.tok {
            if !self.is_ident("from") || true {
                if !matches!(self.cur.tok, Tok::Punct(_)) && !self.is(p!("*")) {
                    let local = self.binding_ident()?;
                    specs.push((Name::new("default"), local));
                    let _ = self.eat(p!(","))?;
                }
            }
        }
        if self.eat(p!("*"))? {
            if !self.eat_ident("as")? {
                return self.err("expected 'as'");
            }
            let local = self.binding_ident()?;
            specs.push((Name::new("*"), local));
        } else if self.eat(p!("{"))? {
            while !self.eat(p!("}"))? {
                let imported = match &self.cur.tok {
                    Tok::Str(s) => {
                        let s = s.clone();
                        self.advance()?;
                        s
                    }
                    _ => self.ident_name()?,
                };
                let local = if self.eat_ident("as")? { self.binding_ident()? } else { imported.clone() };
                specs.push((imported, local));
                if !self.is(p!("}")) {
                    self.expect(p!(","))?;
                }
            }
        }
        if !self.eat_ident("from")? {
            return self.err("expected 'from'");
        }
        let source = match &self.cur.tok {
            Tok::Str(s) => s.clone(),
            _ => return self.err("expected module name"),
        };
        self.advance()?;
        self.skip_import_attributes()?;
        self.semicolon()?;
        Ok(Stmt::Import(Box::new(ImportDecl { source, specifiers: specs })))
    }

    fn skip_import_attributes(&mut self) -> PResult<()> {
        if (self.is_ident("with") || self.is_ident("assert")) && !self.cur.nl_before {
            self.advance()?;
            self.expect(p!("{"))?;
            while !self.eat(p!("}"))? {
                self.advance()?;
            }
        }
        Ok(())
    }

    fn parse_export(&mut self) -> PResult<Stmt> {
        self.advance()?; // export
        if self.eat_ident("default")? {
            let e = if self.cur_is_keyword("function") {
                Expr::Function(self.parse_function(false, true, false)?)
            } else if self.is_ident("async") && matches!(&self.peek()?.tok, Tok::Ident(n, false) if n == "function") {
                self.advance()?;
                Expr::Function(self.parse_function(true, true, false)?)
            } else if self.cur_is_keyword("class") {
                Expr::Class(self.parse_class(false)?)
            } else {
                let e = self.parse_assign()?;
                self.semicolon()?;
                e
            };
            return Ok(Stmt::Export(Box::new(ExportDecl::Default(e))));
        }
        if self.eat(p!("*"))? {
            let alias = if self.eat_ident("as")? {
                Some(match &self.cur.tok {
                    Tok::Str(s) => {
                        let s = s.clone();
                        self.advance()?;
                        s
                    }
                    _ => self.ident_name()?,
                })
            } else {
                None
            };
            if !self.eat_ident("from")? {
                return self.err("expected 'from'");
            }
            let src = match &self.cur.tok {
                Tok::Str(s) => s.clone(),
                _ => return self.err("expected module name"),
            };
            self.advance()?;
            self.skip_import_attributes()?;
            self.semicolon()?;
            return Ok(Stmt::Export(Box::new(ExportDecl::All(alias, src))));
        }
        if self.eat(p!("{"))? {
            let mut specs = Vec::new();
            while !self.eat(p!("}"))? {
                let local = match &self.cur.tok {
                    Tok::Str(s) => {
                        let s = s.clone();
                        self.advance()?;
                        s
                    }
                    _ => self.ident_name()?,
                };
                let exported = if self.eat_ident("as")? {
                    match &self.cur.tok {
                        Tok::Str(s) => {
                            let s = s.clone();
                            self.advance()?;
                            s
                        }
                        _ => self.ident_name()?,
                    }
                } else {
                    local.clone()
                };
                specs.push((local, exported));
                if !self.is(p!("}")) {
                    self.expect(p!(","))?;
                }
            }
            let from = if self.eat_ident("from")? {
                let s = match &self.cur.tok {
                    Tok::Str(s) => s.clone(),
                    _ => return self.err("expected module name"),
                };
                self.advance()?;
                self.skip_import_attributes()?;
                Some(s)
            } else {
                for (l, _) in &specs {
                    let l = l.clone();
                    self.note_ref(&l);
                }
                None
            };
            self.semicolon()?;
            return Ok(Stmt::Export(Box::new(ExportDecl::Named(specs, from))));
        }
        let decl = self.parse_statement_list_item()?;
        match &decl {
            Stmt::Var(..) | Stmt::Function(_) | Stmt::Class(_) => {}
            _ => return self.err("bad export"),
        }
        Ok(Stmt::Export(Box::new(ExportDecl::Decl(decl))))
    }

    // ---------------------------------------------------------------- functions

    /// `function` keyword is current (async already consumed if `is_async`).
    fn parse_function(&mut self, is_async: bool, name_optional: bool, is_decl: bool) -> PResult<Box<Function>> {
        let start = if is_async { self.prev_start_of_async() } else { self.cur.start };
        self.advance()?; // function
        let is_gen = self.eat(p!("*"))?;
        let name = if let Tok::Ident(..) = &self.cur.tok {
            if self.is(p!("(")) {
                None
            } else {
                // `function yield(){}` etc.: name uses the outer context's rules
                Some(self.binding_ident()?)
            }
        } else {
            if is_decl && !name_optional {
                return self.err("function name required");
            }
            None
        };
        let mut f = self.parse_function_rest(is_async, is_gen, false, FnKind::Normal, start)?;
        f.name = name;
        Ok(f)
    }

    fn prev_start_of_async(&self) -> usize {
        // `async` was the previous token; find it by scanning back from the current token
        let src = self.lx.src.as_bytes();
        let mut p = self.cur.start;
        while p > 0 && (src[p - 1] as char).is_whitespace() {
            p -= 1;
        }
        p.saturating_sub(5)
    }

    /// Parses `(params) { body }` with a new function context.
    fn parse_function_rest(&mut self, is_async: bool, is_gen: bool, is_method: bool, kind: FnKind, start: usize) -> PResult<Box<Function>> {
        if !self.replay.is_empty() {
            if let Some(sk) = self.replay_match(self.cur.start) {
                let mut f = self.skip_lazy(sk)?;
                f.src_start = start;
                return Ok(Box::new(f));
            }
        }
        let key = self.cur.start;
        let key_line = self.cur.line;
        let strict = self.strict();
        self.fns.push(FnCtx::new(false, is_async, is_gen, strict));
        let old_no_in = self.no_in;
        self.no_in = false;
        let r = self.parse_params_and_body();
        self.no_in = old_no_in;
        let (params, rest, body, simple, body_strict) = match r {
            Ok(v) => v,
            Err(e) => {
                self.fns.pop();
                return Err(e);
            }
        };
        let ctx = self.fns.pop().unwrap();
        let mut f = Function::default();
        f.params = params;
        f.rest = rest;
        f.body = body;
        f.is_async = is_async;
        f.is_generator = is_gen;
        f.is_method = is_method;
        f.strict = strict || body_strict;
        f.simple_params = simple;
        f.kind = kind;
        f.src_start = start;
        f.src_end = self.prev_end;
        if self.lazy_ok(&f, &ctx) {
            return Ok(Box::new(self.finish_lazy(f, ctx, key, key_line)));
        }
        self.finish_fn(&mut f, ctx);
        Ok(Box::new(f))
    }

    fn take_ctx(f: &mut Function, ctx: &mut FnCtx) {
        f.uses_arguments = ctx.uses_arguments && !ctx.is_arrow;
        f.arrow_uses_this = ctx.arrow_uses_this;
        f.has_eval = ctx.has_eval;
        f.inner_refs = core::mem::replace(&mut ctx.inner, fx_set());
    }

    fn finish_fn(&mut self, f: &mut Function, mut ctx: FnCtx) {
        Self::take_ctx(f, &mut ctx);
        // propagate references to the parent: every name this function (and its children)
        // uses without declaring it may be a captured binding of an outer function.
        let refs = Self::refs_up(f, &ctx);
        if let Some(parent) = self.fns.last_mut() {
            for n in refs {
                parent.inner.get_or_insert(n);
            }
            if ctx.has_eval {
                parent.has_eval = true;
            }
            // lazy functions inside an eager one belong to the nearest lazy ancestor
            parent.skels.append(&mut ctx.skels);
        }
    }

    fn finish_lazy(&mut self, mut f: Function, mut ctx: FnCtx, key: usize, line: u32) -> Function {
        Self::take_ctx(&mut f, &mut ctx);
        self.make_lazy(f, ctx, key, line)
    }

    /// Line of byte `from`, given that byte `to` (after it) is on line `to_line`.
    fn line_before(&self, from: usize, to: usize, to_line: u32) -> u32 {
        let b = self.lx.src.as_bytes();
        let (from, to) = (from.min(b.len()), to.min(b.len()));
        if from >= to {
            return to_line;
        }
        let mut n = 0u32;
        let mut i = from;
        while i < to {
            match b[i] {
                b'\n' => n += 1,
                b'\r' => {
                    n += 1;
                    if i + 1 < to && b[i + 1] == b'\n' {
                        i += 1;
                    }
                }
                0xE2 if i + 2 < to && b[i + 1] == 0x80 && (b[i + 2] == 0xA8 || b[i + 2] == 0xA9) => {
                    n += 1;
                    i += 2;
                }
                _ => {}
            }
            i += 1;
        }
        to_line.saturating_sub(n)
    }

    /// Non-simple arrow parameters were parsed in the outer context: their names count as
    /// captured there.
    fn arrow_param_names(&mut self, names: Option<NameSet>) {
        if let Some(names) = names {
            if let Some(parent) = self.fns.last_mut() {
                for n in names {
                    parent.inner.insert(n);
                }
            }
        }
    }

    fn parse_params_and_body(&mut self) -> PResult<(Vec<Pat>, Option<Pat>, Vec<Stmt>, bool, bool)> {
        self.expect(p!("("))?;
        let mut params = Vec::new();
        let mut rest = None;
        let mut simple = true;
        while !self.eat(p!(")"))? {
            if self.eat(p!("..."))? {
                rest = Some(self.parse_binding_target()?);
                simple = false;
                let _ = self.eat(p!(","))?;
                self.expect(p!(")"))?;
                break;
            }
            let p = self.parse_binding_element()?;
            if !matches!(p, Pat::Ident(_)) {
                simple = false;
            }
            params.push(p);
            if !self.is(p!(")")) {
                self.expect(p!(","))?;
            }
        }
        self.expect(p!("{"))?;
        let mut body = Vec::new();
        let strict = self.parse_directives(&mut body)?;
        while !self.is(p!("}")) {
            if self.cur.tok == Tok::Eof {
                return self.err("unexpected end of input");
            }
            { body.push(Stmt::Line(self.cur.line, self.cur.start as u32)); body.push(self.parse_statement_list_item()?); }
        }
        self.advance()?;
        Ok((params, rest, body, simple, strict))
    }

    /// Arrow function after its parameters were parsed; current token is `=>`.
    fn parse_arrow_body(&mut self, params: Vec<Pat>, rest: Option<Pat>, is_async: bool, start: usize) -> PResult<Expr> {
        let simple = rest.is_none() && params.iter().all(|p| matches!(p, Pat::Ident(_)));
        let param_names = if simple {
            None
        } else {
            // defaults were parsed in the outer context: treat their names as captured
            let mut names = fx_set();
            for p in &params {
                crate::visit::pat_idents(p, &mut names);
            }
            if let Some(r) = &rest {
                crate::visit::pat_idents(r, &mut names);
            }
            Some(names)
        };
        if !self.replay.is_empty() {
            if let Some(sk) = self.replay_match(self.cur.start) {
                let mut f = self.skip_lazy(sk)?;
                f.src_start = start;
                self.arrow_param_names(param_names);
                return Ok(Expr::Arrow(Box::new(f)));
            }
        }
        let key = self.cur.start;
        let key_line = self.cur.line;
        self.expect(p!("=>"))?;
        let strict = self.strict();
        // The parameters were parsed in the outer context: their references (defaults)
        // were noted there, which is fine (conservative).
        let mut ctx = FnCtx::new(true, is_async, false, strict);
        // arrow keeps class-field context
        ctx.in_class_field = self.fns.last().map(|f| f.in_class_field).unwrap_or(false);
        self.fns.push(ctx);
        let r: PResult<(Vec<Stmt>, bool)> = (|| {
            if self.is(p!("{")) {
                self.advance()?;
                let mut body = Vec::new();
                let strict = self.parse_directives(&mut body)?;
                while !self.is(p!("}")) {
                    if self.cur.tok == Tok::Eof {
                        return self.err("unexpected end of input");
                    }
                    { body.push(Stmt::Line(self.cur.line, self.cur.start as u32)); body.push(self.parse_statement_list_item()?); }
                }
                self.advance()?;
                Ok((body, strict))
            } else {
                let old = self.no_in;
                let e = self.parse_assign()?;
                self.no_in = old;
                Ok((vec![Stmt::Return(Some(e))], false))
            }
        })();
        let (body, body_strict) = match r {
            Ok(v) => v,
            Err(e) => {
                self.fns.pop();
                return Err(e);
            }
        };
        let ctx = self.fns.pop().unwrap();
        let mut f = Function::default();
        f.params = params;
        f.rest = rest;
        f.body = body;
        f.is_arrow = true;
        f.is_async = is_async;
        f.strict = strict || body_strict;
        f.simple_params = simple;
        f.src_start = start;
        f.src_end = self.prev_end;
        // `this` / `arguments` inside the arrow are references to the outer function
        let uses_this = ctx.uses_this;
        let f = if self.lazy_ok(&f, &ctx) {
            // a re-parse of the arrow starts at its parameters
            let line = self.line_before(start, key, key_line);
            self.finish_lazy(f, ctx, key, line)
        } else {
            self.finish_fn(&mut f, ctx);
            f
        };
        self.arrow_param_names(param_names);
        if uses_this {
            if let Some(p) = self.fns.last_mut() {
                p.uses_this = true;
                if !p.is_arrow {
                    p.arrow_uses_this = true;
                }
                p.refs.get_or_insert_with("this", Name::new);
            }
        }
        Ok(Expr::Arrow(Box::new(f)))
    }

    // ---------------------------------------------------------------- classes

    fn parse_class(&mut self, is_decl: bool) -> PResult<Box<Class>> {
        let start = self.cur.start;
        self.advance()?; // class
        let name = if let Tok::Ident(n, _) = &self.cur.tok {
            if n != "extends" {
                Some(self.binding_ident()?)
            } else {
                None
            }
        } else {
            None
        };
        if is_decl && name.is_none() {
            return self.err("class name required");
        }
        // class bodies are strict
        let old_strict = self.strict();
        self.ctx().strict = true;
        let extends = if self.eat_ident("extends")? { Some(self.parse_lhs_expression()?) } else { None };
        self.expect(p!("{"))?;
        self.in_class += 1;
        let mut members = Vec::new();
        let mut constructor = None;
        let r: PResult<()> = (|| {
            while !self.eat(p!("}"))? {
                if self.eat(p!(";"))? {
                    continue;
                }
                let mut is_static = false;
                if self.is_ident("static") {
                    let nt = self.peek()?.clone();
                    if !matches!(nt.tok, Tok::Punct(p!("(")) | Tok::Punct(p!("=")) | Tok::Punct(p!(";")) | Tok::Punct(p!("}"))) {
                        self.advance()?;
                        is_static = true;
                        if self.is(p!("{")) {
                            // static block
                            let st = self.cur.start;
                            self.fns.push(FnCtx::new(false, false, false, true));
                            self.ctx().in_class_field = true;
                            self.advance()?;
                            let body = match self.parse_block_body() {
                                Ok(b) => b,
                                Err(e) => {
                                    self.fns.pop();
                                    return Err(e);
                                }
                            };
                            let ctx = self.fns.pop().unwrap();
                            let mut f = Function::default();
                            f.body = body;
                            f.strict = true;
                            f.is_method = true;
                            f.simple_params = true;
                            f.src_start = st;
                            f.src_end = self.prev_end;
                            f.kind = FnKind::ClassField;
                            self.finish_fn(&mut f, ctx);
                            members.push(ClassMember::StaticBlock(Box::new(f)));
                            continue;
                        }
                    }
                }
                let mstart = self.cur.start;
                let mut is_async = false;
                let mut is_gen = false;
                let mut kind = MethodKind::Method;
                if self.is_ident("async") {
                    let nt = self.peek()?.clone();
                    if !nt.nl_before && !matches!(nt.tok, Tok::Punct(p!("(")) | Tok::Punct(p!("=")) | Tok::Punct(p!(";")) | Tok::Punct(p!("}"))) {
                        self.advance()?;
                        is_async = true;
                    }
                }
                if self.eat(p!("*"))? {
                    is_gen = true;
                }
                if !is_async && !is_gen && (self.is_ident("get") || self.is_ident("set")) {
                    let nt = self.peek()?.clone();
                    if !matches!(nt.tok, Tok::Punct(p!("(")) | Tok::Punct(p!("=")) | Tok::Punct(p!(";")) | Tok::Punct(p!("}"))) {
                        kind = if self.is_ident("get") { MethodKind::Get } else { MethodKind::Set };
                        self.advance()?;
                    }
                }
                let key = match &self.cur.tok {
                    Tok::PrivateName(n) => {
                        let n = n.clone();
                        self.advance()?;
                        PropKey::Private(n)
                    }
                    _ => self.parse_prop_key()?.0,
                };
                if self.is(p!("(")) {
                    let is_ctor = !is_static && matches!(&key, PropKey::Name(n) if n == "constructor") && kind == MethodKind::Method;
                    let fk = if is_ctor {
                        if extends.is_some() {
                            FnKind::DerivedConstructor
                        } else {
                            FnKind::ClassConstructor
                        }
                    } else {
                        match kind {
                            MethodKind::Get => FnKind::Getter,
                            MethodKind::Set => FnKind::Setter,
                            _ => FnKind::Normal,
                        }
                    };
                    let f = self.parse_function_rest(is_async, is_gen, true, fk, mstart)?;
                    if is_ctor {
                        constructor = Some(f);
                    } else {
                        members.push(ClassMember::Method { key, func: f, is_static, kind });
                    }
                } else {
                    // field
                    let value = if self.eat(p!("="))? {
                        let st = self.cur.start;
                        self.fns.push(FnCtx::new(false, false, false, true));
                        self.ctx().in_class_field = true;
                        let e = match self.parse_assign() {
                            Ok(e) => e,
                            Err(err) => {
                                self.fns.pop();
                                return Err(err);
                            }
                        };
                        let ctx = self.fns.pop().unwrap();
                        let mut f = Function::default();
                        f.body = vec![Stmt::Return(Some(e))];
                        f.strict = true;
                        f.is_method = true;
                        f.simple_params = true;
                        f.src_start = st;
                        f.src_end = self.prev_end;
                        f.kind = FnKind::ClassField;
                        self.finish_fn(&mut f, ctx);
                        Some(Box::new(f))
                    } else {
                        None
                    };
                    self.semicolon()?;
                    members.push(ClassMember::Field { key, value, is_static });
                }
            }
            Ok(())
        })();
        self.in_class -= 1;
        self.ctx().strict = old_strict;
        r?;
        Ok(Box::new(Class { name, extends, constructor, members, src_start: start, src_end: self.prev_end }))
    }

    // ---------------------------------------------------------------- expressions

    pub fn parse_expression(&mut self) -> PResult<Expr> {
        let e = self.parse_assign()?;
        if self.is(p!(",")) {
            let mut v = vec![e];
            while self.eat(p!(","))? {
                v.push(self.parse_assign()?);
            }
            return Ok(Expr::Seq(v));
        }
        Ok(e)
    }

    fn parse_assign(&mut self) -> PResult<Expr> {
        self.depth += 1;
        if self.depth > MAX_NESTING {
            self.depth -= 1;
            return self.err("expression nested too deeply");
        }
        let r = self.parse_assign_inner();
        self.depth -= 1;
        r
    }

    fn parse_assign_inner(&mut self) -> PResult<Expr> {
        // arrow function shortcuts: `x =>`, `async x =>`, `async (..) =>`
        if let Tok::Ident(n, esc) = &self.cur.tok {
            let esc = *esc;
            let (is_yield, is_async, reserved) = (n == "yield", n == "async", is_reserved(n));
            if is_yield && self.in_generator() && !esc {
                return self.parse_yield();
            }
            if !reserved || esc {
                let nt = self.peek()?;
                let (arrow, nl, ident_next) = (matches!(nt.tok, Tok::Punct(p!("=>"))), nt.nl_before, matches!(&nt.tok, Tok::Ident(n2, _) if n2 != "function"));
                if arrow && !nl {
                    let start = self.cur.start;
                    let name = self.binding_ident()?;
                    return self.parse_arrow_body(vec![Pat::Ident(name)], None, false, start);
                }
                if is_async && !esc && !nl {
                    {
                        if ident_next {
                            // async x => ...
                            let start = self.cur.start;
                            let save = (self.cur.clone(), self.lx.pos, self.lx.line, self.peeked.clone());
                            self.advance()?;
                            let name = self.binding_ident()?;
                            if self.is(p!("=>")) && !self.cur.nl_before {
                                return self.parse_arrow_body(vec![Pat::Ident(name)], None, true, start);
                            }
                            self.cur = save.0;
                            self.lx.pos = save.1;
                            self.lx.line = save.2;
                            self.peeked = save.3;
                        }
                    }
                }
            }
        }
        let start_tok_start = self.cur.start;
        let lhs = self.parse_conditional()?;
        if matches!(lhs, Expr::Arrow(_)) {
            return Ok(lhs);
        }
        let op = match &self.cur.tok {
            Tok::Punct(p) => match *p {
                p!("=") => Some(AssignOp::Assign),
                p!("+=") => Some(AssignOp::Bin(BinOp::Add)),
                p!("-=") => Some(AssignOp::Bin(BinOp::Sub)),
                p!("*=") => Some(AssignOp::Bin(BinOp::Mul)),
                p!("/=") => Some(AssignOp::Bin(BinOp::Div)),
                p!("%=") => Some(AssignOp::Bin(BinOp::Mod)),
                p!("**=") => Some(AssignOp::Bin(BinOp::Exp)),
                p!("<<=") => Some(AssignOp::Bin(BinOp::Shl)),
                p!(">>=") => Some(AssignOp::Bin(BinOp::Shr)),
                p!(">>>=") => Some(AssignOp::Bin(BinOp::UShr)),
                p!("&=") => Some(AssignOp::Bin(BinOp::BitAnd)),
                p!("|=") => Some(AssignOp::Bin(BinOp::BitOr)),
                p!("^=") => Some(AssignOp::Bin(BinOp::BitXor)),
                p!("&&=") => Some(AssignOp::Log(LogOp::And)),
                p!("||=") => Some(AssignOp::Log(LogOp::Or)),
                p!("??=") => Some(AssignOp::Log(LogOp::Nullish)),
                _ => None,
            },
            _ => None,
        };
        let _ = start_tok_start;
        if let Some(op) = op {
            self.advance()?;
            let target = if op == AssignOp::Assign {
                self.to_pattern(lhs)?
            } else {
                match lhs {
                    Expr::Ident(_) | Expr::Member { .. } | Expr::SuperMember(_) => Pat::Expr(Box::new(lhs)),
                    _ => return self.err("invalid assignment target"),
                }
            };
            let rhs = self.parse_assign()?;
            return Ok(Expr::Assign(op, Box::new(target), Box::new(rhs)));
        }
        Ok(lhs)
    }

    fn parse_yield(&mut self) -> PResult<Expr> {
        self.advance()?;
        if self.cur.nl_before || self.is(p!(")")) || self.is(p!("]")) || self.is(p!("}")) || self.is(p!(",")) || self.is(p!(";")) || self.is(p!(":")) || self.cur.tok == Tok::Eof || self.is_ident("in") {
            return Ok(Expr::Yield(None, false));
        }
        let delegate = self.eat(p!("*"))?;
        let e = self.parse_assign()?;
        Ok(Expr::Yield(Some(Box::new(e)), delegate))
    }

    /// Converts an expression (cover grammar) into an assignment pattern.
    fn to_pattern(&mut self, e: Expr) -> PResult<Pat> {
        Ok(match e {
            Expr::Ident(n) => Pat::Ident(n),
            Expr::Member { .. } | Expr::SuperMember(_) => Pat::Expr(Box::new(e)),
            Expr::Array(items) => {
                let mut elems = Vec::new();
                let mut rest = None;
                let n = items.len();
                for (i, it) in items.into_iter().enumerate() {
                    match it {
                        None => elems.push(None),
                        Some(ExprOrSpread::Expr(x)) => elems.push(Some(self.to_pattern(x)?)),
                        Some(ExprOrSpread::Spread(x)) => {
                            if i + 1 != n {
                                return self.err("rest element must be last");
                            }
                            rest = Some(Box::new(self.to_pattern(x)?));
                        }
                    }
                }
                Pat::Array(elems, rest)
            }
            Expr::Object(props) => {
                let mut out = Vec::new();
                let mut rest = None;
                for p in props {
                    match p {
                        PropDef::Init(k, v) => out.push((k, self.to_pattern(v)?)),
                        PropDef::Proto(v) => out.push((PropKey::Name(Name::new("__proto__")), self.to_pattern(v)?)),
                        PropDef::Shorthand(n, d) => {
                            let mut p = Pat::Ident(n.clone());
                            if let Some(d) = d {
                                p = Pat::Default(Box::new(p), d);
                            }
                            out.push((PropKey::Name(n), p));
                        }
                        PropDef::Spread(x) => rest = Some(Box::new(self.to_pattern(x)?)),
                        _ => return self.err("invalid destructuring target"),
                    }
                }
                Pat::Object(out, rest)
            }
            Expr::Assign(AssignOp::Assign, target, value) => Pat::Default(target, value),
            _ => return self.err("invalid assignment target"),
        })
    }

    fn parse_conditional(&mut self) -> PResult<Expr> {
        let test = self.parse_binary(0)?;
        if matches!(test, Expr::Arrow(_)) {
            return Ok(test);
        }
        if self.is(p!("?")) {
            self.advance()?;
            let old = self.no_in;
            self.no_in = false;
            let cons = self.parse_assign()?;
            self.no_in = old;
            self.expect(p!(":"))?;
            let alt = self.parse_assign()?;
            return Ok(Expr::Cond(Box::new(test), Box::new(cons), Box::new(alt)));
        }
        Ok(test)
    }

    fn bin_op(&self) -> Option<(u8, Result<BinOp, LogOp>)> {
        let t = match &self.cur.tok {
            Tok::Punct(p) => *p,
            Tok::Ident(n, false) if n == "instanceof" => return Some((10, Ok(BinOp::InstanceOf))),
            Tok::Ident(n, false) if n == "in" && !self.no_in => return Some((10, Ok(BinOp::In))),
            _ => return None,
        };
        Some(match t {
            p!("??") => (1, Err(LogOp::Nullish)),
            p!("||") => (2, Err(LogOp::Or)),
            p!("&&") => (3, Err(LogOp::And)),
            p!("|") => (4, Ok(BinOp::BitOr)),
            p!("^") => (5, Ok(BinOp::BitXor)),
            p!("&") => (6, Ok(BinOp::BitAnd)),
            p!("==") => (7, Ok(BinOp::Eq)),
            p!("!=") => (7, Ok(BinOp::Ne)),
            p!("===") => (7, Ok(BinOp::StrictEq)),
            p!("!==") => (7, Ok(BinOp::StrictNe)),
            p!("<") => (10, Ok(BinOp::Lt)),
            p!(">") => (10, Ok(BinOp::Gt)),
            p!("<=") => (10, Ok(BinOp::Le)),
            p!(">=") => (10, Ok(BinOp::Ge)),
            p!("<<") => (11, Ok(BinOp::Shl)),
            p!(">>") => (11, Ok(BinOp::Shr)),
            p!(">>>") => (11, Ok(BinOp::UShr)),
            p!("+") => (12, Ok(BinOp::Add)),
            p!("-") => (12, Ok(BinOp::Sub)),
            p!("*") => (13, Ok(BinOp::Mul)),
            p!("/") => (13, Ok(BinOp::Div)),
            p!("%") => (13, Ok(BinOp::Mod)),
            p!("**") => (14, Ok(BinOp::Exp)),
            _ => return None,
        })
    }

    fn parse_binary(&mut self, min_prec: u8) -> PResult<Expr> {
        // `#x in obj`
        let mut left = if let Tok::PrivateName(n) = &self.cur.tok {
            let n = n.clone();
            self.advance()?;
            if !self.is_ident("in") {
                return self.err("unexpected private name");
            }
            self.advance()?;
            let r = self.parse_binary(11)?;
            Expr::PrivateIn(n, Box::new(r))
        } else {
            self.parse_unary()?
        };
        if matches!(left, Expr::Arrow(_)) {
            return Ok(left);
        }
        loop {
            let Some((prec, op)) = self.bin_op() else { break };
            if prec < min_prec {
                break;
            }
            self.advance()?;
            let right = if prec == 14 { self.parse_binary(14)? } else { self.parse_binary(prec + 1)? };
            left = match op {
                Ok(b) => Expr::Binary(b, Box::new(left), Box::new(right)),
                Err(l) => Expr::Logical(l, Box::new(left), Box::new(right)),
            };
        }
        Ok(left)
    }

    fn parse_unary(&mut self) -> PResult<Expr> {
        let op = match &self.cur.tok {
            Tok::Punct(p!("!")) => Some(UnOp::Not),
            Tok::Punct(p!("-")) => Some(UnOp::Neg),
            Tok::Punct(p!("+")) => Some(UnOp::Plus),
            Tok::Punct(p!("~")) => Some(UnOp::BitNot),
            Tok::Ident(n, false) if n == "typeof" => Some(UnOp::Typeof),
            Tok::Ident(n, false) if n == "void" => Some(UnOp::Void),
            Tok::Ident(n, false) if n == "delete" => Some(UnOp::Delete),
            _ => None,
        };
        if let Some(op) = op {
            self.advance()?;
            let e = self.parse_unary()?;
            return Ok(Expr::Unary(op, Box::new(e)));
        }
        if self.is(p!("++")) || self.is(p!("--")) {
            let inc = self.is(p!("++"));
            self.advance()?;
            let e = self.parse_unary()?;
            if !matches!(e, Expr::Ident(_) | Expr::Member { .. } | Expr::SuperMember(_)) {
                return self.err("invalid update target");
            }
            return Ok(Expr::Update { inc, prefix: true, target: Box::new(e) });
        }
        if self.is_ident("await") && (self.in_async() || (self.is_module && self.fns.len() == 1)) {
            self.advance()?;
            let e = self.parse_unary()?;
            return Ok(Expr::Await(Box::new(e)));
        }
        let e = self.parse_postfix()?;
        Ok(e)
    }

    fn parse_postfix(&mut self) -> PResult<Expr> {
        let e = self.parse_lhs_expression_full(true)?;
        if matches!(e, Expr::Arrow(_)) {
            return Ok(e);
        }
        if (self.is(p!("++")) || self.is(p!("--"))) && !self.cur.nl_before {
            let inc = self.is(p!("++"));
            if !matches!(e, Expr::Ident(_) | Expr::Member { .. } | Expr::SuperMember(_)) {
                return self.err("invalid update target");
            }
            self.advance()?;
            return Ok(Expr::Update { inc, prefix: false, target: Box::new(e) });
        }
        Ok(e)
    }

    fn parse_lhs_expression(&mut self) -> PResult<Expr> {
        self.parse_lhs_expression_full(true)
    }

    fn parse_args(&mut self) -> PResult<Vec<ExprOrSpread>> {
        // current token is '('
        self.advance()?;
        let old = self.no_in;
        self.no_in = false;
        let mut args = Vec::new();
        while !self.eat(p!(")"))? {
            if self.eat(p!("..."))? {
                args.push(ExprOrSpread::Spread(self.parse_assign()?));
            } else {
                args.push(ExprOrSpread::Expr(self.parse_assign()?));
            }
            if !self.is(p!(")")) {
                self.expect(p!(","))?;
            }
        }
        self.no_in = old;
        Ok(args)
    }

    /// Member / call / new chains.
    fn parse_lhs_expression_full(&mut self, allow_call: bool) -> PResult<Expr> {
        let mut e;
        if self.cur_is_keyword("new") {
            let start_line_tok = self.cur.clone();
            self.advance()?;
            if self.is(p!(".")) {
                self.advance()?;
                let n = self.ident_name()?;
                if n != "target" {
                    return self.err("expected new.target");
                }
                let _ = start_line_tok;
                e = Expr::NewTarget;
                self.note_this();
            } else {
                let callee = self.parse_lhs_expression_full(false)?;
                let args = if self.is(p!("(")) { self.parse_args()? } else { Vec::new() };
                e = Expr::New(Box::new(callee), args);
            }
        } else if self.cur_is_keyword("super") {
            self.advance()?;
            self.note_this();
            if self.is(p!("(")) {
                let args = self.parse_args()?;
                e = Expr::SuperCall(args);
            } else if self.eat(p!("."))? {
                let n = self.ident_name()?;
                e = Expr::SuperMember(MemberProp::Name(n));
            } else if self.eat(p!("["))? {
                let k = self.parse_expression()?;
                self.expect(p!("]"))?;
                e = Expr::SuperMember(MemberProp::Computed(Box::new(k)));
            } else {
                return self.err("unexpected super");
            }
        } else if self.cur_is_keyword("import") {
            self.advance()?;
            if self.eat(p!("."))? {
                let n = self.ident_name()?;
                if n != "meta" {
                    return self.err("expected import.meta");
                }
                e = Expr::ImportMeta;
            } else {
                self.expect(p!("("))?;
                let a = self.parse_assign()?;
                if self.eat(p!(","))? && !self.is(p!(")")) {
                    let _ = self.parse_assign()?;
                    let _ = self.eat(p!(","))?;
                }
                self.expect(p!(")"))?;
                e = Expr::Import(Box::new(a));
            }
        } else {
            e = self.parse_primary()?;
            if matches!(e, Expr::Arrow(_)) {
                return Ok(e);
            }
        }
        let mut in_opt = false;
        loop {
            match &self.cur.tok {
                Tok::Punct(p!(".")) => {
                    self.advance()?;
                    if let Tok::PrivateName(n) = &self.cur.tok {
                        let n = n.clone();
                        self.advance()?;
                        e = Expr::Member { obj: Box::new(e), prop: MemberProp::Private(n), optional: false };
                    } else {
                        let n = self.ident_name()?;
                        e = Expr::Member { obj: Box::new(e), prop: MemberProp::Name(n), optional: false };
                    }
                }
                Tok::Punct(p!("?.")) => {
                    if !allow_call {
                        return self.err("optional chain in new");
                    }
                    self.advance()?;
                    in_opt = true;
                    if self.is(p!("(")) {
                        let args = self.parse_args()?;
                        e = Expr::Call { callee: Box::new(e), args, optional: true };
                    } else if self.eat(p!("["))? {
                        let old = self.no_in;
                        self.no_in = false;
                        let k = self.parse_expression()?;
                        self.no_in = old;
                        self.expect(p!("]"))?;
                        e = Expr::Member { obj: Box::new(e), prop: MemberProp::Computed(Box::new(k)), optional: true };
                    } else if let Tok::PrivateName(n) = &self.cur.tok {
                        let n = n.clone();
                        self.advance()?;
                        e = Expr::Member { obj: Box::new(e), prop: MemberProp::Private(n), optional: true };
                    } else {
                        let n = self.ident_name()?;
                        e = Expr::Member { obj: Box::new(e), prop: MemberProp::Name(n), optional: true };
                    }
                }
                Tok::Punct(p!("[")) => {
                    self.advance()?;
                    let old = self.no_in;
                    self.no_in = false;
                    let k = self.parse_expression()?;
                    self.no_in = old;
                    self.expect(p!("]"))?;
                    e = Expr::Member { obj: Box::new(e), prop: MemberProp::Computed(Box::new(k)), optional: false };
                }
                Tok::Punct(p!("(")) if allow_call => {
                    let args = self.parse_args()?;
                    if matches!(&e, Expr::Ident(n) if n == "eval") {
                        self.ctx().has_eval = true;
                    }
                    e = Expr::Call { callee: Box::new(e), args, optional: false };
                }
                Tok::Template(..) => {
                    if in_opt {
                        return self.err("tagged template in optional chain");
                    }
                    let (cooked, raw, exprs) = self.parse_template_parts()?;
                    e = Expr::Tagged(Box::new((e, cooked, raw, exprs)));
                }
                _ => break,
            }
        }
        if in_opt {
            e = Expr::OptChain(Box::new(e));
        }
        Ok(e)
    }

    fn parse_template_parts(&mut self) -> PResult<(Vec<Option<String>>, Vec<String>, Vec<Expr>)> {
        let mut cooked = Vec::new();
        let mut raws = Vec::new();
        let mut exprs = Vec::new();
        loop {
            let (c, r, tail) = match &self.cur.tok {
                Tok::Template(cr, t) => (cr.0.clone(), cr.1.clone(), *t),
                _ => return self.err("expected template"),
            };
            cooked.push(c);
            raws.push(r);
            if tail {
                self.advance()?;
                break;
            }
            self.advance()?;
            let old = self.no_in;
            self.no_in = false;
            exprs.push(self.parse_expression()?);
            self.no_in = old;
            if !self.is(p!("}")) {
                return self.err("expected '}' in template");
            }
            self.peeked = None;
            let t = self.lx.rescan_template(self.cur.start)?;
            self.cur = t;
        }
        Ok((cooked, raws, exprs))
    }

    fn parse_primary(&mut self) -> PResult<Expr> {
        match &self.cur.tok {
            Tok::Num(n) => {
                let n = *n;
                self.advance()?;
                Ok(Expr::Num(n))
            }
            Tok::BigInt(_) | Tok::Str(_) => Ok(match self.advance_take()? {
                Tok::BigInt(s) => Expr::BigInt(s),
                Tok::Str(s) => Expr::Str(s),
                _ => unreachable!(),
            }),
            Tok::Template(..) => {
                let (cooked, _raw, exprs) = self.parse_template_parts()?;
                let mut strs = Vec::new();
                for c in cooked {
                    match c {
                        Some(s) => strs.push(s),
                        None => return self.err("bad escape in template"),
                    }
                }
                Ok(Expr::Template(Box::new((strs, exprs))))
            }
            Tok::Punct(p!("/")) | Tok::Punct(p!("/=")) => {
                self.peeked = None;
                let t = self.lx.rescan_regex(self.cur.start)?;
                let (p, f) = match &t.tok {
                    Tok::Regex(pf) => (pf.0.clone(), pf.1.clone()),
                    _ => unreachable!(),
                };
                self.cur = t;
                self.advance()?;
                Ok(Expr::Regex(Box::new((p, f))))
            }
            Tok::Punct(p!("(")) => self.parse_paren(),
            Tok::Punct(p!("[")) => {
                self.advance()?;
                let old = self.no_in;
                self.no_in = false;
                let mut items = Vec::new();
                loop {
                    if self.eat(p!("]"))? {
                        break;
                    }
                    if self.is(p!(",")) {
                        self.advance()?;
                        items.push(None);
                        continue;
                    }
                    if self.eat(p!("..."))? {
                        items.push(Some(ExprOrSpread::Spread(self.parse_assign()?)));
                    } else {
                        items.push(Some(ExprOrSpread::Expr(self.parse_assign()?)));
                    }
                    if !self.is(p!("]")) {
                        self.expect(p!(","))?;
                    }
                }
                self.no_in = old;
                Ok(Expr::Array(items))
            }
            Tok::Punct(p!("{")) => self.parse_object_literal(),
            Tok::Punct(p!("#")) => self.err("unexpected '#'"),
            Tok::Ident(n, esc) => {
                if !*esc {
                    match n.as_str() {
                        "function" => {
                            let f = self.parse_function(false, true, false)?;
                            return Ok(Expr::Function(f));
                        }
                        "async" => {
                            let nt = self.peek()?.clone();
                            if !nt.nl_before && matches!(&nt.tok, Tok::Ident(n2, false) if n2 == "function") {
                                self.advance()?;
                                let f = self.parse_function(true, true, false)?;
                                return Ok(Expr::Function(f));
                            }
                            if !nt.nl_before && matches!(nt.tok, Tok::Punct(p!("("))) {
                                // async arrow or call to a function named async
                                let start = self.cur.start;
                                self.advance()?;
                                return self.parse_paren_async(start);
                            }
                        }
                        "class" => {
                            let c = self.parse_class(false)?;
                            return Ok(Expr::Class(c));
                        }
                        "this" => {
                            self.advance()?;
                            self.note_this();
                            return Ok(Expr::This);
                        }
                        "null" => {
                            self.advance()?;
                            return Ok(Expr::Null);
                        }
                        "true" => {
                            self.advance()?;
                            return Ok(Expr::Bool(true));
                        }
                        "false" => {
                            self.advance()?;
                            return Ok(Expr::Bool(false));
                        }
                        _ => {}
                    }
                    if let Tok::Ident(n, _) = &self.cur.tok {
                        if is_reserved(n) {
                            return self.err("unexpected keyword");
                        }
                    }
                }
                let Tok::Ident(n, _) = self.advance_take()? else { unreachable!() };
                self.note_ref(&n);
                Ok(Expr::Ident(n))
            }
            _ => self.err("unexpected token"),
        }
    }

    /// `(` ... `)` : parenthesized expression or arrow parameters.
    fn parse_paren(&mut self) -> PResult<Expr> {
        let start = self.cur.start;
        self.advance()?; // (
        if self.is(p!(")")) {
            self.advance()?;
            if self.is(p!("=>")) && !self.cur.nl_before {
                return self.parse_arrow_body(Vec::new(), None, false, start);
            }
            return self.err("unexpected ')'");
        }
        let old = self.no_in;
        self.no_in = false;
        let mut items = Vec::new();
        let mut trailing_comma = false;
        loop {
            if self.eat(p!("..."))? {
                let t = self.parse_binding_target()?;
                items.push(Expr::Spread(Box::new(pat_to_expr_marker(t))));
                let _ = self.eat(p!(","))?;
                break;
            }
            items.push(self.parse_assign()?);
            if self.eat(p!(","))? {
                if self.is(p!(")")) {
                    trailing_comma = true;
                    break;
                }
                continue;
            }
            break;
        }
        self.no_in = old;
        self.expect(p!(")"))?;
        if self.is(p!("=>")) && !self.cur.nl_before {
            let (params, rest) = self.items_to_params(items)?;
            return self.parse_arrow_body(params, rest, false, start);
        }
        if trailing_comma || items.iter().any(|e| matches!(e, Expr::Spread(_))) {
            return self.err("unexpected ')'");
        }
        if items.len() == 1 && !matches!(items[0], Expr::Arrow(_)) {
            return Ok(items.pop().unwrap());
        }
        Ok(Expr::Seq(items))
    }

    /// After `async`, current token is `(`.
    fn parse_paren_async(&mut self, start: usize) -> PResult<Expr> {
        self.advance()?; // (
        let mut items = Vec::new();
        let mut has_spread = false;
        while !self.is(p!(")")) {
            if self.eat(p!("..."))? {
                let e = self.parse_assign()?;
                items.push(Expr::Spread(Box::new(e)));
                has_spread = true;
            } else {
                items.push(self.parse_assign()?);
            }
            if !self.is(p!(")")) {
                self.expect(p!(","))?;
            }
        }
        self.advance()?; // )
        if self.is(p!("=>")) && !self.cur.nl_before {
            let (params, rest) = self.items_to_params(items)?;
            return self.parse_arrow_body(params, rest, true, start);
        }
        // a call of something named `async`
        self.note_ref("async");
        let _ = has_spread;
        let args = items
            .into_iter()
            .map(|e| match e {
                Expr::Spread(x) => ExprOrSpread::Spread(*x),
                x => ExprOrSpread::Expr(x),
            })
            .collect();
        Ok(Expr::Call { callee: Box::new(Expr::Ident(Name::new("async"))), args, optional: false })
    }

    fn items_to_params(&mut self, items: Vec<Expr>) -> PResult<(Vec<Pat>, Option<Pat>)> {
        let mut params = Vec::new();
        let mut rest = None;
        for it in items {
            match it {
                Expr::Spread(x) => rest = Some(self.to_pattern(*x)?),
                x => params.push(self.to_pattern(x)?),
            }
        }
        Ok((params, rest))
    }

    /// Property name in object literals / classes / patterns. Returns (key, shorthand ident).
    fn parse_prop_key(&mut self) -> PResult<(PropKey, Option<Name>)> {
        match self.cur.tok.clone() {
            Tok::Ident(n, _) => {
                self.advance()?;
                Ok((PropKey::Name(n.clone()), Some(n)))
            }
            Tok::Str(s) => {
                self.advance()?;
                Ok((PropKey::Name(s), None))
            }
            Tok::Num(v) => {
                self.advance()?;
                Ok((PropKey::Name(Name::from(num_to_str(v))), None))
            }
            Tok::BigInt(s) => {
                self.advance()?;
                Ok((PropKey::Name(Name::from(s)), None))
            }
            Tok::Punct(p!("[")) => {
                self.advance()?;
                let old = self.no_in;
                self.no_in = false;
                let e = self.parse_assign()?;
                self.no_in = old;
                self.expect(p!("]"))?;
                Ok((PropKey::Computed(Box::new(e)), None))
            }
            Tok::PrivateName(n) => {
                self.advance()?;
                Ok((PropKey::Private(n), None))
            }
            _ => self.err("expected property name"),
        }
    }

    fn parse_object_literal(&mut self) -> PResult<Expr> {
        self.advance()?; // {
        let old = self.no_in;
        self.no_in = false;
        let mut props = Vec::new();
        while !self.eat(p!("}"))? {
            if self.eat(p!("..."))? {
                props.push(PropDef::Spread(self.parse_assign()?));
            } else {
                let start = self.cur.start;
                let mut is_async = false;
                let mut is_gen = false;
                let mut accessor: Option<bool> = None;
                if self.is_ident("async") {
                    let nt = self.peek()?.clone();
                    if !nt.nl_before && !matches!(nt.tok, Tok::Punct(p!(",")) | Tok::Punct(p!(":")) | Tok::Punct(p!("(")) | Tok::Punct(p!("}")) | Tok::Punct(p!("="))) {
                        self.advance()?;
                        is_async = true;
                    }
                }
                if self.eat(p!("*"))? {
                    is_gen = true;
                }
                if !is_async && !is_gen && (self.is_ident("get") || self.is_ident("set")) {
                    let nt = self.peek()?.clone();
                    if !matches!(nt.tok, Tok::Punct(p!(",")) | Tok::Punct(p!(":")) | Tok::Punct(p!("(")) | Tok::Punct(p!("}")) | Tok::Punct(p!("="))) {
                        accessor = Some(self.is_ident("get"));
                        self.advance()?;
                    }
                }
                let (key, shorthand) = self.parse_prop_key()?;
                if let Some(is_get) = accessor {
                    let f = self.parse_function_rest(false, false, true, if is_get { FnKind::Getter } else { FnKind::Setter }, start)?;
                    props.push(if is_get { PropDef::Getter(key, f) } else { PropDef::Setter(key, f) });
                } else if self.is(p!("(")) {
                    let f = self.parse_function_rest(is_async, is_gen, true, FnKind::Normal, start)?;
                    props.push(PropDef::Method(key, f));
                } else if self.eat(p!(":"))? {
                    let v = self.parse_assign()?;
                    if matches!(&key, PropKey::Name(n) if n == "__proto__") && shorthand.is_some() || matches!(&key, PropKey::Name(n) if n == "__proto__") {
                        props.push(PropDef::Proto(v));
                    } else {
                        props.push(PropDef::Init(key, v));
                    }
                } else {
                    let Some(name) = shorthand else { return self.err("expected ':'") };
                    if is_reserved(&name) {
                        return self.err("unexpected keyword");
                    }
                    self.note_ref(&name);
                    let d = if self.eat(p!("="))? { Some(Box::new(self.parse_assign()?)) } else { None };
                    props.push(PropDef::Shorthand(name, d));
                }
            }
            if !self.is(p!("}")) {
                self.expect(p!(","))?;
            }
        }
        self.no_in = old;
        Ok(Expr::Object(props))
    }
}

/// `...pattern` inside a parenthesized list: keep the pattern as an expression so
/// `items_to_params` can convert it back.
fn pat_to_expr_marker(p: Pat) -> Expr {
    match p {
        Pat::Ident(n) => Expr::Ident(n),
        Pat::Array(elems, rest) => {
            let mut items: Vec<Option<ExprOrSpread>> = elems.into_iter().map(|e| e.map(|p| ExprOrSpread::Expr(pat_to_expr_marker(p)))).collect();
            if let Some(r) = rest {
                items.push(Some(ExprOrSpread::Spread(pat_to_expr_marker(*r))));
            }
            Expr::Array(items)
        }
        Pat::Object(props, rest) => {
            let mut out: Vec<PropDef> = props.into_iter().map(|(k, p)| PropDef::Init(k, pat_to_expr_marker(p))).collect();
            if let Some(r) = rest {
                out.push(PropDef::Spread(pat_to_expr_marker(*r)));
            }
            Expr::Object(out)
        }
        Pat::Default(t, d) => Expr::Assign(AssignOp::Assign, t, d),
        Pat::Expr(e) => *e,
    }
}

fn tok_desc(t: &Tok) -> String {
    match t {
        Tok::Ident(n, _) => String::from(n.as_str()),
        Tok::Punct(p) => String::from(PUNCT_TEXT[*p as usize]),
        Tok::Num(n) => num_to_str(*n),
        Tok::Str(_) => String::from("string"),
        Tok::Template(..) => String::from("template"),
        Tok::Regex(..) => String::from("regex"),
        Tok::Eof => String::from("end of input"),
        Tok::BigInt(_) => String::from("bigint"),
        Tok::PrivateName(n) => format!("#{}", n),
    }
}
