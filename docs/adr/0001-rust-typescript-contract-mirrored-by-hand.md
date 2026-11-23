# The Rust-TypeScript contract is mirrored by hand

Command names, event names and the types sent to the frontend are written once in Rust and once in `app/src/api.ts`, with no generator (ts-rs, specta) and no test comparing the two. We decided this on 2026-11-18. The contract is small (about 25 commands, 10 events, 8 types), a mismatch shows on first use, and a generator adds a dependency to every build.

What must not be duplicated is a rule. When both sides would compute the same answer from raw fields, the backend computes it and sends the answer. Examples are whether the meeting is online, whether it can be transcribed again, and when its audio will be deleted.

Reopen this if the contract grows well past its current size or a mismatch reaches a user.
