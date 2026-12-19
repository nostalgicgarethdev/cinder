//! Lower a checked program to sBPF v3.
//!
//! The account walk follows `solana_program_entrypoint::deserialize`. Each
//! non-duplicate account is 88 bytes of header, then `data_len` bytes, then
//! 10,240 bytes of realloc padding, then the 8-byte rent epoch, then padding
//! that brings the running offset to a multiple of 8.
//!
//! `executed[i]` is the number of instructions the success path runs for
//! instruction `i` when every account's data length is not a multiple of 8.
//! That is the longer arm of the alignment diamond. Failure stubs are not
//! counted: they return sooner.

use crate::asm::*;
use crate::check::{Bound, Checked, Guard, Op};

pub const ERR_ACCOUNT_COUNT: u64 = 100;
pub const ERR_SIGNER: u64 = 101;
pub const ERR_WRITABLE: u64 = 102;
pub const ERR_OWNER: u64 = 103;
pub const ERR_DATA_LEN: u64 = 104;
pub const ERR_DUP: u64 = 105;
pub const ERR_DISC: u64 = 106;
pub const ERR_EXECUTABLE: u64 = 109;

const MAX_PERMITTED_DATA_INCREASE: i32 = 10_240;

pub struct Built {
    pub text: Vec<u8>,
    pub executed: Vec<u64>,
}

pub fn codegen(program: &Checked) -> Result<Built, String> {
    let mut asm = Asm::new();
    let n = program.params.len() as i32;

    // r9 holds the input base for the alignment math. r1 is the cursor.
    asm.emit(MOV_REG, 9, 1, 0, 0, true);
    asm.emit(LDXDW, 2, 1, 0, 0, true);
    branch(&mut asm, JEQ_IMM, 2, 0, n, ERR_ACCOUNT_COUNT);
    asm.emit(ADD_IMM, 1, 0, 0, 8, true);

    for (i, param) in program.params.iter().enumerate() {
        asm.emit(MOV_REG, 2, 1, 0, 0, true);
        asm.emit(STXDW, 10, 2, slot(i), 0, true);
        asm.emit(LDXB, 2, 1, 0, 0, true);
        branch(&mut asm, JEQ_IMM, 2, 0, 0xff, ERR_DUP);
        if param.signer {
            asm.emit(LDXB, 2, 1, 1, 0, true);
            branch(&mut asm, JEQ_IMM, 2, 0, 1, ERR_SIGNER);
        }
        if param.mutable {
            asm.emit(LDXB, 2, 1, 2, 0, true);
            branch(&mut asm, JEQ_IMM, 2, 0, 1, ERR_WRITABLE);
        }
        asm.emit(LDXB, 2, 1, 3, 0, true);
        branch(&mut asm, JEQ_IMM, 2, 0, 0, ERR_EXECUTABLE);

        asm.emit(LDXDW, 3, 1, 80, 0, true);
        asm.emit(MOV_REG, 4, 1, 0, 0, true);
        asm.emit(ADD_IMM, 4, 0, 0, 88, true);
        asm.emit(ADD_REG, 4, 3, 0, 0, true);
        asm.emit(ADD_IMM, 4, 0, 0, MAX_PERMITTED_DATA_INCREASE, true);
        asm.emit(ADD_IMM, 4, 0, 0, 8, true);
        asm.emit(MOV_REG, 1, 4, 0, 0, true);

        // Align the byte offset from the input base up to a multiple of 8.
        // The not-taken arm is the longer one, and it is the one we count.
        asm.emit(MOV_REG, 4, 1, 0, 0, true);
        asm.emit(SUB_REG, 4, 9, 0, 0, true);
        asm.emit(AND_IMM, 4, 0, 0, 7, true);
        let aligned = asm.label();
        asm.jump(JEQ_IMM, 4, 0, 0, aligned, true);
        asm.emit(MOV_IMM, 5, 0, 0, 8, true);
        asm.emit(SUB_REG, 5, 4, 0, 0, true);
        asm.emit(ADD_REG, 1, 5, 0, 0, true);
        asm.mark(aligned);
    }

    asm.emit(LDXDW, 2, 1, 0, 0, true);
    branch(&mut asm, JGE_IMM, 2, 0, 1, ERR_DISC);
    asm.emit(MOV_REG, 8, 1, 0, 0, true);
    asm.emit(ADD_IMM, 8, 0, 0, 8, true);

    let needs_owner = program.params.iter().any(|p| p.layout.is_some());
    if needs_owner {
        asm.emit(ADD_IMM, 1, 0, 0, 8, true);
        asm.emit(ADD_REG, 1, 2, 0, 0, true);
        asm.emit(MOV_REG, 6, 1, 0, 0, true);
        for (i, param) in program.params.iter().enumerate() {
            let Some(layout) = param.layout else {
                continue;
            };
            load_base(&mut asm, i, 2);
            asm.emit(ADD_IMM, 2, 0, 0, 40, true);
            for word in 0..4 {
                let off = (word * 8) as i16;
                asm.emit(LDXDW, 3, 2, off, 0, true);
                asm.emit(LDXDW, 4, 6, off, 0, true);
                branch(&mut asm, JEQ_REG, 3, 4, 0, ERR_OWNER);
            }
            let size = (program.layouts[layout].fields.len() * 8) as i32;
            load_base(&mut asm, i, 2);
            asm.emit(LDXDW, 3, 2, 80, 0, true);
            branch(&mut asm, JGE_IMM, 3, 0, size, ERR_DATA_LEN);
        }
    }

    for guard in &program.invariants {
        emit_guard(&mut asm, guard);
    }

    asm.emit(LDXB, 2, 8, 0, 0, true);
    let prologue = asm.success;

    let mut labels = Vec::with_capacity(program.ixs.len());
    for (i, _) in program.ixs.iter().enumerate() {
        let label = asm.label();
        labels.push(label);
        asm.jump(JEQ_IMM, 2, 0, i as i32, label, false);
    }
    fail(&mut asm, ERR_DISC);

    let mut executed = Vec::with_capacity(program.ixs.len());
    for (i, ix) in program.ixs.iter().enumerate() {
        asm.mark(labels[i]);
        let start = asm.success;
        for op in &ix.ops {
            match op {
                Op::Guard(guard) => emit_guard(&mut asm, guard),
                Op::StoreConst { param, field, value, .. } => {
                    load_base(&mut asm, *param, 2);
                    asm.mov_u64(3, *value, true);
                    asm.emit(STXDW, 2, 3, field_off(*field), 0, true);
                }
                Op::StoreAdd { param, field, add, .. } => {
                    let off = field_off(*field);
                    load_base(&mut asm, *param, 2);
                    asm.emit(LDXDW, 3, 2, off, 0, true);
                    if *add <= i32::MAX as u64 {
                        asm.emit(ADD_IMM, 3, 0, 0, *add as i32, true);
                    } else {
                        asm.lddw(4, *add, true);
                        asm.emit(ADD_REG, 3, 4, 0, 0, true);
                    }
                    asm.emit(STXDW, 2, 3, off, 0, true);
                }
                Op::StoreSub { param, field, sub, .. } => {
                    let off = field_off(*field);
                    load_base(&mut asm, *param, 2);
                    asm.emit(LDXDW, 3, 2, off, 0, true);
                    asm.mov_u64(4, *sub, true);
                    asm.emit(SUB_REG, 3, 4, 0, 0, true);
                    asm.emit(STXDW, 2, 3, off, 0, true);
                }
            }
        }
        asm.mov_u64(0, 0, true);
        asm.emit(EXIT, 0, 0, 0, 0, true);
        let body = asm.success - start;
        executed.push(prologue + i as u64 + 1 + body);
    }

    let (text, _) = asm.link()?;
    Ok(Built { text, executed })
}

