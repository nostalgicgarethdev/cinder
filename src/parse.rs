//! Recursive-descent parser for the grammar in LANGUAGE.md.

use crate::ast::*;
use crate::lex::{lex, Tok};

struct P {
    toks: Vec<crate::lex::Spanned>,
    i: usize,
}

pub fn parse(src: &str) -> Result<Program, String> {
    let toks = lex(src)?;
    let mut p = P { toks, i: 0 };
    p.program()
}

impl P {
    fn line(&self) -> usize {
        self.toks.get(self.i).map(|t| t.line).unwrap_or_else(|| {
            self.toks.last().map(|t| t.line).unwrap_or(1)
        })
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.i).map(|t| &t.tok)
    }

    fn bump(&mut self) -> Result<(Tok, usize), String> {
        let t = self
            .toks
            .get(self.i)
            .cloned()
            .ok_or_else(|| format!("line {}: unexpected end of file", self.line()))?;
        self.i += 1;
        Ok((t.tok, t.line))
    }

    fn eat(&mut self, want: &Tok) -> Result<usize, String> {
        let line = self.line();
        let (got, _) = self.bump()?;
        if std::mem::discriminant(&got) != std::mem::discriminant(want) {
            return Err(format!("line {line}: expected {want:?}, found {got:?}"));
        }
        Ok(line)
    }

    fn ident(&mut self) -> Result<(String, usize), String> {
        match self.bump()? {
            (Tok::Ident(s), line) => Ok((s, line)),
            (other, line) => Err(format!("line {line}: expected a name, found {other:?}")),
        }
    }

    fn num(&mut self) -> Result<(u64, usize), String> {
        match self.bump()? {
            (Tok::Num(n), line) => Ok((n, line)),
            (other, line) => Err(format!("line {line}: expected a number, found {other:?}")),
        }
    }

    fn program(&mut self) -> Result<Program, String> {
        self.eat(&Tok::Program)?;
        let (name, line) = self.ident()?;
        let mut accounts = Vec::new();
        let mut ixs = Vec::new();
        while self.peek().is_some() {
            match self.peek() {
                Some(Tok::Account) => accounts.push(self.account()?),
                Some(Tok::Ix) => ixs.push(self.ix()?),
                Some(_) => {
                    return Err(format!(
                        "line {}: expected `account` or `ix`",
                        self.line()
                    ));
                }
                None => break,
            }
        }
        if ixs.is_empty() {
            return Err(format!("line {line}: program `{name}` has no instructions"));
        }
        Ok(Program {
            name,
            line,
            accounts,
            ixs,
        })
    }

    fn account(&mut self) -> Result<Account, String> {
        self.eat(&Tok::Account)?;
        let (name, line) = self.ident()?;
        self.eat(&Tok::LBrace)?;
        let mut fields = Vec::new();
        while self.peek() != Some(&Tok::RBrace) {
            let (fname, fline) = self.ident()?;
            self.eat(&Tok::Colon)?;
            self.eat(&Tok::U64)?;
            let max = if matches!(self.peek(), Some(Tok::Le)) {
                self.bump()?;
                let (n, _) = self.num()?;
                Some(n)
            } else {
                None
            };
            fields.push(Field {
                name: fname,
                line: fline,
                max,
            });
        }
        self.eat(&Tok::RBrace)?;
        if fields.is_empty() {
            return Err(format!("line {line}: account `{name}` has no fields"));
        }
        Ok(Account { name, line, fields })
    }

    fn ix(&mut self) -> Result<Ix, String> {
        self.eat(&Tok::Ix)?;
        let (name, line) = self.ident()?;
        self.eat(&Tok::LParen)?;
        let mut params = Vec::new();
        if self.peek() != Some(&Tok::RParen) {
            loop {
                params.push(self.param()?);
                if self.peek() == Some(&Tok::Comma) {
                    self.bump()?;
                    continue;
                }
                break;
            }
        }
        self.eat(&Tok::RParen)?;
        self.eat(&Tok::Budget)?;
        let (budget, _) = self.num()?;
        let mut requires = Vec::new();
        let mut ensures = Vec::new();
        loop {
            match self.peek() {
                Some(Tok::Requires) => {
                    self.bump()?;
                    requires.push(self.cmp()?);
                }
                Some(Tok::Ensures) => {
                    self.bump()?;
                    ensures.push(self.cmp()?);
                }
                _ => break,
            }
        }
        self.eat(&Tok::LBrace)?;
        let mut body = Vec::new();
        while self.peek() != Some(&Tok::RBrace) {
            body.push(self.stmt()?);
        }
        self.eat(&Tok::RBrace)?;
        Ok(Ix {
            name,
            line,
            params,
            budget,
            requires,
            ensures,
            body,
        })
    }

    fn param(&mut self) -> Result<Param, String> {
        let (name, line) = self.ident()?;
        self.eat(&Tok::Colon)?;
        let mut signer = false;
        let mut mutable = false;
        loop {
            match self.peek() {
                Some(Tok::Signer) => {
                    self.bump()?;
                    signer = true;
                }
                Some(Tok::Mut) => {
                    self.bump()?;
                    mutable = true;
                }
                _ => break,
            }
        }
        let ty = match self.peek() {
            Some(Tok::Ident(_)) => {
                let (t, _) = self.ident()?;
                Some(t)
            }
            _ => None,
        };
        if !signer && !mutable && ty.is_none() {
            return Err(format!(
                "line {line}: parameter `{name}` needs `signer`, `mut`, or an account type"
            ));
        }
        Ok(Param {
            name,
            line,
            signer,
            mutable,
            ty,
        })
    }

    fn stmt(&mut self) -> Result<Stmt, String> {
        if self.peek() == Some(&Tok::Require) {
            let (_, line) = self.bump()?;
            let mut cmp = self.cmp()?;
            cmp.line = line;
            self.eat(&Tok::Else)?;
            let (code, _) = self.num()?;
            if code == 0 {
                return Err(format!("line {line}: error code 0 means success"));
            }
            if self.peek() == Some(&Tok::Semi) {
                self.bump()?;
            }
            return Ok(Stmt::Require { cmp, code });
        }
        let (param, line) = self.ident()?;
        self.eat(&Tok::Dot)?;
        let (field, _) = self.ident()?;
        self.eat(&Tok::Eq)?;
        let rhs = self.expr()?;
        if self.peek() == Some(&Tok::Semi) {
            self.bump()?;
        }
        Ok(Stmt::Assign {
            line,
            param,
            field,
            rhs,
        })
    }

    fn cmp(&mut self) -> Result<Cmp, String> {
        let left = self.expr()?;
        let line = self.line();
        let op = match self.bump()?.0 {
            Tok::EqEq => Rel::Eq,
            Tok::Lt => Rel::Lt,
            Tok::Le => Rel::Le,
            Tok::Gt => Rel::Gt,
            Tok::Ge => Rel::Ge,
            other => {
                return Err(format!("line {line}: expected a comparison, found {other:?}"));
            }
        };
        let right = self.expr()?;
        Ok(Cmp {
            line,
            left,
            op,
            right,
        })
    }

    fn expr(&mut self) -> Result<Expr, String> {
        let (atom, line) = self.atom()?;
        let adjust = match self.peek() {
            Some(Tok::Plus) => {
                self.bump()?;
                let (n, _) = self.num()?;
                Some((true, n))
            }
            Some(Tok::Minus) => {
                self.bump()?;
                let (n, _) = self.num()?;
                Some((false, n))
            }
            _ => None,
        };
        // Fold constant ± constant so the checker sees one number.
        if let (Atom::Const(v), Some((add, n))) = (&atom, adjust) {
            let folded = if add {
                v.checked_add(n)
                    .ok_or_else(|| format!("line {line}: {v} + {n} overflows u64"))?
            } else {
                v.checked_sub(n)
                    .ok_or_else(|| format!("line {line}: {v} - {n} underflows u64"))?
            };
            return Ok(Expr {
                line,
                atom: Atom::Const(folded),
                adjust: None,
            });
        }
        Ok(Expr { line, atom, adjust })
    }

    fn atom(&mut self) -> Result<(Atom, usize), String> {
        let line = self.line();
        match self.peek() {
            Some(Tok::Num(_)) => {
                let (n, line) = self.num()?;
                Ok((Atom::Const(n), line))
            }
            Some(Tok::Old) => {
                self.bump()?;
                self.eat(&Tok::LParen)?;
                let (param, _) = self.ident()?;
                self.eat(&Tok::Dot)?;
                let (field, _) = self.ident()?;
                self.eat(&Tok::RParen)?;
                Ok((Atom::Old { param, field }, line))
            }
            Some(Tok::Ident(_)) => {
                let (param, line) = self.ident()?;
                self.eat(&Tok::Dot)?;
                let (field, _) = self.ident()?;
                Ok((Atom::Field { param, field }, line))
            }
            _ => Err(format!("line {line}: expected an expression")),
        }
    }
}

