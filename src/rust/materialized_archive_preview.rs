//! Restricted, review-only materialization binding primitive.
//!
//! The caller must supply an independently authenticated graph node, archive
//! manifest and locked archive length, and observations from a stable snapshot.
//! This function performs no I/O, extraction, authentication, or lease admission.

use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use zed_interfaces::{
    RegistryArchiveEntryKindV1, RegistryArchiveManifestV1, ResolvedDependencyNode,
};

const MAX_ENTRIES: usize = 4096;
const MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Observed regular file in a caller-protected snapshot. Not a filesystem handle.
#[derive(Clone, Copy)]
pub struct ObservedFile<'a> {
    pub path: &'a str,
    pub mode: u32,
    pub bytes: &'a [u8],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum BindingError {
    #[error("invalid archive manifest")]
    Manifest,
    #[error("archive identity does not match expected package")]
    Identity,
    #[error("archive bytes or length differ from expected identity")]
    Archive,
    #[error("unsupported flat-file materialization profile")]
    Unsupported,
    #[error("materialization exceeds preview limits")]
    Limit,
    #[error("observed files differ from expected manifest")]
    Tree,
}

impl BindingError {
    #[must_use]
    pub const fn kind(self) -> &'static str {
        match self {
            Self::Manifest => "manifest",
            Self::Identity => "identity",
            Self::Archive => "archive",
            Self::Unsupported => "unsupported",
            Self::Limit => "limit",
            Self::Tree => "tree",
        }
    }
}

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

/// Checks one already-authenticated package under a deliberately narrow profile.
///
/// Success is comparison evidence only. It is not a signed receipt, proof of
/// graph completeness, proof of extraction, or permission to execute a build.
pub fn check_flat_materialization(
    expected: &ResolvedDependencyNode,
    manifest: &RegistryArchiveManifestV1,
    locked_archive_size: u64,
    archive: &[u8],
    observed: &[ObservedFile<'_>],
) -> Result<(), BindingError> {
    if manifest.entries.len() > MAX_ENTRIES
        || observed.len() > MAX_ENTRIES
        || manifest.expanded_size > MAX_BYTES
        || archive.len() as u64 > MAX_BYTES
    {
        return Err(BindingError::Limit);
    }
    manifest.validate().map_err(|_| BindingError::Manifest)?;
    check_identity(expected, manifest)?;
    check_archive(manifest, locked_archive_size, archive)?;
    check_profile(manifest)?;
    check_tree(manifest, observed)
}

fn check_identity(
    expected: &ResolvedDependencyNode,
    manifest: &RegistryArchiveManifestV1,
) -> Result<(), BindingError> {
    let graph_digest = format!("sha256:{}", manifest.archive_sha256);
    if expected.id.registry_id != manifest.registry_id
        || expected.id.org != manifest.org
        || expected.id.name != manifest.name
        || expected.id.version != manifest.version
        || expected.artifact_digest.as_deref() != Some(graph_digest.as_str())
    {
        return Err(BindingError::Identity);
    }
    Ok(())
}

fn check_archive(
    manifest: &RegistryArchiveManifestV1,
    locked_archive_size: u64,
    archive: &[u8],
) -> Result<(), BindingError> {
    if locked_archive_size == 0
        || archive.len() as u64 != locked_archive_size
        || sha(archive) != manifest.archive_sha256
    {
        return Err(BindingError::Archive);
    }
    Ok(())
}

fn check_profile(manifest: &RegistryArchiveManifestV1) -> Result<(), BindingError> {
    if manifest.entries.iter().any(|entry| {
        entry.kind != RegistryArchiveEntryKindV1::File
            || entry.path.contains('/')
            || entry.path.contains('\\')
    }) {
        return Err(BindingError::Unsupported);
    }
    Ok(())
}

fn check_tree(
    manifest: &RegistryArchiveManifestV1,
    observed: &[ObservedFile<'_>],
) -> Result<(), BindingError> {
    if observed.len() != manifest.entries.len() {
        return Err(BindingError::Tree);
    }
    observed.iter().try_fold(0_u64, |total, file| {
        total
            .checked_add(file.bytes.len() as u64)
            .filter(|size| *size <= MAX_BYTES)
            .ok_or(BindingError::Limit)
    })?;
    let files: BTreeMap<_, _> = observed.iter().map(|file| (file.path, file)).collect();
    if files.len() != observed.len() {
        return Err(BindingError::Tree);
    }
    for entry in &manifest.entries {
        let file = files.get(entry.path.as_str()).ok_or(BindingError::Tree)?;
        if file.mode != entry.mode || file.bytes.len() as u64 != entry.size {
            return Err(BindingError::Tree);
        }
        let actual = sha(file.bytes);
        if entry.sha256.as_deref() != Some(actual.as_str()) {
            return Err(BindingError::Tree);
        }
    }
    Ok(())
}
