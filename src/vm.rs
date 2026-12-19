//! Interpreter for the sBPF instructions Cinder emits.
//!
//! This is the meter the budget is checked against. It is not the Solana
//! runtime: it has no syscalls, and it only accepts the ALU, load, store, and
//! jump opcodes the backend uses. A program that steps off the input buffer or
//! the stack is an error.

const INPUT: u64 = 0x4_0000_0000;
const STACK: u64 = 0x2_0000_0000;
const STACK_LEN: u64 = 4096;

pub struct Outcome {
    pub status: u64,
    pub steps: u64,
}

pub fn execute(text: &[u8], input: &mut [u8]) -> Result<Outcome, String> {
    if text.len() % 8 != 0 {
        return Err("text length is not a multiple of 8".into());
    }
    let n = text.len() / 8;
    let mut regs = [0u64; 11];
    regs[1] = INPUT;
    regs[10] = STACK + STACK_LEN;
    let mut stack = vec![0u8; STACK_LEN as usize];
    let mut pc: i64 = 0;
    let mut steps = 0u64;

    while pc >= 0 && (pc as usize) < n {
        steps += 1;
        if steps > 1_000_000 {
            return Err("step limit".into());
        }
        let ins = insn(text, pc as usize);
        pc += 1;
        let dst = ins.dst as usize;
        let src = ins.src as usize;
        match ins.code {
            0x18 => {
                if pc as usize >= n {
                    return Err("lddw runs off the end".into());
                }
                let next = insn(text, pc as usize);
                let lo = ins.imm as u32 as u64;
                let hi = next.imm as u32 as u64;
                regs[dst] = lo | (hi << 32);
                pc += 1;
                steps += 1;
            }
            0xb7 => regs[dst] = ins.imm as i64 as u64,
            0xbf => regs[dst] = regs[src],
            0x07 => regs[dst] = regs[dst].wrapping_add(ins.imm as i64 as u64),
            0x0f => regs[dst] = regs[dst].wrapping_add(regs[src]),
            0x1f => regs[dst] = regs[dst].wrapping_sub(regs[src]),
            0x57 => regs[dst] &= ins.imm as i64 as u64,
            0x79 => {
                let addr = regs[src].wrapping_add(ins.off as i64 as u64);
                regs[dst] = load(&stack, input, addr, 8)?;
            }
            0x71 => {
                let addr = regs[src].wrapping_add(ins.off as i64 as u64);
                regs[dst] = load(&stack, input, addr, 1)?;
            }
            0x7b => {
                let addr = regs[dst].wrapping_add(ins.off as i64 as u64);
                store(&mut stack, input, addr, regs[src])?;
            }
            0x05 => pc += ins.off as i64,
            0x15 => {
                if regs[dst] == (ins.imm as i64 as u64) {
                    pc += ins.off as i64;
                }
            }
            0x1d => {
                if regs[dst] == regs[src] {
                    pc += ins.off as i64;
                }
            }
            0x35 => {
                if regs[dst] >= (ins.imm as i64 as u64) {
                    pc += ins.off as i64;
                }
            }
            0x3d => {
                if regs[dst] >= regs[src] {
                    pc += ins.off as i64;
                }
            }
            0xb5 => {
                if regs[dst] <= (ins.imm as i64 as u64) {
                    pc += ins.off as i64;
                }
            }
            0xbd => {
                if regs[dst] <= regs[src] {
                    pc += ins.off as i64;
                }
            }
            0x95 => {
                return Ok(Outcome {
                    status: regs[0],
                    steps,
                });
            }
            other => {
                return Err(format!(
                    "opcode {other:#x} at instruction {} is not emitted by cinder",
                    pc - 1
                ));
            }
        }
    }
    Err(format!("program counter {pc} left the text"))
}

struct Insn {
    code: u8,
    dst: u8,
    src: u8,
    off: i16,
    imm: i32,
}

