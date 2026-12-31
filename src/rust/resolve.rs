//! Scheme-aware resolution against registry metadata.
//!
//! `zed-interfaces` answers "does this version string satisfy this
//! requirement?" without knowing which package is being asked about.
//! [`zed_interfaces::version::resolve`] takes a bare list of version strings,
//! so it cannot tell that a package declared itself `opaque` — and an opaque
//! package resolved through range algebra silently installs something its
//! publisher never promised.
//!
//! This module takes the whole [`PackageMetadata`] the registry served, so the
//! package's own [`VersionScheme`] decides how its requirement is read, and a
//! failure says which of the three different things went wrong instead of
//! collapsing to `None`.

use zed_interfaces::other_registry::OTHER_REGISTRIES;
use zed_interfaces::other_version::{
    newest_other_registry_version, validate_other_registry_requirement,
};
use zed_interfaces::registry::PackageMetadata;
use zed_interfaces::version::{Requirement, VersionScheme, parse_version, resolve};

/// Why a requirement did not resolve. These are distinct on purpose: a typo in
/// a requirement and a package that simply has not published a matching
/// version need different fixes, and `Option::None` cannot tell them apart.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ResolveError {
    /// The registry knows the package but it has no installable versions.
    #[error("{package} has no published versions")]
    NoVersions { package: String },

    /// The requirement cannot mean anything for this package's scheme.
    #[error("`{requirement}` is not a valid requirement for {package}: {reason}")]
    InvalidRequirement {
        package: String,
        requirement: String,
        reason: String,
    },

    /// A well-formed requirement that nothing published satisfies.
    #[error("{package} has no version matching `{requirement}`; published: {published}")]
    Unsatisfied {
        package: String,
        requirement: String,
        published: String,
    },
}

impl ResolveError {
    /// Stable machine-readable kind, shared with the conformance corpus so
    /// every language implementation agrees on *which* failure it is.
    pub fn kind(&self) -> &'static str {
        match self {
            ResolveError::NoVersions { .. } => "no_versions",
            ResolveError::InvalidRequirement { .. } => "invalid_requirement",
            ResolveError::Unsatisfied { .. } => "unsatisfied",
        }
    }
}

/// Detect only malformed dotted numeric requirements that the semver parser
/// demotes to exact tags. A wildcard followed by any additional segment is a
/// typo, and more than three all-numeric components are not semver. Valid
/// calendar-like exact tags such as `2026.07.24` and ordinary opaque tags such
/// as `1.nginx` and `1.x86_64` remain exact.
fn looks_like_malformed_dotted_numeric_requirement(input: &str) -> bool {
    let mut segments = input.split('.');
    let Some(first) = segments.next() else {
        return false;
    };
    if first.is_empty() || !first.bytes().all(|byte| byte.is_ascii_digit()) {
        return false;
    }

    let mut segment_count = 1;
    let mut all_numeric = true;
    let mut saw_wildcard = false;
    for segment in segments {
        segment_count += 1;
        if saw_wildcard {
            return true;
        }
        if matches!(segment, "x" | "X" | "*") {
            saw_wildcard = true;
            all_numeric = false;
            continue;
        }
        if segment.is_empty() {
            return false;
        }
        if segment.bytes().all(|byte| byte.is_ascii_digit()) {
            continue;
        }
        return false;
    }

    all_numeric && segment_count > 3
}

/// Test one published version against one requirement using the package's
/// declared scheme.
///
/// This small predicate is intentionally shared by graph solvers and clients.
/// Keeping it here prevents the CLI from growing a second, subtly different
/// interpretation of opaque, semver, and calver requirements.
#[must_use]
pub fn requirement_matches(scheme: VersionScheme, requirement: &str, published: &str) -> bool {
    match scheme {
        VersionScheme::Opaque => requirement == published,
        VersionScheme::Semver | VersionScheme::Calver => {
            Requirement::parse(requirement).matches(published)
        }
    }
}

