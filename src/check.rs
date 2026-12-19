//! Obligations for a Solana instruction.
//!
//! Signers, owners, and data length are structural. `u64` bounds are tracked as
//! inclusive intervals. A `requires` clause and a field bound are runtime guards
//! unless the interval already proves them. An add or subtract whose result is
//! inside `u64` and inside the field bound becomes a bare ALU instruction, and
//! the report says the check was discharged. `ensures` is proved from that
//! result or the program does not compile.

use crate::ast::*;

pub const ERR_INVARIANT: u64 = 107;
pub const ERR_ARITH: u64 = 108;

#[derive(Clone, Debug)]
pub struct Guard {
    pub param: usize,
    pub field: usize,
    pub kind: Bound,
    pub rhs: u64,
    pub code: u64,
    pub note: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bound {
    Le,
    Ge,
    Eq,
}

#[derive(Clone, Debug)]
pub enum Op {
    Guard(Guard),
    StoreConst {
        param: usize,
        field: usize,
        value: u64,
    },
    StoreAdd {
        param: usize,
        field: usize,
        add: u64,
    },
    StoreSub {
        param: usize,
        field: usize,
        sub: u64,
    },
}

#[derive(Clone, Debug)]
pub struct ResolvedField {
    pub name: String,
    pub max: u64,
}

#[derive(Clone, Debug)]
pub struct ResolvedLayout {
    pub name: String,
    pub fields: Vec<ResolvedField>,
}

#[derive(Clone, Debug)]
pub struct ResolvedParam {
    pub name: String,
    pub signer: bool,
    pub mutable: bool,
    pub layout: Option<usize>,
}

#[derive(Clone, Debug)]
pub struct CheckedIx {
    pub name: String,
    pub line: usize,
    pub budget: u64,
    pub ops: Vec<Op>,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Checked {
    pub name: String,
    pub params: Vec<ResolvedParam>,
    pub layouts: Vec<ResolvedLayout>,
    pub invariants: Vec<Guard>,
    pub ixs: Vec<CheckedIx>,
}

#[derive(Clone, Copy)]
struct Range {
    lo: u64,
    hi: u64,
}

#[derive(Clone)]
enum Exact {
    Entry { param: usize, field: usize },
    Const(u64),
    Add { param: usize, field: usize, n: u64 },
    Sub { param: usize, field: usize, n: u64 },
    Unknown,
}

enum Src {
    Const(u64),
    Field(usize, usize),
}

struct Rhs {
    src: Src,
    /// `true` means add, `false` means sub. `None` means no adjustment.
    adjust: Option<(bool, u64)>,
}

pub fn check(program: &Program) -> Result<Checked, String> {
    if program.ixs.len() > 256 {
        return Err("a program can have at most 256 instructions".into());
    }
    let mut layouts = Vec::new();
    for account in &program.accounts {
        if layouts.iter().any(|l: &ResolvedLayout| l.name == account.name) {
            return Err(format!(
                "line {}: duplicate account `{}`",
                account.line, account.name
            ));
        }
        if account.fields.len() > 64 {
            return Err(format!(
                "line {}: account `{}` has more than 64 fields",
                account.line, account.name
            ));
        }
        let mut fields = Vec::new();
        for field in &account.fields {
            if fields.iter().any(|f: &ResolvedField| f.name == field.name) {
                return Err(format!(
                    "line {}: duplicate field `{}.{}`",
                    field.line, account.name, field.name
                ));
            }
            fields.push(ResolvedField {
                name: field.name.clone(),
                max: field.max.unwrap_or(u64::MAX),
            });
        }
        layouts.push(ResolvedLayout {
            name: account.name.clone(),
            fields,
        });
    }

    let first = &program.ixs[0];
    if first.params.len() > 32 {
        return Err(format!(
            "line {}: an instruction can take at most 32 accounts",
            first.line
        ));
    }
    for ix in &program.ixs[1..] {
        if !same_params(&first.params, &ix.params) {
            return Err(format!(
                "line {}: `{}` must take the same accounts as `{}`. This keeps the account walk straight-line, so the compute budget is a single number",
                ix.line, ix.name, first.name
            ));
        }
    }

    let mut params = Vec::new();
    for param in &first.params {
        if params.iter().any(|p: &ResolvedParam| p.name == param.name) {
            return Err(format!(
                "line {}: duplicate parameter `{}`",
                param.line, param.name
            ));
        }
        let layout = match &param.ty {
            None => None,
            Some(name) => Some(
                layouts
                    .iter()
                    .position(|l| l.name == *name)
                    .ok_or_else(|| {
                        format!("line {}: unknown account type `{name}`", param.line)
                    })?,
            ),
        };
        params.push(ResolvedParam {
            name: param.name.clone(),
            signer: param.signer,
            mutable: param.mutable,
            layout,
        });
    }

    let mut invariants = Vec::new();
    for (pi, param) in params.iter().enumerate() {
        let Some(layout) = param.layout else {
            continue;
        };
        for (fi, field) in layouts[layout].fields.iter().enumerate() {
            if field.max == u64::MAX {
                continue;
            }
            invariants.push(Guard {
                param: pi,
                field: fi,
                kind: Bound::Le,
                rhs: field.max,
                code: ERR_INVARIANT,
                note: format!(
                    "kept: invariant {}.{} <= {}",
                    param.name, field.name, field.max
                ),
            });
        }
    }

    let mut ixs = Vec::new();
    for ix in &program.ixs {
        ixs.push(check_ix(ix, &params, &layouts)?);
    }

    Ok(Checked {
        name: program.name.clone(),
        params,
        layouts,
        invariants,
        ixs,
    })
}

fn same_params(a: &[Param], b: &[Param]) -> bool {
    a.len() == b.len()
        && a.iter().zip(b).all(|(x, y)| {
            x.name == y.name && x.signer == y.signer && x.mutable == y.mutable && x.ty == y.ty
        })
}

fn check_ix(ix: &Ix, params: &[ResolvedParam], layouts: &[ResolvedLayout]) -> Result<CheckedIx, String> {
    let mut range = entry_ranges(params, layouts);
    let mut exact = entry_exact(params, layouts);
    let mut ops = Vec::new();
    let mut notes = Vec::new();

    for cmp in &ix.requires {
        let guard = spec_guard(cmp, params, layouts, ERR_INVARIANT, "requires")?;
        apply_guard(&mut range, &guard, &mut ops, &mut notes)?;
    }

    for stmt in &ix.body {
        match stmt {
            Stmt::Require { cmp, code } => {
                if expr_has_old(&cmp.left) || expr_has_old(&cmp.right) {
                    return Err(format!(
                        "line {}: `old()` belongs in requires and ensures",
                        cmp.line
                    ));
                }
                let guard = spec_guard(cmp, params, layouts, *code, "require")?;
                apply_guard(&mut range, &guard, &mut ops, &mut notes)?;
            }
            Stmt::Assign {
                line,
                param,
                field,
                rhs,
            } => {
                if expr_has_old(rhs) {
                    return Err(format!("line {line}: `old()` belongs in requires and ensures"));
                }
                let (pi, fi) = resolve_field(params, layouts, param, field, *line)?;
                if !params[pi].mutable {
                    return Err(format!(
                        "line {line}: `{param}` is not `mut`, so `{param}.{field}` cannot be written"
                    ));
                }
                let rhs = lower_rhs(rhs, params, layouts)?;
                assign(
                    pi,
                    fi,
                    rhs,
                    &params,
                    &layouts,
                    &mut range,
                    &mut exact,
                    &mut ops,
                    &mut notes,
                    *line,
                )?;
            }
        }
    }

    for cmp in &ix.ensures {
        if !proved(cmp, params, layouts, &range, &exact)? {
            return Err(format!(
                "line {}: ensures not proved: {}",
                cmp.line,
                fmt_cmp(cmp)
            ));
        }
        notes.push(format!("ensures: proved {}", fmt_cmp(cmp)));
    }

    for (pi, param) in params.iter().enumerate() {
        let Some(layout) = param.layout else {
            continue;
        };
        for (fi, field) in layouts[layout].fields.iter().enumerate() {
            if range[pi][fi].hi > field.max || range[pi][fi].lo > field.max {
                return Err(format!(
                    "line {}: `{}.{}` can leave its bound <= {}",
                    ix.line, param.name, field.name, field.max
                ));
            }
        }
    }

    Ok(CheckedIx {
        name: ix.name.clone(),
        line: ix.line,
        budget: ix.budget,
        ops,
        notes,
    })
}

fn entry_ranges(params: &[ResolvedParam], layouts: &[ResolvedLayout]) -> Vec<Vec<Range>> {
    params
        .iter()
        .map(|param| match param.layout {
            None => Vec::new(),
            Some(layout) => layouts[layout]
                .fields
                .iter()
                .map(|field| Range {
                    lo: 0,
                    hi: field.max,
                })
                .collect(),
        })
        .collect()
}

fn entry_exact(params: &[ResolvedParam], layouts: &[ResolvedLayout]) -> Vec<Vec<Exact>> {
    params
        .iter()
        .enumerate()
        .map(|(pi, param)| match param.layout {
            None => Vec::new(),
            Some(layout) => (0..layouts[layout].fields.len())
                .map(|field| Exact::Entry { param: pi, field })
                .collect(),
        })
        .collect()
}

fn apply_guard(
    range: &mut [Vec<Range>],
    guard: &Guard,
    ops: &mut Vec<Op>,
    notes: &mut Vec<String>,
) -> Result<(), String> {
    let slot = range[guard.param][guard.field];
    let impossible = match guard.kind {
        Bound::Le => slot.lo > guard.rhs,
        Bound::Ge => slot.hi < guard.rhs,
        Bound::Eq => slot.lo > guard.rhs || slot.hi < guard.rhs,
    };
    if impossible {
        return Err(format!("`{}` can never pass", guard.note));
    }
    let implied = match guard.kind {
        Bound::Le => slot.hi <= guard.rhs,
        Bound::Ge => slot.lo >= guard.rhs,
        Bound::Eq => slot.lo == guard.rhs && slot.hi == guard.rhs,
    };
    let slot = &mut range[guard.param][guard.field];
    match guard.kind {
        Bound::Le => slot.hi = slot.hi.min(guard.rhs),
        Bound::Ge => slot.lo = slot.lo.max(guard.rhs),
        Bound::Eq => {
            slot.lo = guard.rhs;
            slot.hi = guard.rhs;
        }
    }
    if implied {
        notes.push(format!("dropped: {} (already true)", guard.note));
    } else {
        notes.push(format!("kept: {}", guard.note));
        ops.push(Op::Guard(guard.clone()));
    }
    Ok(())
}

fn assign(
    pi: usize,
    fi: usize,
    rhs: Rhs,
    params: &[ResolvedParam],
    layouts: &[ResolvedLayout],
    range: &mut [Vec<Range>],
    exact: &mut [Vec<Exact>],
    ops: &mut Vec<Op>,
    notes: &mut Vec<String>,
    line: usize,
) -> Result<(), String> {
    let max = field_max(params, layouts, pi, fi);
    let name = format!("{}.{}", params[pi].name, layouts[params[pi].layout.unwrap()].fields[fi].name);

    match rhs.src {
        Src::Const(v) => {
            if rhs.adjust.is_some() {
                return Err(format!("line {line}: internal: constant was not folded"));
            }
            if v > max {
                return Err(format!(
                    "line {line}: {v} is outside `{name}` <= {max}"
                ));
            }
            range[pi][fi] = Range { lo: v, hi: v };
            exact[pi][fi] = Exact::Const(v);
            notes.push(format!("store: {name} = {v}"));
            ops.push(Op::StoreConst {
                param: pi,
                field: fi,
                value: v,
            });
        }
        Src::Field(sp, sf) => {
            if (sp, sf) != (pi, fi) {
                return Err(format!(
                    "line {line}: this version assigns a field from itself or from a constant"
                ));
            }
            match rhs.adjust {
                None => {
                    notes.push(format!("store: {name} is unchanged"));
                }
                Some((true, add)) => {
                    if add == 0 {
                        notes.push(format!("discharged: {name} + 0"));
                        return Ok(());
                    }
                    if add > max {
                        return Err(format!(
                            "line {line}: `{name} + {add}` cannot satisfy <= {max}"
                        ));
                    }
                    let room = max - add;
                    let slot = range[pi][fi];
                    if slot.lo > room {
                        return Err(format!(
                            "line {line}: `{name} + {add}` always exceeds <= {max}"
                        ));
                    }
                    if slot.hi > room {
                        let guard = Guard {
                            param: pi,
                            field: fi,
                            kind: Bound::Le,
                            rhs: room,
                            code: ERR_ARITH,
                            note: format!("{name} <= {room} so {name} + {add} fits"),
                        };
                        apply_guard(range, &guard, ops, notes)?;
                    }
                    let before = exact[pi][fi].clone();
                    range[pi][fi].lo += add;
                    range[pi][fi].hi += add;
                    exact[pi][fi] = plus(&before, add);
                    notes.push(format!("discharged: {name} + {add}"));
                    ops.push(Op::StoreAdd {
                        param: pi,
                        field: fi,
                        add,
                    });
                }
                Some((false, sub)) => {
                    if sub == 0 {
                        notes.push(format!("discharged: {name} - 0"));
                        return Ok(());
                    }
                    let slot = range[pi][fi];
                    if slot.hi < sub {
                        return Err(format!(
                            "line {line}: `{name} - {sub}` always underflows"
                        ));
                    }
                    if slot.lo < sub {
                        let guard = Guard {
                            param: pi,
                            field: fi,
                            kind: Bound::Ge,
                            rhs: sub,
                            code: ERR_ARITH,
                            note: format!("{name} >= {sub} so {name} - {sub} fits"),
                        };
                        apply_guard(range, &guard, ops, notes)?;
                    }
                    let before = exact[pi][fi].clone();
                    range[pi][fi].lo -= sub;
                    range[pi][fi].hi -= sub;
                    exact[pi][fi] = minus(&before, sub);
                    notes.push(format!("discharged: {name} - {sub}"));
                    ops.push(Op::StoreSub {
                        param: pi,
                        field: fi,
                        sub,
                    });
                }
            }
        }
    }
    Ok(())
}

fn plus(exact: &Exact, add: u64) -> Exact {
    match exact {
        Exact::Entry { param, field } => Exact::Add {
            param: *param,
            field: *field,
            n: add,
        },
        Exact::Add { param, field, n } => match n.checked_add(add) {
            Some(n) => Exact::Add {
                param: *param,
                field: *field,
                n,
            },
            None => Exact::Unknown,
        },
        Exact::Const(v) => Exact::Const(v + add),
        Exact::Sub { param, field, n } => {
            if add >= *n {
                let left = add - n;
                if left == 0 {
                    Exact::Entry {
                        param: *param,
                        field: *field,
                    }
                } else {
                    Exact::Add {
                        param: *param,
                        field: *field,
                        n: left,
                    }
                }
            } else {
                Exact::Sub {
                    param: *param,
                    field: *field,
                    n: n - add,
                }
            }
        }
        Exact::Unknown => Exact::Unknown,
    }
}

fn minus(exact: &Exact, sub: u64) -> Exact {
    match exact {
        Exact::Entry { param, field } => Exact::Sub {
            param: *param,
            field: *field,
            n: sub,
        },
        Exact::Sub { param, field, n } => match n.checked_add(sub) {
            Some(n) => Exact::Sub {
                param: *param,
                field: *field,
                n,
            },
            None => Exact::Unknown,
        },
        Exact::Const(v) => Exact::Const(v - sub),
        Exact::Add { param, field, n } => {
            if *n >= sub {
                let left = n - sub;
                if left == 0 {
                    Exact::Entry {
                        param: *param,
                        field: *field,
                    }
                } else {
                    Exact::Add {
                        param: *param,
                        field: *field,
                        n: left,
                    }
                }
            } else {
                Exact::Sub {
                    param: *param,
                    field: *field,
                    n: sub - n,
                }
            }
        }
        Exact::Unknown => Exact::Unknown,
    }
}

fn proved(
    cmp: &Cmp,
    params: &[ResolvedParam],
    layouts: &[ResolvedLayout],
    range: &[Vec<Range>],
    exact: &[Vec<Exact>],
) -> Result<bool, String> {
    let (pi, fi) = match &cmp.left.atom {
        Atom::Field { param, field } if cmp.left.adjust.is_none() => {
            resolve_field(params, layouts, param, field, cmp.line)?
        }
        _ => {
            return Err(format!(
                "line {}: ensures must start with the field after the instruction",
                cmp.line
            ));
        }
    };
    let slot = range[pi][fi];
    let post = &exact[pi][fi];

    let rhs_const = cmp.right.const_value();
    if let Some(k) = rhs_const {
        return Ok(match cmp.op {
            Rel::Eq => slot.lo == k && slot.hi == k,
            Rel::Le => slot.hi <= k,
            Rel::Lt => slot.hi < k,
            Rel::Ge => slot.lo >= k,
            Rel::Gt => slot.lo > k,
        });
    }

    let (old_p, old_f, delta) = match &cmp.right.atom {
        Atom::Old { param, field } => {
            let (p, f) = resolve_field(params, layouts, param, field, cmp.line)?;
            let delta: i128 = match cmp.right.adjust {
                None => 0,
                Some((true, n)) => n as i128,
                Some((false, n)) => -(n as i128),
            };
            (p, f, delta)
        }
        _ => return Ok(false),
    };
    if cmp.op != Rel::Eq {
        return Ok(false);
    }
    Ok(matches_delta(post, old_p, old_f, delta))
}

fn matches_delta(post: &Exact, param: usize, field: usize, delta: i128) -> bool {
    match post {
        Exact::Entry { param: p, field: f } => *p == param && *f == field && delta == 0,
        Exact::Add { param: p, field: f, n } => {
            *p == param && *f == field && delta == *n as i128
        }
        Exact::Sub { param: p, field: f, n } => {
            *p == param && *f == field && delta == -(*n as i128)
        }
        Exact::Const(_) | Exact::Unknown => false,
    }
}

fn spec_guard(
    cmp: &Cmp,
    params: &[ResolvedParam],
    layouts: &[ResolvedLayout],
    code: u64,
    kind: &str,
) -> Result<Guard, String> {
    let (pi, fi, positive) = match (&cmp.left.atom, &cmp.right.atom) {
        (Atom::Field { param, field }, Atom::Const(_))
        | (Atom::Old { param, field }, Atom::Const(_))
            if cmp.left.adjust.is_none() =>
        {
            (param, field, true)
        }
        (Atom::Const(_), Atom::Field { param, field })
        | (Atom::Const(_), Atom::Old { param, field })
            if cmp.right.adjust.is_none() =>
        {
            (param, field, false)
        }
        _ => {
            return Err(format!(
                "line {}: {kind} compares one field with one constant in this version",
                cmp.line
            ));
        }
    };
    let (pi, fi) = resolve_field(params, layouts, pi, fi, cmp.line)?;
    let (op, const_side) = if positive {
        (cmp.op, &cmp.right)
    } else {
        (flip(cmp.op), &cmp.left)
    };
    let k = const_side.const_value().ok_or_else(|| {
        format!("line {}: {kind} compares one field with one constant in this version", cmp.line)
    })?;
    let (bound, rhs) = normalize(op, k).ok_or_else(|| {
        format!("line {}: `{kind}` can never be true for a u64", cmp.line)
    })?;
    Ok(Guard {
        param: pi,
        field: fi,
        kind: bound,
        rhs,
        code,
        note: format!("{kind} {}", fmt_cmp(cmp)),
    })
}

fn normalize(op: Rel, k: u64) -> Option<(Bound, u64)> {
    match op {
        Rel::Eq => Some((Bound::Eq, k)),
        Rel::Le => Some((Bound::Le, k)),
        Rel::Lt => k.checked_sub(1).map(|v| (Bound::Le, v)),
        Rel::Ge => Some((Bound::Ge, k)),
        Rel::Gt => k.checked_add(1).map(|v| (Bound::Ge, v)),
    }
}

fn flip(op: Rel) -> Rel {
    match op {
        Rel::Eq => Rel::Eq,
        Rel::Lt => Rel::Gt,
        Rel::Le => Rel::Ge,
        Rel::Gt => Rel::Lt,
        Rel::Ge => Rel::Le,
    }
}

fn rel_name(op: Rel) -> &'static str {
    match op {
        Rel::Eq => "==",
        Rel::Lt => "<",
        Rel::Le => "<=",
        Rel::Gt => ">",
        Rel::Ge => ">=",
    }
}

fn lower_rhs(expr: &Expr, params: &[ResolvedParam], layouts: &[ResolvedLayout]) -> Result<Rhs, String> {
    let src = match &expr.atom {
        Atom::Const(v) => Src::Const(*v),
        Atom::Field { param, field } => {
            let (p, f) = resolve_field(params, layouts, param, field, expr.line)?;
            Src::Field(p, f)
        }
        Atom::Old { .. } => {
            return Err(format!(
                "line {}: `old()` belongs in requires and ensures",
                expr.line
            ));
        }
    };
    Ok(Rhs {
        src,
        adjust: expr.adjust,
    })
}

fn resolve_field(
    params: &[ResolvedParam],
    layouts: &[ResolvedLayout],
    param: &str,
    field: &str,
    line: usize,
) -> Result<(usize, usize), String> {
    let pi = params
        .iter()
        .position(|p| p.name == param)
        .ok_or_else(|| format!("line {line}: unknown account `{param}`"))?;
    let layout = params[pi].layout.ok_or_else(|| {
        format!("line {line}: `{param}` has no fields")
    })?;
    let fi = layouts[layout]
        .fields
        .iter()
        .position(|f| f.name == field)
        .ok_or_else(|| format!("line {line}: `{param}` has no field `{field}`"))?;
    Ok((pi, fi))
}

fn field_max(params: &[ResolvedParam], layouts: &[ResolvedLayout], pi: usize, fi: usize) -> u64 {
    let layout = params[pi].layout.expect("field on a typed account");
    layouts[layout].fields[fi].max
}

fn expr_has_old(expr: &Expr) -> bool {
    matches!(expr.atom, Atom::Old { .. })
}

fn fmt_cmp(cmp: &Cmp) -> String {
    format!("{} {} {}", fmt_expr(&cmp.left), rel_name(cmp.op), fmt_expr(&cmp.right))
}

fn fmt_expr(expr: &Expr) -> String {
    let base = match &expr.atom {
        Atom::Const(v) => v.to_string(),
        Atom::Field { param, field } => format!("{param}.{field}"),
        Atom::Old { param, field } => format!("old({param}.{field})"),
    };
    match expr.adjust {
        None => base,
        Some((true, n)) => format!("{base} + {n}"),
        Some((false, n)) => format!("{base} - {n}"),
    }
}
