//! sBPF v3 ELF container.
//!
//! The header rules are SIMD-0189. The version flag `e_flags = 3` is SIMD-0161.
//! Section headers are omitted: the loader ignores them.

pub const EM_BPF: u16 = 0x00f7;
pub const EF_SBPF_V3: u32 = 3;
pub const TEXT_VADDR: u64 = 1 << 32;

/// Wrap executable bytes in an sBPF v3 ELF.
///
/// The file has two loadable segments. The first is 8 bytes of read-only
/// marker data. The second is the program text at virtual address `1 << 32`.
pub fn link(text: &[u8]) -> Vec<u8> {
    assert!(text.len() % 8 == 0, "sBPF text must be a multiple of 8");
    let rodata = *b"CINDER\0\0";
    debug_assert_eq!(rodata.len(), 8);

    let phoff = 64u64;
    let phnum = 2u16;
    let ro_off = phoff + phnum as u64 * 56;
    let text_off = ro_off + rodata.len() as u64;
    let entry = TEXT_VADDR;

    let mut buf = Vec::with_capacity(text_off as usize + text.len());
    // e_ident
    buf.extend_from_slice(&[
        0x7f, b'E', b'L', b'F', // mag
        2,    // ELFCLASS64
        1,    // ELFDATA2LSB
        1,    // EV_CURRENT
        0,    // ELFOSABI_NONE
        0,    // ABI version
        0, 0, 0, 0, 0, 0, 0, // pad
    ]);
    buf.extend_from_slice(&3u16.to_le_bytes()); // e_type ET_DYN
    buf.extend_from_slice(&EM_BPF.to_le_bytes());
    buf.extend_from_slice(&1u32.to_le_bytes()); // e_version
    buf.extend_from_slice(&entry.to_le_bytes());
    buf.extend_from_slice(&phoff.to_le_bytes());
    buf.extend_from_slice(&0u64.to_le_bytes()); // e_shoff
    buf.extend_from_slice(&EF_SBPF_V3.to_le_bytes());
    buf.extend_from_slice(&64u16.to_le_bytes()); // e_ehsize
    buf.extend_from_slice(&56u16.to_le_bytes()); // e_phentsize
    buf.extend_from_slice(&phnum.to_le_bytes());
    buf.extend_from_slice(&0u16.to_le_bytes()); // e_shentsize
    buf.extend_from_slice(&0u16.to_le_bytes()); // e_shnum
    buf.extend_from_slice(&0u16.to_le_bytes()); // e_shstrndx
    debug_assert_eq!(buf.len(), 64);

    // Program header 0: read-only data at vaddr 0.
    push_phdr(
        &mut buf,
        4, // PF_R
        ro_off,
        0,
        rodata.len() as u64,
    );
    // Program header 1: executable text.
    push_phdr(
        &mut buf,
        1, // PF_X
        text_off,
        TEXT_VADDR,
        text.len() as u64,
    );
    debug_assert_eq!(buf.len() as u64, ro_off);
    buf.extend_from_slice(&rodata);
    buf.extend_from_slice(text);
    buf
}

fn push_phdr(buf: &mut Vec<u8>, flags: u32, offset: u64, vaddr: u64, filesz: u64) {
    buf.extend_from_slice(&1u32.to_le_bytes()); // PT_LOAD
    buf.extend_from_slice(&flags.to_le_bytes());
    buf.extend_from_slice(&offset.to_le_bytes());
    buf.extend_from_slice(&vaddr.to_le_bytes());
    buf.extend_from_slice(&vaddr.to_le_bytes()); // p_paddr
    buf.extend_from_slice(&filesz.to_le_bytes());
    buf.extend_from_slice(&filesz.to_le_bytes()); // p_memsz
    buf.extend_from_slice(&8u64.to_le_bytes()); // p_align, ignored by the loader
}

