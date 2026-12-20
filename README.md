# Cinder

CA: [`43pxBj1f3L8VqobQabFNTmticipiUCSZRVrgCpr1pump`](https://solscan.io/token/43pxBj1f3L8VqobQabFNTmticipiUCSZRVrgCpr1pump)

A language for Solana programs. The program, the account checks, the overflow bounds, and the compute budget are one file. The compiler emits an sBPF v3 ELF. No Rust compiler, no LLVM, no separate proof file.

```
program counter

account Counter {
  count: u64 <= 1000000
}

ix increment(user: signer, state: mut Counter)
  budget 4000
  ensures state.count == old(state.count) + 1
{
  state.count = state.count + 1
}
```

```
$ cargo run -- check examples/counter.cin
counter: 1176 bytes, 124 instructions
  kept: invariant state.count <= 1000000
  increment: 86 instructions on the worst success path, budget 4000, headroom 3914
    kept: state.count <= 999999 so state.count + 1 fits
    discharged: state.count + 1
    ensures: proved state.count == old(state.count) + 1
```

`state.count + 1` is a plain add. The bound `<= 999999` is the only guard, because that is what makes the add and the account invariant true. `ensures` is checked before any byte is written. A body that does not establish it does not compile.

## Where Lean and Rattle leave Solana

Lean 4 is the prover Solana people already use. You prove a model, then another toolchain extracts or compiles something else to sBPF. The bytes on chain are not the proof.

Rattle is a Rust-like language whose proofs reach an x86-64 executable. The Solana compilers built on it in the days after the release compile a subset and set the `requires` and `ensures` clauses aside. A Rattle program on Solana is not a proved program. Rattle's own target is an x86 Linux process, not the sBPF v3 loader.

Cinder only talks about what a Solana instruction has to get right:

- the account is a signer, writable, owned by this program, not executable, and long enough
- a `u64` does not wrap, and a declared bound still holds after the write
- the success path stays inside the budget you wrote down
- `ensures` is true, or there is no binary

A bound that implies a later check deletes that check. `examples/twice.cin` states `count <= u64::MAX - 2` once and then adds 1 twice. Both adds are discharged. The same body without the clause, `examples/loose.cin`, keeps a guard on each add: 94 instructions against 89.

Hello World is a 328-byte sBPF v3 ELF. The success path is 12 instructions.

## Build

```
cargo run -- check examples/counter.cin
cargo run -- build examples/counter.cin -o counter.so
cargo test
```

`build` writes an ELF with `e_machine = EM_BPF` and `e_flags = 3`. The header follows SIMD-0189: two load segments, read-only data at virtual address 0 and text at `1 << 32`.

The instruction data's first byte is the instruction index. `increment` is 0 and `reset` is 1 in the counter example. The accounts are passed in the order they are named, and the count must match.

## What the tests run

`cargo test` loads the ELF back out of its text segment, checks the SIMD-0189 header, and runs the instructions on the account layout from `solana_program_entrypoint::deserialize`. The counter test pins the data addresses by hand (96 and 10440 for the unaligned fixture) and checks them against the executor:

- `5` becomes `6`, and the measured steps equal the reported worst-case count
- aligned account lengths take fewer steps than unaligned ones
- `999999` increments, `1000000` returns 108 and does not write, `1000001` returns 107
- a missing signer, a read-only account, the wrong owner, short data, an executable account, a bad discriminator, a duplicate, and the wrong account count each return their own code
- `reset` stores 0
- two discharged adds cost less than two guarded adds, and `7` becomes `9`
- `examples/lie.cin` is rejected because `ensures state.count == 0` is false
- a budget of 1 is rejected

The executor implements the ALU, load, store, and jump opcodes Cinder emits. It is not Agave. It does not model syscalls, and this version does not emit any.

`tests/sbpf.rs` loads the same ELFs in Agave's `solana-sbpf` 0.22 interpreter (`Executable::from_elf`, `RequisiteVerifier`, interpreted execution). The runtime's input pointer is passed in r1, and the account buffer is mapped at the input address. Hello returns 0 in 12 compute units. The counter changes 5 to 6 in 86 compute units. A count of 1000000 returns 108 in 82 compute units and stays 1000000. The buffer matches the in-tree executor on each of those runs.

## Limits

This version has no loops, no cross-program calls, no program-derived addresses, and no type other than `u64`. Every instruction in a program takes the same accounts. The prover compares one field with one constant. It is not a replacement for Mathlib, and it does not prove the encoding down to an x86 core. The grammar is in `LANGUAGE.md`.
