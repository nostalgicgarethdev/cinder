# Cinder

File extension: `.cin`

A program is one or more instructions that take the same accounts. The first byte of the instruction data selects the instruction, in source order, starting at 0.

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

## Accounts

A parameter is `name: signer`, `name: mut Type`, `name: Type`, or a combination such as `name: signer mut Type`.

- `signer` requires the signer flag.
- `mut` requires the writable flag. A store to a parameter that is not `mut` is a compile error.
- A typed account must be owned by this program, must not be executable, and its data must be at least as long as the layout.
- Fields are little-endian `u64`s, packed at the start of the account data.
- `count: u64 <= N` is an inclusive bound. The prologue rejects a larger value. The default bound is `u64::MAX`.
- Every instruction in the program takes the same parameters, in the same order. The client passes exactly those accounts. The walk is straight-line, so the budget is one number.

## Instructions

`budget N` is the most instructions the success path may execute. The compiler counts the longer arm of the account-data alignment check. A larger number is a compile error.

`requires` and `require ... else CODE` compare one field with one constant. A `requires` that the current bounds do not already prove is emitted as a guard. A guard the bounds already prove is deleted.

`old(account.field)` is the value at entry. It is legal in `requires` and `ensures`.

`ensures` is proved from the body or the program does not compile. The forms that are proved are:

- `account.field == constant`
- `account.field == old(account.field) + constant`
- `account.field == old(account.field) - constant`
- `account.field` compared with a constant by `<`, `<=`, `>`, `>=`

An addition or subtraction is a plain ALU instruction when the bounds show the result fits in `u64` and in the field bound. Otherwise the compiler inserts the missing bound as a guard and then emits the plain instruction.

The body can assign `account.field = constant` or `account.field = account.field + constant` or `account.field = account.field - constant`. Semicolons are optional.

## Failures

The program returns 0 on success. These codes are reserved:

| Code | Cause |
| ---: | --- |
| 100 | account count is not the number the instruction names |
| 101 | a `signer` account did not sign |
| 102 | a `mut` account is not writable |
| 103 | a typed account is not owned by this program |
| 104 | account data is shorter than its layout |
| 105 | a declared account is a duplicate |
| 106 | instruction data is empty or the discriminator is unknown |
| 107 | an account bound or a `requires` clause failed |
| 108 | an inserted arithmetic guard failed |
| 109 | an account is executable |

A `require ... else CODE` uses the code you write. Code 0 is rejected because 0 means success.

## This version

No loops, no cross-program invocation, no program-derived addresses, and no types other than `u64`. The account list is fixed per program. The prover handles one field and one constant at a time.
