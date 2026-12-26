use crate::parser::{Class, Expr, Frame, IfChain, Param};

/// `except`, `except Kind`, `except (A, B)`, each with an optional `as name`.
#[derive(Debug)]
pub struct Except {
    /// Empty for a bare `except`.
    pub kinds: Vec<Expr>,
    pub name: Option<String>,
    pub body: Vec<Stmt>,
}

#[derive(Debug)]
pub struct TryChain {
    pub body: Vec<Stmt>,
    pub handlers: Vec<Except>,
    pub finally: Option<Vec<Stmt>>,
}

#[derive(Debug)]
pub enum Stmt {
    /// `globals` and `nonlocals` are outer names the body assigns to; Python
    /// needs them declared, or the assignment would make a new local instead.
    Fn {
        name: String,
        params: Vec<Param>,
        ret: Option<String>,
        scope: Frame,
        body: Vec<Stmt>,
    },
    Let { name: String, value: Expr },
    /// `target = expr`, or `target += expr` and friends; `op` is the operator
    /// text. The target is a name that's already declared, or an index like `xs[0]`.
    Assign { target: Expr, op: String, value: Expr },
    /// `let name = if ...`: each branch's last expression is the value.
    LetIf { name: String, chain: IfChain },
    If(IfChain),
    Try(TryChain),
    /// `let name = try ...`: the body or the `except` that ran gives the value.
    LetTry { name: String, chain: TryChain },
    For { var: String, iter: Expr, body: Vec<Stmt> },
    While { cond: Expr, body: Vec<Stmt> },
    Return(Option<Expr>),
    Break,
    Continue,
    Expr(Expr),
    /// A write done by a call, never a value: `force obj.x = value` on something
    /// other than `self`, or an assignment to an extension property.
    Force(Expr),
    Raise(Expr),
    /// The Python lines for one `import`.
    Import(Vec<String>),
    Class(Box<Class>),
    /// `fn type.method`. `func` is a `Stmt::Fn` whose first parameter is `self`.
    /// With `guard`, the target is one of our classes, and a subclass that declares
    /// `method` itself keeps its own.
    Extension { target: Expr, method: String, func: Box<Stmt>, guard: bool },
    /// `get type.name`, `set type.name(value)` or `let type.name = value`.
    /// `kind` is that first word, and `func` computes, stores or starts the value.
    /// `over` is for `override`.
    Property { target: Expr, name: String, kind: &'static str, func: Box<Stmt>, over: bool, guard: bool },
}