/// Resolve `requirement` against what the registry says a package published.
///
/// Returns the version in its **original spelling** — the store address and
/// the VCS tag have to stay faithful to what the publisher tagged, so a
/// normalized form is never substituted.
///
/// Under [`VersionScheme::Opaque`] a requirement must be an exact tag: those
/// packages have no ordering, so `^1.0` is not "everything 1.x", it is a
/// mistake that would otherwise resolve through semver algebra by accident.
pub fn resolve_version<'a>(
    metadata: &'a PackageMetadata,
    requirement: &str,
) -> Result<&'a str, ResolveError> {
    let package = metadata.full_name();

    if metadata.versions.is_empty() {
        return Err(ResolveError::NoVersions { package });
    }

    // Another registry's versions are ordered by the rules of that registry.
    if OTHER_REGISTRIES.contains(&metadata.org.as_str()) {
        validate_other_registry_requirement(&metadata.org, requirement).map_err(|reason| {
            ResolveError::InvalidRequirement {
                package: package.clone(),
                requirement: requirement.to_string(),
                reason,
            }
        })?;
        return newest_other_registry_version(&metadata.org, requirement, &metadata.versions)
            .ok_or_else(|| ResolveError::Unsatisfied {
                package,
                requirement: requirement.to_string(),
                published: metadata.versions.join(", "),
            });
    }

    let scheme = metadata.version_scheme;
    let parsed = Requirement::parse(requirement);

    if scheme == VersionScheme::Opaque && matches!(parsed, Requirement::Range(_)) {
        return Err(ResolveError::InvalidRequirement {
            package,
            requirement: requirement.to_string(),
            reason: "opaque-versioned packages have no range algebra; require an exact tag"
                .to_string(),
        });
    }

    // A range that looks like one but does not parse (`^1.x.y`, `1.x.y`, or
    // `1.2.3.4`) would degrade into an exact tag and never match. The pinned
    // polyglot interfaces baseline predates bare dotted-wildcard validation, so
    // retain the same narrowly scoped guard locally until all generated clients
    // move to the current contract.
    if scheme != VersionScheme::Opaque {
        if let Err(reason) = Requirement::validate(requirement) {
            return Err(ResolveError::InvalidRequirement {
                package,
                requirement: requirement.to_string(),
                reason,
            });
        }
        if matches!(&parsed, Requirement::Exact(_))
            && looks_like_malformed_dotted_numeric_requirement(requirement)
        {
            return Err(ResolveError::InvalidRequirement {
                package,
                requirement: requirement.to_string(),
                reason:
                    "looks like a dotted semver range but has an invalid wildcard or segment shape"
                        .to_string(),
            });
        }
    }

    resolve(&parsed, &metadata.versions).ok_or_else(|| ResolveError::Unsatisfied {
        package,
        requirement: requirement.to_string(),
        published: metadata.versions.join(", "),
    })
}