fn insn(text: &[u8], pc: usize) -> Insn {
    let b = &text[pc * 8..pc * 8 + 8];
    Insn {
        code: b[0],
        dst: b[1] & 0x0f,
        src: b[1] >> 4,
        off: i16::from_le_bytes([b[2], b[3]]),
        imm: i32::from_le_bytes([b[4], b[5], b[6], b[7]]),
    }
}

fn load(stack: &[u8], input: &[u8], addr: u64, n: usize) -> Result<u64, String> {
    let bytes = region(stack, input, addr, n)?;
    let mut buf = [0u8; 8];
    buf[..n].copy_from_slice(bytes);
    Ok(u64::from_le_bytes(buf))
}

fn store(stack: &mut [u8], input: &mut [u8], addr: u64, value: u64) -> Result<(), String> {
    let n = 8;
    if let Some(i) = offset(INPUT, input.len(), addr, n) {
        input[i..i + n].copy_from_slice(&value.to_le_bytes());
        return Ok(());
    }
    if let Some(i) = offset(STACK, stack.len(), addr, n) {
        stack[i..i + n].copy_from_slice(&value.to_le_bytes());
        return Ok(());
    }
    Err(format!("store of 8 bytes at {addr:#x} is outside input and stack"))
}

fn region<'a>(stack: &'a [u8], input: &'a [u8], addr: u64, n: usize) -> Result<&'a [u8], String> {
    if let Some(i) = offset(INPUT, input.len(), addr, n) {
        return Ok(&input[i..i + n]);
    }
    if let Some(i) = offset(STACK, stack.len(), addr, n) {
        return Ok(&stack[i..i + n]);
    }
    Err(format!("load of {n} bytes at {addr:#x} is outside input and stack"))
}

fn offset(base: u64, len: usize, addr: u64, n: usize) -> Option<usize> {
    if addr < base {
        return None;
    }
    let i = (addr - base) as usize;
    if i.checked_add(n)? <= len {
        Some(i)
    } else {
        None
    }
}

pub fn disassemble(text: &[u8]) -> String {
    let mut out = String::new();
    let mut pc = 0;
    while pc < text.len() / 8 {
        let ins = insn(text, pc);
        if ins.code == 0x18 {
            let next = insn(text, pc + 1);
            let val = (ins.imm as u32 as u64) | ((next.imm as u32 as u64) << 32);
            out.push_str(&format!("{pc:4}  lddw r{}, {val}\n", ins.dst));
            pc += 2;
            continue;
        }
        let name = match ins.code {
            0xb7 => format!("mov r{}, {}", ins.dst, ins.imm),
            0xbf => format!("mov r{}, r{}", ins.dst, ins.src),
            0x07 => format!("add r{}, {}", ins.dst, ins.imm),
            0x0f => format!("add r{}, r{}", ins.dst, ins.src),
            0x1f => format!("sub r{}, r{}", ins.dst, ins.src),
            0x57 => format!("and r{}, {}", ins.dst, ins.imm),
            0x79 => format!("ldxdw r{}, [r{}{:+}]", ins.dst, ins.src, ins.off),
            0x71 => format!("ldxb r{}, [r{}{:+}]", ins.dst, ins.src, ins.off),
            0x7b => format!("stxdw [r{}{:+}], r{}", ins.dst, ins.off, ins.src),
            0x05 => format!("ja {:+}", ins.off),
            0x15 => format!("jeq r{}, {}, {:+}", ins.dst, ins.imm, ins.off),
            0x1d => format!("jeq r{}, r{}, {:+}", ins.dst, ins.src, ins.off),
            0x35 => format!("jge r{}, {}, {:+}", ins.dst, ins.imm, ins.off),
            0x3d => format!("jge r{}, r{}, {:+}", ins.dst, ins.src, ins.off),
            0xb5 => format!("jle r{}, {}, {:+}", ins.dst, ins.imm, ins.off),
            0xbd => format!("jle r{}, r{}, {:+}", ins.dst, ins.src, ins.off),
            0x95 => "exit".to_string(),
            _ => format!(".byte {:#x}", ins.code),
        };
        out.push_str(&format!("{pc:4}  {name}\n"));
        pc += 1;
    }
    out
}
