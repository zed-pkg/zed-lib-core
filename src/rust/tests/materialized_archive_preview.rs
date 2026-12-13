use serde_json::Value;
use sha2::{Digest, Sha256};
use zed_interfaces::{
    PackageVersionIdentity, RegistryArchiveEntryKindV1, RegistryArchiveEntryV1,
    RegistryArchiveManifestV1, ResolvedDependencyNode,
};
use zed_lib::materialized_archive_preview::{ObservedFile, check_flat_materialization};

fn sha(bytes: &[u8]) -> String {
    format!("{:x}", Sha256::digest(bytes))
}

const ARCHIVE: &[u8] = b"synthetic archive identity, not an encoded archive";
const FILE: &[u8] = b"synthetic file";
const LICENSE: &[u8] = b"license";

fn fixture() -> (
    ResolvedDependencyNode,
    RegistryArchiveManifestV1,
    Vec<ObservedFile<'static>>,
) {
    let registry_id = format!("zpkg-registry:{}", "a".repeat(32));
    let node = ResolvedDependencyNode {
        id: PackageVersionIdentity {
            registry_id: registry_id.clone(),
            org: "demo".into(),
            name: "lib".into(),
            version: "1.0.0".into(),
        },
        artifact_digest: Some(format!("sha256:{}", sha(ARCHIVE))),
        features: vec![],
    };
    let manifest = RegistryArchiveManifestV1 {
        schema: RegistryArchiveManifestV1::SCHEMA_V1.into(),
        registry_id,
        org: "demo".into(),
        name: "lib".into(),
        version: "1.0.0".into(),
        archive_sha256: sha(ARCHIVE),
        expanded_size: (FILE.len() + LICENSE.len()) as u64,
        entries: vec![
            RegistryArchiveEntryV1 {
                path: "lib.atto".into(),
                kind: RegistryArchiveEntryKindV1::File,
                mode: 0o644,
                size: FILE.len() as u64,
                sha256: Some(sha(FILE)),
                link_target: None,
            },
            RegistryArchiveEntryV1 {
                path: "license.txt".into(),
                kind: RegistryArchiveEntryKindV1::File,
                mode: 0o644,
                size: LICENSE.len() as u64,
                sha256: Some(sha(LICENSE)),
                link_target: None,
            },
        ],
    };
    let observed = vec![
        ObservedFile {
            path: "lib.atto",
            mode: 0o644,
            bytes: FILE,
        },
        ObservedFile {
            path: "license.txt",
            mode: 0o644,
            bytes: LICENSE,
        },
    ];
    (node, manifest, observed)
}

fn replay_case(case: &Value) {
    let (mut node, mut manifest, mut observed) = fixture();
    let mut archive = ARCHIVE;
    let mut size = ARCHIVE.len() as u64;
    match case["mutation"].as_str().unwrap() {
        "none" => {}
        "permutation" => observed.reverse(),
        "missing_digest" => node.artifact_digest = None,
        "nested" => manifest.entries[0].path = "lib/source.atto".into(),
        "bad_manifest" => manifest.expanded_size += 1,
        "registry" => node.id.registry_id = format!("zpkg-registry:{}", "b".repeat(32)),
        "graph_digest" => node.artifact_digest = Some(format!("sha256:{}", "0".repeat(64))),
        "size" => size += 1,
        "archive" => archive = b"different",
        "bytes" => observed[0].bytes = b"changed",
        "mode" => observed[0].mode = 0o755,
        "missing" => {
            observed.pop();
        }
        "extra" => observed.push(ObservedFile {
            path: "extra",
            mode: 0o644,
            bytes: b"",
        }),
        "duplicate" => observed[1] = observed[0],
        other => panic!("unknown draft mutation: {other}"),
    }
    let actual = check_flat_materialization(&node, &manifest, size, archive, &observed)
        .map_or_else(|error| error.kind(), |()| "ok");
    assert_eq!(
        actual,
        case["expected"].as_str().unwrap(),
        "{}",
        case["name"]
    );
}

#[test]
fn replay_draft_binding_corpus() {
    let cases: Value = serde_json::from_str(include_str!(
        "../../../conformance/draft/flat-materialized-archive-v1.json"
    ))
    .unwrap();
    for case in cases.as_array().unwrap() {
        replay_case(case);
    }
}

#[test]
fn finite_observation_sequences_match_exact_membership_oracle() {
    let (node, manifest, observed) = fixture();
    let alphabet = [
        observed[0],
        observed[1],
        ObservedFile {
            path: "extra",
            mode: 0o644,
            bytes: b"",
        },
        ObservedFile {
            path: "lib.atto",
            mode: 0o644,
            bytes: b"changed",
        },
    ];
    for len in 0..=3_u32 {
        for word in 0..4_usize.pow(len) {
            let symbols: Vec<_> = (0..len).map(|i| word / 4_usize.pow(i) % 4).collect();
            let candidate: Vec<_> = symbols.iter().map(|&i| alphabet[i]).collect();
            let expected = symbols == [0, 1] || symbols == [1, 0];
            let actual = check_flat_materialization(
                &node,
                &manifest,
                ARCHIVE.len() as u64,
                ARCHIVE,
                &candidate,
            )
            .is_ok();
            assert_eq!(actual, expected, "observation sequence: {symbols:?}");
        }
    }
}

#[test]
fn identity_and_materialization_checks_compose() {
    // Five independent switches: identity, archive size, bytes, mode, order.
    // Reordering is allowed; every other mismatch must deny admission.
    for mask in 0..32 {
        let (mut node, manifest, mut observed) = fixture();
        if mask & 1 != 0 {
            node.id.version = "2.0.0".into();
        }
        let size = ARCHIVE.len() as u64 + u64::from(mask & 2 != 0);
        if mask & 4 != 0 {
            observed[0].bytes = b"changed";
        }
        if mask & 8 != 0 {
            observed[1].mode = 0o755;
        }
        if mask & 16 != 0 {
            observed.reverse();
        }
        let admitted =
            check_flat_materialization(&node, &manifest, size, ARCHIVE, &observed).is_ok();
        assert_eq!(admitted, mask & 15 == 0, "configuration {mask}");
    }
}

#[test]
fn comparison_limits_are_explicit() {
    let (node, manifest, observed) = fixture();
    let too_many = vec![observed[0]; 4097];
    let result = check_flat_materialization(
        &node,
        &manifest,
        ARCHIVE.len() as u64,
        ARCHIVE,
        &too_many,
    );
    assert_eq!(
        result,
        Err(zed_lib::materialized_archive_preview::BindingError::Limit)
    );

    let oversized = RegistryArchiveManifestV1 {
        expanded_size: 64 * 1024 * 1024 + 1,
        ..manifest
    };
    let result = check_flat_materialization(
        &node,
        &oversized,
        ARCHIVE.len() as u64,
        ARCHIVE,
        &observed,
    );
    assert_eq!(
        result,
        Err(zed_lib::materialized_archive_preview::BindingError::Limit)
    );
}