/// Check the SIMD-0189 rules this linker is required to satisfy.
pub fn validate(elf: &[u8]) -> Result<(), String> {
    if elf.len() < 64 {
        return Err("file is shorter than an ELF header".into());
    }
    let mag = &elf[0..4];
    if mag != [0x7f, b'E', b'L', b'F'] {
        return Err("bad magic".into());
    }
    expect(elf[4] == 2, "ei_class")?;
    expect(elf[5] == 1, "ei_data")?;
    expect(elf[6] == 1, "ei_version")?;
    expect(elf[7] == 0, "ei_osabi")?;
    expect(elf[8] == 0, "ei_abiversion")?;
    expect(&elf[9..16] == [0; 7], "ei_pad")?;
    let machine = u16::from_le_bytes([elf[18], elf[19]]);
    expect(machine == EM_BPF, "e_machine")?;
    let version = u32::from_le_bytes(elf[20..24].try_into().unwrap());
    expect(version == 1, "e_version")?;
    let entry = u64::from_le_bytes(elf[24..32].try_into().unwrap());
    let phoff = u64::from_le_bytes(elf[32..40].try_into().unwrap());
    expect(phoff == 64, "e_phoff")?;
    let flags = u32::from_le_bytes(elf[48..52].try_into().unwrap());
    expect(flags == EF_SBPF_V3, "e_flags")?;
    let ehsize = u16::from_le_bytes([elf[52], elf[53]]);
    let phentsize = u16::from_le_bytes([elf[54], elf[55]]);
    let phnum = u16::from_le_bytes([elf[56], elf[57]]);
    expect(ehsize == 64, "e_ehsize")?;
    expect(phentsize == 56, "e_phentsize")?;
    expect(phnum >= 1, "e_phnum")?;
    let ph_end = phoff as usize + phnum as usize * 56;
    if ph_end > elf.len() {
        return Err("program headers run past the file".into());
    }

    // The first segment starts after the file header and the program headers.
    let mut prev_end = phoff + phnum as u64 * 56;
    for i in 0..phnum as usize {
        let off = 64 + i * 56;
        let p_type = u32::from_le_bytes(elf[off..off + 4].try_into().unwrap());
        let p_flags = u32::from_le_bytes(elf[off + 4..off + 8].try_into().unwrap());
        let p_offset = u64::from_le_bytes(elf[off + 8..off + 16].try_into().unwrap());
        let p_vaddr = u64::from_le_bytes(elf[off + 16..off + 24].try_into().unwrap());
        let p_paddr = u64::from_le_bytes(elf[off + 24..off + 32].try_into().unwrap());
        let p_filesz = u64::from_le_bytes(elf[off + 32..off + 40].try_into().unwrap());
        let p_memsz = u64::from_le_bytes(elf[off + 40..off + 48].try_into().unwrap());
        expect(p_type == 1, "p_type")?;
        let expect_flags = if i == 0 { 4 } else { 1 };
        let expect_vaddr = if i == 0 { 0 } else { TEXT_VADDR };
        expect(p_flags == expect_flags, "p_flags")?;
        expect(p_offset == prev_end, "p_offset")?;
        expect(p_offset <= elf.len() as u64, "p_offset in file")?;
        expect(p_offset % 8 == 0, "p_offset align")?;
        expect(p_vaddr == expect_vaddr, "p_vaddr")?;
        expect(p_paddr == p_vaddr, "p_paddr")?;
        expect(p_filesz == p_memsz, "p_filesz")?;
        expect(p_filesz <= elf.len() as u64 - p_offset, "p_filesz in file")?;
        expect(p_filesz % 8 == 0, "p_filesz align")?;
        expect(p_memsz < 1 << 32, "p_memsz")?;
        if i == 1 && (entry < p_vaddr || entry >= p_vaddr + p_memsz) {
            return Err("e_entry is outside the text segment".into());
        }
        prev_end = p_offset + p_filesz;
    }
    Ok(())
}

/// Bytes of the executable segment.
pub fn text(elf: &[u8]) -> Result<Vec<u8>, String> {
    validate(elf)?;
    let phnum = u16::from_le_bytes([elf[56], elf[57]]) as usize;
    let off = 64 + (phnum - 1) * 56;
    let p_offset = u64::from_le_bytes(elf[off + 8..off + 16].try_into().unwrap()) as usize;
    let p_filesz = u64::from_le_bytes(elf[off + 32..off + 40].try_into().unwrap()) as usize;
    Ok(elf[p_offset..p_offset + p_filesz].to_vec())
}

fn expect(ok: bool, what: &str) -> Result<(), String> {
    if ok {
        Ok(())
    } else {
        Err(format!("ELF check failed: {what}"))
    }
}
