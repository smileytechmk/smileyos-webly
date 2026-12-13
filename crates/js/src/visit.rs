//! AST helpers: collecting identifier references and declared names.

use alloc::vec::Vec;

use crate::ast::*;

/// Identifier names (and "this") referenced by an expression, not descending into
/// nested function bodies.
pub fn expr_idents(e: &Expr, out: &mut NameSet) {
    match e {
        Expr::Ident(n) => {
            if !out.contains(n.as_str()) {
                out.insert(n.clone());
            }
        }
        Expr::This | Expr::SuperMember(_) | Expr::SuperCall(_) | Expr::NewTarget => {
            if !out.contains("this") {
                out.insert(Name::new("this"));
            }
            if let Expr::SuperMember(MemberProp::Computed(k)) = e {
                expr_idents(k, out);
            }
            if let Expr::SuperCall(args) = e {
                args_idents(args, out);
            }
        }
        Expr::Template(t) => t.1.iter().for_each(|x| expr_idents(x, out)),
        Expr::Tagged(t) => {
            expr_idents(&t.0, out);
            t.3.iter().for_each(|x| expr_idents(x, out));
        }
        Expr::Array(items) => {
            for it in items.iter().flatten() {
                match it {
                    ExprOrSpread::Expr(x) | ExprOrSpread::Spread(x) => expr_idents(x, out),
                }
            }
        }
        Expr::Object(props) => {
            for p in props {
                match p {
                    PropDef::Init(k, v) => {
                        key_idents(k, out);
                        expr_idents(v, out);
                    }
                    PropDef::Shorthand(n, d) => {
                        if !out.contains(n.as_str()) {
                            out.insert(n.clone());
                        }
                        if let Some(d) = d {
                            expr_idents(d, out);
                        }
                    }
                    PropDef::Method(k, _) | PropDef::Getter(k, _) | PropDef::Setter(k, _) => key_idents(k, out),
                    PropDef::Spread(x) | PropDef::Proto(x) => expr_idents(x, out),
                }
            }
        }
        Expr::Function(_) | Expr::Arrow(_) => {}
        Expr::Class(c) => {
            if let Some(h) = &c.extends {
                expr_idents(h, out);
            }
        }
        Expr::Unary(_, x) | Expr::Await(x) | Expr::Spread(x) | Expr::OptChain(x) | Expr::Import(x) => expr_idents(x, out),
        Expr::Update { target, .. } => expr_idents(target, out),
        Expr::Binary(_, a, b) | Expr::Logical(_, a, b) => {
            expr_idents(a, out);
            expr_idents(b, out);
        }
        Expr::Assign(_, p, v) => {
            pat_idents(p, out);
            expr_idents(v, out);
        }
        Expr::Cond(a, b, c) => {
            expr_idents(a, out);
            expr_idents(b, out);
            expr_idents(c, out);
        }
        Expr::Call { callee, args, .. } => {
            expr_idents(callee, out);
            args_idents(args, out);
        }
        Expr::New(c, args) => {
            expr_idents(c, out);
            args_idents(args, out);
        }
        Expr::Member { obj, prop, .. } => {
            expr_idents(obj, out);
            if let MemberProp::Computed(k) = prop {
                expr_idents(k, out);
            }
            if let MemberProp::Private(n) = prop {
                let k = alloc::format!("#{}", n);
                if !out.contains(k.as_str()) {
                    out.insert(Name::from(k));
                }
            }
        }
        Expr::Seq(xs) => xs.iter().for_each(|x| expr_idents(x, out)),
        Expr::Yield(x, _) => {
            if let Some(x) = x {
                expr_idents(x, out);
            }
        }
        Expr::PrivateIn(n, x) => {
            let k = alloc::format!("#{}", n);
            if !out.contains(k.as_str()) {
                out.insert(Name::from(k));
            }
            expr_idents(x, out);
        }
        _ => {}
    }
}

fn args_idents(args: &[ExprOrSpread], out: &mut NameSet) {
    for a in args {
        match a {
            ExprOrSpread::Expr(x) | ExprOrSpread::Spread(x) => expr_idents(x, out),
        }
    }
}

fn key_idents(k: &PropKey, out: &mut NameSet) {
    if let PropKey::Computed(x) = k {
        expr_idents(x, out);
    }
}

pub fn pat_idents(p: &Pat, out: &mut NameSet) {
    match p {
        Pat::Ident(n) => {
            if !out.contains(n.as_str()) {
                out.insert(n.clone());
            }
        }
        Pat::Expr(e) => expr_idents(e, out),
        Pat::Array(items, rest) => {
            for it in items.iter().flatten() {
                pat_idents(it, out);
            }
            if let Some(r) = rest {
                pat_idents(r, out);
            }
        }
        Pat::Object(props, rest) => {
            for (k, v) in props {
                key_idents(k, out);
                pat_idents(v, out);
            }
            if let Some(r) = rest {
                pat_idents(r, out);
            }
        }
        Pat::Default(t, d) => {
            pat_idents(t, out);
            expr_idents(d, out);
        }
    }
}

