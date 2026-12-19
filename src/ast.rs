//! Surface syntax for a Cinder program.
//!
//! A program is a list of account layouts and instructions that all take the
//! same accounts. That constraint keeps the account walk straight-line, so the
//! compute budget is a count of instructions on the worst success path.

#[derive(Clone, Debug)]
pub struct Program {
    pub name: String,
    #[allow(dead_code)]
    pub line: usize,
    pub accounts: Vec<Account>,
    pub ixs: Vec<Ix>,
}

#[derive(Clone, Debug)]
pub struct Account {
    pub name: String,
    pub line: usize,
    pub fields: Vec<Field>,
}

#[derive(Clone, Debug)]
pub struct Field {
    pub name: String,
    pub line: usize,
    /// Inclusive upper bound. `None` means `u64::MAX`.
    pub max: Option<u64>,
}

#[derive(Clone, Debug)]
pub struct Ix {
    pub name: String,
    pub line: usize,
    pub params: Vec<Param>,
    pub budget: u64,
    pub requires: Vec<Cmp>,
    pub ensures: Vec<Cmp>,
    pub body: Vec<Stmt>,
}

#[derive(Clone, Debug)]
pub struct Param {
    pub name: String,
    pub line: usize,
    pub signer: bool,
    pub mutable: bool,
    /// Account layout this parameter carries. `None` is an untyped account
    /// (a signer with no data the program reads).
    pub ty: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Cmp {
    pub line: usize,
    pub left: Expr,
    pub op: Rel,
    pub right: Expr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Rel {
    Eq,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug)]
pub enum Stmt {
    Require { cmp: Cmp, code: u64 },
    Assign {
        line: usize,
        param: String,
        field: String,
        rhs: Expr,
    },
}

/// `atom` or `atom ± constant`. Two fields cannot be added in this version.
#[derive(Clone, Debug)]
pub struct Expr {
    pub line: usize,
    pub atom: Atom,
    pub adjust: Option<(bool, u64)>,
}

#[derive(Clone, Debug)]
pub enum Atom {
    Const(u64),
    Field { param: String, field: String },
    /// Entry value of a field. Legal in `requires` and `ensures`.
    Old { param: String, field: String },
}

impl Expr {
    pub fn const_value(&self) -> Option<u64> {
        if self.adjust.is_some() {
            return None;
        }
        match self.atom {
            Atom::Const(v) => Some(v),
            _ => None,
        }
    }
}
