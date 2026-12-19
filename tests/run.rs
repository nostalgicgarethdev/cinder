use cinder::{
    compile, disassemble, execute, ERR_ACCOUNT_COUNT, ERR_DATA_LEN, ERR_DISC, ERR_DUP,
    ERR_EXECUTABLE, ERR_OVERFLOW, ERR_OWNER, ERR_SIGNER, ERR_WRITABLE, ERR_INVARIANT,
};

const HELLO: &str = include_str!("../examples/hello.cin");
const COUNTER: &str = include_str!("../examples/counter.cin");
const TWICE: &str = include_str!("../examples/twice.cin");
const LOOSE: &str = include_str!("../examples/loose.cin");
const LIE: &str = include_str!("../examples/lie.cin");

#[test]
fn hello_is_a_v3_elf_and_returns_success() {
    let program = compile(HELLO).unwrap();
    assert!(program.report.bytes < 400, "hello is {} bytes", program.report.bytes);
    assert_eq!(program.elf[0..4], [0x7f, b'E', b'L', b'F']);
    // e_flags at offset 48 is 3 (sBPF v3). e_machine at 18 is EM_BPF.
    assert_eq!(u32::from_le_bytes(program.elf[48..52].try_into().unwrap()), 3);
    assert_eq!(u16::from_le_bytes(program.elf[18..20].try_into().unwrap()), 0x00f7);

    let mut input = Vec::new();
    input.extend_from_slice(&0u64.to_le_bytes());
    input.extend_from_slice(&1u64.to_le_bytes());
    input.push(0);
    let out = execute(&program, &mut input).unwrap();
    assert_eq!(out.status, 0, "{}", disassemble(&program.text));
    assert_eq!(out.steps, program.report.ixs[0].executed);
}

#[test]
fn counter_obeys_the_account_abi_and_the_meter() {
    let program = compile(COUNTER).unwrap();
    let id = [0x11u8; 32];

    let mut ok = accounts(1, 9, 5, &id, &id, 1, 1, 0);
    assert_eq!(ok.data_at[0], 96);
    assert_eq!(ok.data_at[1], 10440);
    let out = execute(&program, &mut ok.buf).unwrap();
    assert_eq!(out.status, 0, "{}", disassemble(&program.text));
    assert_eq!(out.steps, program.report.ixs[0].executed, "{}", disassemble(&program.text));
    assert_eq!(u64::from_le_bytes(ok.buf[10440..10448].try_into().unwrap()), 6);

    // Aligned lengths take the short arm of the padding diamond.
    let mut aligned = accounts(0, 8, 5, &id, &id, 1, 1, 0);
    let short = execute(&program, &mut aligned.buf).unwrap();
    assert_eq!(short.status, 0);
    assert!(short.steps < out.steps);

    // 999_999 is the last value increment accepts. 1_000_000 trips the
    // inserted guard. 1_000_001 trips the account invariant first.
    let mut last = accounts(1, 9, 999_999, &id, &id, 1, 1, 0);
    assert_eq!(execute(&program, &mut last.buf).unwrap().status, 0);
    assert_eq!(u64::from_le_bytes(last.buf[last.data_at[1]..last.data_at[1] + 8].try_into().unwrap()), 1_000_000);

    let mut edge = accounts(1, 9, 1_000_000, &id, &id, 1, 1, 0);
    let before = edge.buf[edge.data_at[1]..edge.data_at[1] + 8].to_vec();
    assert_eq!(execute(&program, &mut edge.buf).unwrap().status, ERR_OVERFLOW);
    assert_eq!(&edge.buf[edge.data_at[1]..edge.data_at[1] + 8], before.as_slice());

    let mut corrupt = accounts(1, 9, 1_000_001, &id, &id, 1, 1, 0);
    assert_eq!(execute(&program, &mut corrupt.buf).unwrap().status, ERR_INVARIANT);

    let mut unsigned = accounts(1, 9, 5, &id, &id, 0, 1, 0);
    assert_eq!(execute(&program, &mut unsigned.buf).unwrap().status, ERR_SIGNER);

    let mut frozen = accounts(1, 9, 5, &id, &id, 1, 0, 0);
    assert_eq!(execute(&program, &mut frozen.buf).unwrap().status, ERR_WRITABLE);

    let mut owned = accounts(1, 9, 5, &id, &[0x22; 32], 1, 1, 0);
    assert_eq!(execute(&program, &mut owned.buf).unwrap().status, ERR_OWNER);

    let mut short_data = accounts(1, 4, 0, &id, &id, 1, 1, 0);
    assert_eq!(execute(&program, &mut short_data.buf).unwrap().status, ERR_DATA_LEN);

    let mut exec = accounts(1, 9, 5, &id, &id, 1, 1, 1);
    assert_eq!(execute(&program, &mut exec.buf).unwrap().status, ERR_EXECUTABLE);

    let mut bad_disc = accounts(1, 9, 5, &id, &id, 1, 1, 0);
    let len_at = bad_disc.buf.len() - 1 - 32;
    bad_disc.buf[len_at] = 9;
    assert_eq!(execute(&program, &mut bad_disc.buf).unwrap().status, ERR_DISC);

    let mut reset = accounts(1, 9, 5, &id, &id, 1, 1, 0);
    let len_at = reset.buf.len() - 1 - 32;
    reset.buf[len_at] = 1;
    let reset_out = execute(&program, &mut reset.buf).unwrap();
    assert_eq!(reset_out.status, 0);
    assert_eq!(reset_out.steps, program.report.ixs[1].executed);
    assert_eq!(u64::from_le_bytes(reset.buf[reset.data_at[1]..reset.data_at[1] + 8].try_into().unwrap()), 0);

    let mut few = 1u64.to_le_bytes().to_vec();
    assert_eq!(execute(&program, &mut few).unwrap().status, ERR_ACCOUNT_COUNT);

    let mut dup = accounts(1, 9, 5, &id, &id, 1, 1, 0);
    dup.buf[8] = 0;
    assert_eq!(execute(&program, &mut dup.buf).unwrap().status, ERR_DUP);
}

