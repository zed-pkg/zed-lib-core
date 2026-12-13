# Resolve and lock JVM and .NET dependency graphs

Status: proposed; implementation and execution pending.

Delegate native resolution to Maven and NuGet; preserve conflict semantics and target-specific assets. Frozen mode verifies complete graph and bytes, fails on drift, and never rewrites lock. Pin SDK and resolver versions; do not execute unapproved build hooks.

## Acceptance

- Add positive and negative automated tests for the contract above.
- Verify compatibility with existing grammar or package schema before adoption.
- Record actual execution evidence; do not count skipped tests.
