//! Implementations of the zed-pkg contract defined in
//! [`zed-interfaces`](https://github.com/zed-pkg/zed-interfaces).
//!
//! The split is deliberate:
//!
//! * `zed-interfaces` is **shape** — the types, their serialization, and the
//!   validation that says whether a document is well-formed. Every service and
//!   client depends on it, so it must stay cheap to compile and free of
//!   opinion.
//! * `zed-lib` is **behavior** — the logic that composes those types into
//!   answers: resolution, planning, policy. It depends on `zed-interfaces` and
//!   is depended on by `zed-cli`, the servers, and the front ends.
//!
//! Behavior that lives in `zed-interfaces` today (version parsing, exclude
//! matching, ecosystem detection) moves here one module at a time; the
//! interface crate keeps the types and re-exports nothing. Until a module has
//! moved, do not copy it — depend on it.
//!
//! Rust is the first slice. Dart and TypeScript implementations of the same
//! behavior live beside it under `src/`, verified against the shared corpus in
//! `conformance/`, so a front end and the CLI cannot disagree about a plan.

pub mod foreign_selection;
pub mod materialized_archive_preview;
pub mod namespace_plan;
pub mod package_security;
pub mod resolve;

pub use namespace_plan::plan_registry_namespaces;
pub use package_security::{
    PACKAGE_DEPENDENCY_CLOSURE_FORMAT_V1, PACKAGE_DEPENDENCY_CLOSURE_MAX_DEPENDENCIES,
    PackageDependencyClosureError, PackageDependencyClosureEvidence,
    recompute_package_dependency_closure, verify_package_dependency_closure,
};
pub use resolve::{ResolveError, latest_stable, requirement_matches, resolve_version};