fn emit_guard(asm: &mut Asm, guard: &Guard) {
    load_field(asm, guard.param, guard.field, 2);
    let (imm_op, reg_op) = match guard.kind {
        Bound::Le => (JLE_IMM, JLE_REG),
        Bound::Ge => (JGE_IMM, JGE_REG),
        Bound::Eq => (JEQ_IMM, JEQ_REG),
    };
    if guard.rhs <= i32::MAX as u64 {
        branch(asm, imm_op, 2, 0, guard.rhs as i32, guard.code);
    } else {
        asm.lddw(3, guard.rhs, true);
        branch(asm, reg_op, 2, 3, 0, guard.code);
    }
}

fn load_base(asm: &mut Asm, param: usize, dst: u8) {
    asm.emit(LDXDW, dst, 10, slot(param), 0, true);
}

fn field_off(field: usize) -> i16 {
    // Account data begins 88 bytes into the serialized account.
    (88 + field * 8) as i16
}

fn load_field(asm: &mut Asm, param: usize, field: usize, dst: u8) {
    load_base(asm, param, dst);
    asm.emit(LDXDW, dst, dst, field_off(field), 0, true);
}

fn slot(param: usize) -> i16 {
    -8 * (param as i16 + 1)
}

fn branch(asm: &mut Asm, code: u8, dst: u8, src: u8, imm: i32, err: u64) {
    let ok = asm.label();
    asm.jump(code, dst, src, imm, ok, true);
    fail(asm, err);
    asm.mark(ok);
}

fn fail(asm: &mut Asm, code: u64) {
    asm.mov_u64(0, code, false);
    asm.emit(EXIT, 0, 0, 0, 0, false);
}
