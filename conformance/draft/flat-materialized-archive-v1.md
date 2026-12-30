# Draft flat archive/materialization comparison

Upstream producer-side first slice for zed-interfaces#189 and atto-cli#61.
Uses the existing pinned Zed graph node and archive manifest types, not a new
wire contract. Ten draft corpus expectations are recorded before code. They are
not admitted to the existing cross-language corpus until reviewed schema and
Rust-first replay gates are complete. No TS/Dart parity claim.

Pure bounded comparison of independently expected package identity, archive
digest and locked archive length, and observed regular-file bytes/modes. Flat
files only; directories/symlinks and larger inputs are outside this preview.
No filesystem scan, extraction, signer trust, registry resolution, lock-to-node
mapping, stable snapshot lease or receipt emission. Synthetic archive bytes in
tests are not a real archive. Do not call from production until those gates
and the actual installer/consumer integration are qualified.

No local Rust execution. Exact-head CI and independent review required.
Project: https://linear.app/denman/project/githubcomzed-pkg-5a53230ae6cc.
