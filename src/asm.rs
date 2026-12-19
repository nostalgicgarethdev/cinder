//! sBPF v3 instruction encoder.
//!
//! Immediates of ALU and jump instructions are sign-extended by the processor.
//! `lddw` is the one exception: its two halves are raw 32-bit pieces.

#[derive(Clone, Debug)]
enum Slot {
    Mark(u32),
    Insn {
        code: u8,
        dst: u8,
        src: u8,
        off: i16,
        imm: i32,
        /// Label this jump lands on. `off` is filled in when the block is linked.
        jump: Option<u32>,
    },
}

pub struct Asm {
    slots: Vec<Slot>,
    /// Instructions on the worst-case success path emitted so far.
    pub success: u64,
    next_label: u32,
}

impl Asm {
    pub fn new() -> Self {
        Self {
            slots: Vec::new(),
            success: 0,
            next_label: 0,
        }
    }

    pub fn label(&mut self) -> u32 {
        let id = self.next_label;
        self.next_label += 1;
        id
    }

    pub fn mark(&mut self, id: u32) {
        self.slots.push(Slot::Mark(id));
    }

    pub fn emit(&mut self, code: u8, dst: u8, src: u8, off: i16, imm: i32, on_path: bool) {
        if on_path {
            self.success += 1;
        }
        self.slots.push(Slot::Insn {
            code,
            dst,
            src,
            off,
            imm,
            jump: None,
        });
    }

    pub fn jump(&mut self, code: u8, dst: u8, src: u8, imm: i32, label: u32, on_path: bool) {
        if on_path {
            self.success += 1;
        }
        self.slots.push(Slot::Insn {
            code,
            dst,
            src,
            off: 0,
            imm,
            jump: Some(label),
        });
    }

    /// Move a u64 into a register. Values above `i32::MAX` use `lddw` because
    /// `mov` sign-extends its immediate.
    pub fn mov_u64(&mut self, dst: u8, val: u64, on_path: bool) {
        if val <= i32::MAX as u64 {
            self.emit(MOV_IMM, dst, 0, 0, val as i32, on_path);
        } else {
            self.lddw(dst, val, on_path);
        }
    }

    pub fn lddw(&mut self, dst: u8, val: u64, on_path: bool) {
        let lo = val as u32 as i32;
        let hi = (val >> 32) as u32 as i32;
        self.emit(LDDW, dst, 0, 0, lo, on_path);
        self.emit(0, 0, 0, 0, hi, on_path);
    }

    pub fn link(self) -> Result<(Vec<u8>, u64), String> {
        let mut pcs = Vec::with_capacity(self.slots.len());
        let mut pc = 0i32;
        for slot in &self.slots {
            match slot {
                Slot::Mark(_) => pcs.push(None),
                Slot::Insn { .. } => {
                    pcs.push(Some(pc));
                    pc += 1;
                }
            }
        }
        let text_len = pc;
        let mut label_pc = vec![None; self.next_label as usize];
        for (i, slot) in self.slots.iter().enumerate() {
            if let Slot::Mark(id) = slot {
                let mut at = text_len;
                for next in pcs.iter().skip(i + 1) {
                    if let Some(p) = next {
                        at = *p;
                        break;
                    }
                }
                label_pc[*id as usize] = Some(at);
            }
        }
        let mut text = Vec::with_capacity(text_len as usize * 8);
        for (i, slot) in self.slots.iter().enumerate() {
            let Slot::Insn {
                code,
                dst,
                src,
                off,
                imm,
                jump,
                ..
            } = slot
            else {
                continue;
            };
            let off = if let Some(label) = jump {
                let target = label_pc[*label as usize].ok_or("jump to unknown label")?;
                let here = pcs[i].unwrap();
                let rel = target - (here + 1);
                i16::try_from(rel).map_err(|_| {
                    format!("jump of {rel} instructions does not fit in i16")
                })?
            } else {
                *off
            };
            text.extend_from_slice(&encode(*code, *dst, *src, off, *imm));
        }
        Ok((text, self.success))
    }
}

pub fn encode(code: u8, dst: u8, src: u8, off: i16, imm: i32) -> [u8; 8] {
    let mut b = [0u8; 8];
    b[0] = code;
    b[1] = (dst & 0x0f) | (src << 4);
    b[2..4].copy_from_slice(&off.to_le_bytes());
    b[4..8].copy_from_slice(&imm.to_le_bytes());
    b
}

pub const ADD_IMM: u8 = 0x07;
pub const ADD_REG: u8 = 0x0f;
pub const SUB_REG: u8 = 0x1f;
pub const AND_IMM: u8 = 0x57;
pub const MOV_IMM: u8 = 0xb7;
pub const MOV_REG: u8 = 0xbf;
pub const LDDW: u8 = 0x18;
pub const LDXB: u8 = 0x71;
pub const LDXDW: u8 = 0x79;
pub const STXDW: u8 = 0x7b;
pub const JEQ_IMM: u8 = 0x15;
pub const JEQ_REG: u8 = 0x1d;
pub const JGE_IMM: u8 = 0x35;
pub const JGE_REG: u8 = 0x3d;
pub const JLE_IMM: u8 = 0xb5;
pub const JLE_REG: u8 = 0xbd;
pub const EXIT: u8 = 0x95;