/// Names bound by a pattern.
pub fn bound_names(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Ident(n) => out.push(n.clone()),
        Pat::Expr(_) => {}
        Pat::Array(items, rest) => {
            for it in items.iter().flatten() {
                bound_names(it, out);
            }
            if let Some(r) = rest {
                bound_names(r, out);
            }
        }
        Pat::Object(props, rest) => {
            for (_, v) in props {
                bound_names(v, out);
            }
            if let Some(r) = rest {
                bound_names(r, out);
            }
        }
        Pat::Default(t, _) => bound_names(t, out),
    }
}

/// `var` names declared in a statement list (hoisted), not entering nested functions.
pub fn var_names(stmts: &[Stmt], out: &mut Vec<Name>) {
    for s in stmts {
        var_names_stmt(s, out);
    }
}

pub fn var_names_stmt(s: &Stmt, out: &mut Vec<Name>) {
    match s {
        Stmt::Var(VarKind::Var, decls) => {
            for d in decls {
                bound_names(&d.target, out);
            }
        }
        Stmt::If(_, a, b) => {
            var_names_stmt(a, out);
            if let Some(b) = b {
                var_names_stmt(b, out);
            }
        }
        Stmt::Block(b) => var_names(b, out),
        Stmt::For { init, body, .. } => {
            if let Some(i) = init {
                if let ForInit::Var(VarKind::Var, decls) = &**i {
                    for d in decls {
                        bound_names(&d.target, out);
                    }
                }
            }
            var_names_stmt(body, out);
        }
        Stmt::ForIn { left, body, .. } | Stmt::ForOf { left, body, .. } => {
            if let ForHead::Var(VarKind::Var, p) = left {
                bound_names(p, out);
            }
            var_names_stmt(body, out);
        }
        Stmt::While(_, b) | Stmt::DoWhile(b, _) | Stmt::Labeled(_, b) | Stmt::With(_, b) => var_names_stmt(b, out),
        Stmt::Try { block, handler, finalizer, .. } => {
            var_names(block, out);
            if let Some(h) = handler {
                var_names(h, out);
            }
            if let Some(f) = finalizer {
                var_names(f, out);
            }
        }
        Stmt::Switch(_, cases) => {
            for c in cases {
                var_names(&c.body, out);
            }
        }
        Stmt::Export(e) => {
            if let ExportDecl::Decl(d) = &**e {
                var_names_stmt(d, out);
            }
        }
        _ => {}
    }
}

/// Function declarations nested in blocks (sloppy mode: also var-scoped).
pub fn block_function_names(stmts: &[Stmt], out: &mut Vec<Name>, top: bool) {
    for s in stmts {
        block_fn_stmt(s, out, top);
    }
}

fn block_fn_stmt(s: &Stmt, out: &mut Vec<Name>, top: bool) {
    match s {
        Stmt::Function(f) if !top => {
            if let Some(n) = &f.name {
                out.push(n.clone());
            }
        }
        Stmt::If(_, a, b) => {
            block_fn_stmt(a, out, false);
            if let Some(b) = b {
                block_fn_stmt(b, out, false);
            }
        }
        Stmt::Block(b) => block_function_names(b, out, false),
        Stmt::For { body, .. } | Stmt::ForIn { body, .. } | Stmt::ForOf { body, .. } | Stmt::While(_, body) | Stmt::DoWhile(body, _) => {
            block_fn_stmt(body, out, false)
        }
        Stmt::Labeled(_, b) => block_fn_stmt(b, out, top),
        Stmt::Try { block, handler, finalizer, .. } => {
            block_function_names(block, out, false);
            if let Some(h) = handler {
                block_function_names(h, out, false);
            }
            if let Some(f) = finalizer {
                block_function_names(f, out, false);
            }
        }
        Stmt::Switch(_, cases) => {
            for c in cases {
                block_function_names(&c.body, out, false);
            }
        }
        _ => {}
    }
}

/// Lexically declared names directly in a statement list: (name, kind) where kind is
/// 0 let, 1 const, 2 class, 3 function
pub fn lexical_names(stmts: &[Stmt], out: &mut Vec<(Name, u8)>) {
    for s in stmts {
        lexical_stmt(s, out);
    }
}

fn lexical_stmt(s: &Stmt, out: &mut Vec<(Name, u8)>) {
    match s {
        Stmt::Var(k, decls) if *k != VarKind::Var => {
            let mut names = Vec::new();
            for d in decls {
                bound_names(&d.target, &mut names);
            }
            for n in names {
                out.push((n, if *k == VarKind::Let { 0 } else { 1 }));
            }
        }
        Stmt::Class(c) => {
            if let Some(n) = &c.name {
                out.push((n.clone(), 2));
            }
        }
        Stmt::Function(f) => {
            if let Some(n) = &f.name {
                out.push((n.clone(), 3));
            }
        }
        Stmt::Labeled(_, b) => {
            if let Stmt::Function(_) = &**b {
                lexical_stmt(b, out)
            }
        }
        Stmt::Export(e) => match &**e {
            ExportDecl::Decl(d) => lexical_stmt(d, out),
            _ => {}
        },
        _ => {}
    }
}