/// The newest installable version, ignoring prereleases.
///
/// `PackageMetadata::latest` is what the registry computed when the package was
/// last published; it can lag a yank. This recomputes from the version list the
/// same response carried, so a client never offers a version the same payload
/// says is gone.
pub fn latest_stable(metadata: &PackageMetadata) -> Option<&str> {
    if metadata.version_scheme == VersionScheme::Opaque
        || OTHER_REGISTRIES.contains(&metadata.org.as_str())
    {
        // No ordering exists, or another registry decides, so "newest" is only
        // what the registry recorded — and only if that version is still
        // listed.
        return metadata
            .latest
            .as_deref()
            .filter(|latest| metadata.versions.iter().any(|v| v == latest));
    }
    metadata
        .versions
        .iter()
        .filter_map(|raw| parse_version(raw).map(|parsed| (parsed, raw)))
        .filter(|(parsed, _)| parsed.pre.is_empty())
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(_, raw)| raw.as_str())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn metadata(scheme: VersionScheme, versions: &[&str]) -> PackageMetadata {
        let versions: Vec<String> = versions.iter().map(|v| v.to_string()).collect();
        serde_json::from_value(serde_json::json!({
            "org": "acme",
            "name": "http-kit",
            "vcs": "git",
            "repo_url": "https://github.com/acme/http-kit",
            "description": null,
            "latest": versions.last(),
            "versions": versions,
            "version_scheme": scheme,
            "tags": [],
        }))
        .expect("metadata fixture matches the shared contract")
    }

    #[test]
    fn a_range_picks_the_highest_stable_match_in_its_published_spelling() {
        let meta = metadata(
            VersionScheme::Semver,
            &["1.0.0", "1.4.0", "1.5.0-rc.1", "2.0.0"],
        );
        assert_eq!(resolve_version(&meta, "^1.2").unwrap(), "1.4.0");
    }

    #[test]
    fn the_single_version_predicate_is_scheme_aware() {
        assert!(requirement_matches(VersionScheme::Semver, "^1.2", "1.9.0"));
        assert!(!requirement_matches(VersionScheme::Semver, "^1.2", "2.0.0"));
        assert!(requirement_matches(
            VersionScheme::Calver,
            ">=2026.7",
            "2026.07.24"
        ));
        assert!(requirement_matches(
            VersionScheme::Opaque,
            "release-candidate-1",
            "release-candidate-1"
        ));
        assert!(!requirement_matches(VersionScheme::Opaque, "^1.0", "1.9.0"));
    }

    #[test]
    fn an_opaque_package_refuses_a_range_instead_of_resolving_it_by_accident() {
        let meta = metadata(
            VersionScheme::Opaque,
            &["legacy-api", "release-candidate-1"],
        );
        let error = resolve_version(&meta, "^1.0").unwrap_err();
        assert_eq!(error.kind(), "invalid_requirement");
        assert_eq!(resolve_version(&meta, "legacy-api").unwrap(), "legacy-api");
    }

    #[test]
    fn malformed_dotted_ranges_are_requirement_errors_without_false_positives() {
        let meta = metadata(
            VersionScheme::Semver,
            &["1.0.0", "1.9.0", "1.nginx", "1.x86_64", "2026.07.24"],
        );
        for requirement in ["^1.x.y", "1.x.y", "1.X.y", "1.*.y", "1.2.3.4"] {
            assert_eq!(
                resolve_version(&meta, requirement).unwrap_err().kind(),
                "invalid_requirement",
                "{requirement}"
            );
        }
        assert_eq!(resolve_version(&meta, "1.x").unwrap(), "1.9.0");
        assert_eq!(resolve_version(&meta, "1.nginx").unwrap(), "1.nginx");
        assert_eq!(resolve_version(&meta, "1.x86_64").unwrap(), "1.x86_64");
        assert_eq!(resolve_version(&meta, "2026.07.24").unwrap(), "2026.07.24");
        assert_eq!(
            resolve_version(&meta, "^9.0").unwrap_err().kind(),
            "unsatisfied"
        );
    }

    #[test]
    fn a_package_with_nothing_published_says_so() {
        let meta = metadata(VersionScheme::Semver, &[]);
        assert_eq!(
            resolve_version(&meta, "^1.0").unwrap_err().kind(),
            "no_versions"
        );
    }

    #[test]
    fn an_error_names_every_level_of_the_package() {
        let mut meta = metadata(VersionScheme::Semver, &[]);
        let message = |meta: &PackageMetadata| resolve_version(meta, "^1").unwrap_err().to_string();
        assert_eq!(message(&meta), "acme/http-kit has no published versions");
        meta.project = Some("net".into());
        assert_eq!(
            message(&meta),
            "@acme.net.http-kit has no published versions"
        );
    }

    #[test]
    fn calendar_versions_resolve_through_the_same_range_algebra() {
        let meta = metadata(VersionScheme::Calver, &["2026.06.01", "2026.07.24"]);
        assert_eq!(resolve_version(&meta, ">=2026.7").unwrap(), "2026.07.24");
    }

    #[test]
    fn latest_stable_ignores_prereleases_and_a_stale_latest_field() {
        let mut meta = metadata(VersionScheme::Semver, &["1.0.0", "2.0.0", "2.1.0-rc.1"]);
        meta.latest = Some("2.1.0-rc.1".to_string());
        assert_eq!(latest_stable(&meta), Some("2.0.0"));

        // A yanked `latest` that is no longer listed must not be offered.
        let mut opaque = metadata(VersionScheme::Opaque, &["legacy-api"]);
        opaque.latest = Some("withdrawn".to_string());
        assert_eq!(latest_stable(&opaque), None);
    }

    #[test]
    fn another_registry_orders_its_own_versions() {
        let package = PackageMetadata {
            org: "nuget".into(),
            latest: Some("7.1.5.1".into()),
            ..metadata(VersionScheme::Semver, &["7.1.5", "7.1.5.1", "8.0.0-rc.1"])
        };
        assert_eq!(resolve_version(&package, "^7.1").ok(), Some("7.1.5.1"));
        assert_eq!(resolve_version(&package, "=7.1.5.1").ok(), Some("7.1.5.1"));
        assert_eq!(latest_stable(&package), Some("7.1.5.1"));
        assert!(matches!(
            resolve_version(&package, "^8"),
            Err(ResolveError::Unsatisfied { .. })
        ));
        assert!(matches!(
            resolve_version(&package, ">=7 || <3"),
            Err(ResolveError::InvalidRequirement { .. })
        ));
    }
}
