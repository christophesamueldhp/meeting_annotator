# The Rust-TypeScript contract is mirrored by hand

Command names, event names, and payload types are declared in Rust and in [`app/src/api.ts`](../../app/src/api.ts). We chose to maintain both declarations by hand on 2026-11-18 to keep code generation out of the build.

[`app/src-tauri/tests/contract.rs`](../../app/src-tauri/tests/contract.rs) compares the registered command and declared event names with the TypeScript calls. It also compares JSON keys and tagged variants from representative Rust payloads with their TypeScript declarations. The checks run in `cargo test --workspace`.

The backend computes shared rules and sends the answers. It decides whether a meeting is online, whether it can be transcribed again, and when its audio will be deleted.

Reopen this if the contract grows well past its current size or a mismatch reaches a user.