#[test]
fn one_guard_covers_two_adds() {
    let tight = compile(TWICE).unwrap();
    let loose = compile(LOOSE).unwrap();
    let tight_n = tight.report.ixs[0].executed;
    let loose_n = loose.report.ixs[0].executed;
    assert!(
        tight_n < loose_n,
        "requires should delete a guard: tight {tight_n}, loose {loose_n}\n{tight}\n{loose}",
        tight = tight.report,
        loose = loose.report
    );
    assert!(tight.report.ixs[0].notes.iter().any(|n| n.contains("discharged")));
    assert!(loose.report.ixs[0].notes.iter().filter(|n| n.starts_with("kept:")).count() >= 2);

    let id = [0x11u8; 32];
    let mut input = accounts(1, 9, 7, &id, &id, 1, 1, 0);
    let out = execute(&tight, &mut input.buf).unwrap();
    assert_eq!(out.status, 0, "{}", disassemble(&tight.text));
    assert_eq!(out.steps, tight_n, "{}", disassemble(&tight.text));
    assert_eq!(u64::from_le_bytes(input.buf[input.data_at[1]..input.data_at[1] + 8].try_into().unwrap()), 9);

    // MAX does not satisfy `<= MAX-2`. The require fires and the word is unchanged.
    let mut overflow = accounts(1, 9, u64::MAX, &id, &id, 1, 1, 0);
    assert_eq!(execute(&tight, &mut overflow.buf).unwrap().status, cinder::ERR_INVARIANT);
    assert_eq!(u64::from_le_bytes(overflow.buf[overflow.data_at[1]..overflow.data_at[1] + 8].try_into().unwrap()), u64::MAX);
}

#[test]
fn a_false_ensures_does_not_compile() {
    let err = compile(LIE).unwrap_err();
    assert!(err.message.contains("ensures not proved"), "{}", err.message);
}

#[test]
fn instructions_share_one_account_list() {
    let src = r#"
        program mixed
        account Counter { count: u64 }
        ix open(user: signer, state: mut Counter)
          budget 100
        { }
        ix shut(state: mut Counter)
          budget 100
        { }
    "#;
    let err = compile(src).unwrap_err();
    assert!(err.message.contains("same accounts"), "{}", err.message);
}

#[test]
fn a_budget_smaller_than_the_path_is_rejected() {
    let src = r#"
        program tiny
        ix ping()
          budget 1
        { }
    "#;
    let err = compile(src).unwrap_err();
    assert!(err.message.contains("budget"), "{}", err.message);
}

struct Input {
    buf: Vec<u8>,
    data_at: Vec<usize>,
}

/// Build a loader input the same way `deserialize_account_info` walks it.
/// `state_owner` is the owner of the second account. `program` is the id the
/// instruction must match.
fn accounts(
    user_len: usize,
    state_len: usize,
    count: u64,
    program: &[u8; 32],
    state_owner: &[u8; 32],
    signer: u8,
    writable: u8,
    executable: u8,
) -> Input {
    let mut state = vec![0u8; state_len.max(8)];
    state.resize(state_len, 0);
    if state_len >= 8 {
        state[..8].copy_from_slice(&count.to_le_bytes());
    }
    let specs = [
        Acct {
            signer,
            writable: 0,
            executable: 0,
            owner: [0u8; 32],
            data: vec![0u8; user_len],
        },
        Acct {
            signer: 0,
            writable,
            executable,
            owner: *state_owner,
            data: state,
        },
    ];
    let mut buf = Vec::new();
    buf.extend_from_slice(&(specs.len() as u64).to_le_bytes());
    let mut data_at = Vec::new();
    for acct in &specs {
        let start = buf.len();
        buf.push(0xff);
        buf.push(acct.signer);
        buf.push(acct.writable);
        buf.push(acct.executable);
        buf.extend_from_slice(&0u32.to_le_bytes());
        buf.extend_from_slice(&[0u8; 32]);
        buf.extend_from_slice(&acct.owner);
        buf.extend_from_slice(&0u64.to_le_bytes());
        buf.extend_from_slice(&(acct.data.len() as u64).to_le_bytes());
        let data_ptr = start + 88;
        assert_eq!(buf.len(), data_ptr);
        data_at.push(data_ptr);
        buf.extend_from_slice(&acct.data);
        let mut end = data_ptr + acct.data.len() + 10_240 + 8;
        let mis = end & 7;
        if mis != 0 {
            end += 8 - mis;
        }
        buf.resize(end, 0);
    }
    buf.extend_from_slice(&1u64.to_le_bytes());
    buf.push(0);
    buf.extend_from_slice(program);
    Input { buf, data_at }
}

struct Acct {
    signer: u8,
    writable: u8,
    executable: u8,
    owner: [u8; 32],
    data: Vec<u8>,
}
