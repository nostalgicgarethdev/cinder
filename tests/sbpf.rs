//! The ELFs Cinder emits, executed by Agave's solana-sbpf interpreter.

use std::ptr::NonNull;
use std::sync::Arc;

use cinder::{compile, execute, ERR_OVERFLOW};
use solana_sbpf::{
    aligned_memory::AlignedMemory,
    ebpf,
    elf::Executable,
    error::StableResult,
    memory_region::{MemoryMapping, MemoryRegion},
    program::BuiltinProgram,
    verifier::RequisiteVerifier,
    vm::{CallFrame, Config, ContextObject, EbpfVm, ExecutionMode},
};

const HELLO: &str = include_str!("../examples/hello.cin");
const COUNTER: &str = include_str!("../examples/counter.cin");

struct Ctx {
    remaining: u64,
    mapping: MemoryMapping,
}

impl ContextObject for Ctx {
    fn consume(&mut self, amount: u64) {
        self.remaining = self.remaining.saturating_sub(amount);
    }

    fn get_remaining(&self) -> u64 {
        self.remaining
    }

    fn active_mapping_ptr(&mut self) -> NonNull<MemoryMapping> {
        NonNull::from(&mut self.mapping)
    }
}

fn sbpf_run(elf: &[u8], input: &mut [u8]) -> (u64, u64) {
    let loader = Arc::new(BuiltinProgram::<Ctx>::new_loader(Config::default()));
    let executable = Executable::from_elf(elf, loader.clone()).expect("elf");
    executable.verify::<RequisiteVerifier>().expect("verifier");
    let config = executable.get_config().clone();
    let version = executable.get_sbpf_version();
    let mut stack = AlignedMemory::<{ ebpf::HOST_ALIGN }>::zero_filled(config.stack_size());
    let mut heap = AlignedMemory::<{ ebpf::HOST_ALIGN }>::zero_filled(32);
    let stack_len = stack.len();
    let regions = vec![
        executable.get_ro_region(),
        MemoryRegion::new(&mut stack, ebpf::MM_STACK_START),
        MemoryRegion::new(&mut heap, ebpf::MM_HEAP_START),
        MemoryRegion::new(input as *mut [u8], ebpf::MM_INPUT_START),
    ];
    let mapping = unsafe { MemoryMapping::new(regions, &config, version).expect("mapping") };
    let mut ctx = Ctx {
        remaining: 100_000,
        mapping,
    };
    let mut vm = EbpfVm::new(loader, version, &mut ctx, stack_len);
    // The runtime passes the input pointer in r1. The VM leaves it at zero.
    vm.registers[1] = ebpf::MM_INPUT_START;
    let mut frames = vec![CallFrame::default(); config.max_call_depth];
    let (cu, result) =
        vm.execute_program(&executable, &mut ExecutionMode::Interpreted, &mut frames);
    match result {
        StableResult::Ok(status) => (status, cu),
        StableResult::Err(error) => panic!("sbpf: {error}"),
    }
}

fn counter_input(count: u64) -> (Vec<u8>, usize) {
    let program = [0x11u8; 32];
    let user_len = 1usize;
    let state_len = 9usize;
    let mut state = vec![0u8; state_len];
    state[..8].copy_from_slice(&count.to_le_bytes());
    let specs = [
        (1u8, 0u8, 0u8, [0u8; 32], vec![0u8; user_len]),
        (0u8, 1u8, 0u8, program, state),
    ];
    let mut buf = Vec::new();
    buf.extend_from_slice(&(specs.len() as u64).to_le_bytes());
    let mut data_at = 0usize;
    for (index, (signer, writable, executable, owner, data)) in specs.into_iter().enumerate() {
        let start = buf.len();
        buf.push(0xff);
        buf.push(signer);
        buf.push(writable);
        buf.push(executable);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 32]);
        buf.extend_from_slice(&owner);
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&(data.len() as u64).to_le_bytes());
        let data_ptr = start + 88;
        assert_eq!(buf.len(), data_ptr);
        if index == 1 {
            data_at = data_ptr;
        }
        buf.extend_from_slice(&data);
        let mut end = data_ptr + data.len() + 10_240 + 8;
        let mis = end & 7;
        if mis != 0 {
            end += 8 - mis;
        }
        buf.resize(end, 0);
    }
    buf.extend_from_slice(&1u64.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(&program);
    assert_eq!(data_at, 10440);
    (buf, data_at)
}

fn read_u64(buf: &[u8], at: usize) -> u64 {
    u64::from_le_bytes(buf[at..at + 8].try_into().unwrap())
}

#[test]
fn solana_sbpf_runs_the_elf() {
    let hello = compile(HELLO).unwrap();
    let mut input = Vec::new();
    input.extend_from_slice(&0u64.to_le_bytes());
    input.extend_from_slice(&1u64.to_le_bytes());
    input.push(0);
    let mut twin = input.clone();
    let local = execute(&hello, &mut twin).unwrap();
    let (status, cu) = sbpf_run(&hello.elf, &mut input);
    assert_eq!(status, 0);
    assert_eq!(cu, local.steps);
    assert_eq!(cu, hello.report.ixs[0].executed);
    assert_eq!(input, twin);

    let counter = compile(COUNTER).unwrap();
    let (mut input, at) = counter_input(5);
    let mut twin = input.clone();
    let local = execute(&counter, &mut twin).unwrap();
    let (status, cu) = sbpf_run(&counter.elf, &mut input);
    assert_eq!(status, 0);
    assert_eq!(read_u64(&input, at), 6);
    assert_eq!(cu, local.steps);
    assert_eq!(cu, counter.report.ixs[0].executed);
    assert_eq!(input, twin);

    let (mut input, at) = counter_input(1_000_000);
    let mut twin = input.clone();
    let local = execute(&counter, &mut twin).unwrap();
    let (status, cu) = sbpf_run(&counter.elf, &mut input);
    assert_eq!(status, ERR_OVERFLOW);
    assert_eq!(read_u64(&input, at), 1_000_000);
    assert_eq!(cu, local.steps);
    assert_eq!(input, twin);
}
