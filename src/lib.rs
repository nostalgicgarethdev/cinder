//! Cinder compiles a Solana program and its obligations together.
//!
//! The obligations are the ones Solana actually charges for and the ones that
//! show up in incident reports: who signed, who owns the account, whether the
//! account is writable, whether the data is long enough, whether a `u64` wraps,
//! and how many instructions the success path can run. A bound that makes a
//! wrap impossible deletes the wrap check. An `ensures` clause the body does
//! not establish is a compile error.

mod asm;
mod ast;
mod check;
mod codegen;
mod elf;
mod lex;
mod parse;
mod vm;

pub use codegen::{
    ERR_ACCOUNT_COUNT, ERR_DATA_LEN, ERR_DISC, ERR_DUP, ERR_EXECUTABLE, ERR_OWNER, ERR_SIGNER,
    ERR_WRITABLE,
};
pub use vm::{disassemble, Outcome};

pub use check::ERR_ARITH as ERR_OVERFLOW;
pub use check::ERR_INVARIANT;

#[derive(Clone, Debug)]
pub struct CompileError {
    pub message: String,
}

impl std::fmt::Display for CompileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CompileError {}

#[derive(Clone, Debug)]
pub struct IxReport {
    pub name: String,
    pub executed: u64,
    pub budget: u64,
    pub notes: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct Report {
    pub name: String,
    pub bytes: usize,
    pub instructions: usize,
    pub shared: Vec<String>,
    pub ixs: Vec<IxReport>,
}

impl std::fmt::Display for Report {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        writeln!(
            f,
            "{}: {} bytes, {} instructions",
            self.name, self.bytes, self.instructions
        )?;
        for note in &self.shared {
            writeln!(f, "  {note}")?;
        }
        for ix in &self.ixs {
            writeln!(
                f,
                "  {}: {} instructions on the worst success path, budget {}, headroom {}",
                ix.name,
                ix.executed,
                ix.budget,
                ix.budget.saturating_sub(ix.executed)
            )?;
            for note in &ix.notes {
                writeln!(f, "    {note}")?;
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug)]
pub struct Compiled {
    pub elf: Vec<u8>,
    pub text: Vec<u8>,
    pub report: Report,
}

pub fn compile(src: &str) -> Result<Compiled, CompileError> {
    let program = parse::parse(src).map_err(err)?;
    let checked = check::check(&program).map_err(err)?;
    let built = codegen::codegen(&checked).map_err(err)?;
    for (ix, executed) in checked.ixs.iter().zip(&built.executed) {
        if *executed > ix.budget {
            return Err(err(format!(
                "line {}: `{}` runs {} instructions on its worst success path, budget is {}",
                ix.line, ix.name, executed, ix.budget
            )));
        }
    }
    let elf = elf::link(&built.text);
    elf::validate(&elf).map_err(err)?;
    let report = Report {
        name: checked.name,
        bytes: elf.len(),
        instructions: built.text.len() / 8,
        shared: checked.invariants.iter().map(|g| g.note.clone()).collect(),
        ixs: checked
            .ixs
            .iter()
            .zip(&built.executed)
            .map(|(ix, executed)| IxReport {
                name: ix.name.clone(),
                executed: *executed,
                budget: ix.budget,
                notes: ix.notes.clone(),
            })
            .collect(),
    };
    Ok(Compiled {
        elf,
        text: built.text,
        report,
    })
}

/// Run a compiled program against one instruction input buffer.
///
/// `input` is the buffer the Solana loader passes in r1. Account data lives
/// inside it, so a successful store shows up in `input` afterwards.
pub fn execute(program: &Compiled, input: &mut [u8]) -> Result<Outcome, String> {
    let text = elf::text(&program.elf)?;
    if text != program.text {
        return Err("ELF text segment does not match the assembler".into());
    }
    vm::execute(&text, input)
}

fn err(message: String) -> CompileError {
    CompileError { message }
}
