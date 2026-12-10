//! Read-only adapters for native resolver output. These inspect selected
//! package identities, not artifact bytes, and do not execute native tools.
//! A caller must still verify target, graph completeness, provenance and assets.

use std::collections::BTreeMap;

use serde_json::Value;

type Selection = BTreeMap<String, String>;

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, &'static str> {
    value
        .get(name)
        .and_then(Value::as_str)
        .ok_or("missing string field")
}

fn token(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 256
        && value != "."
        && value != ".."
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn exact_version(value: &str) -> bool {
    token(value)
        && value.bytes().next().is_some_and(|b| b.is_ascii_digit())
        && !value.to_ascii_lowercase().contains("snapshot")
}

fn insert(selected: &mut Selection, id: String, version: &str) -> Result<(), &'static str> {
    if !exact_version(version) {
        return Err("unsupported resolved version");
    }
    if let Some(previous) = selected.get(&id) {
        if previous != version {
            return Err("conflicting selected versions");
        }
    } else {
        selected.insert(id, version.to_string());
    }
    Ok(())
}

/// Inspect the non-verbose Maven dependency:tree JSON result for a single
/// project. The root project itself is not a dependency. Scope and
/// classpath order are intentionally not inferred from this selection.
pub fn maven_selected(json: &str) -> Result<Selection, &'static str> {
    let root: Value = serde_json::from_str(json).map_err(|_| "invalid Maven JSON")?;
    let children = root
        .get("children")
        .and_then(Value::as_array)
        .ok_or("missing root children")?;
    let mut pending: Vec<&Value> = children.iter().collect();
    let mut selected = BTreeMap::new();
    let mut count = 0usize;
    while let Some(node) = pending.pop() {
        count += 1;
        if count > 50_000 {
            return Err("too many Maven nodes");
        }
        let group = field(node, "groupId")?;
        let artifact = field(node, "artifactId")?;
        let kind = field(node, "type")?;
        let classifier = match node.get("classifier") {
            None => "",
            Some(value) => value.as_str().ok_or("invalid Maven classifier")?,
        };
        if ![group, artifact, kind].into_iter().all(token)
            || (!classifier.is_empty() && !token(classifier))
        {
            return Err("invalid Maven coordinate");
        }
        let mut id = format!("{group}:{artifact}:{kind}");
        if !classifier.is_empty() {
            id.push(':');
            id.push_str(classifier);
        }
        insert(&mut selected, id, field(node, "version")?)?;
        if let Some(children) = node.get("children") {
            pending.extend(children.as_array().ok_or("invalid Maven children")?);
        }
    }
    Ok(selected)
}

/// Inspect selected NuGet package identities from one exact project.assets.json
/// target key. This initial subset rejects project references and does not
/// select compile/runtime assets or certify package content.
pub fn nuget_selected(json: &str, target: &str) -> Result<Selection, &'static str> {
    let root: Value = serde_json::from_str(json).map_err(|_| "invalid NuGet JSON")?;
    if root.get("version").and_then(Value::as_u64) != Some(3) {
        return Err("unsupported NuGet assets version");
    }
    let packages = root
        .get("targets")
        .and_then(|v| v.get(target))
        .and_then(Value::as_object)
        .ok_or("missing exact NuGet target")?;
    if packages.len() > 50_000 {
        return Err("too many NuGet nodes");
    }
    let mut selected = BTreeMap::new();
    for (identity, value) in packages {
        if field(value, "type")? != "package" {
            return Err("unsupported NuGet non-package target entry");
        }
        let (id, version) = identity.split_once('/').ok_or("invalid NuGet identity")?;
        if !token(id) {
            return Err("invalid NuGet package id");
        }
        let normalized = id.to_ascii_lowercase();
        if selected.contains_key(&normalized) {
            return Err("duplicate NuGet package identity");
        }
        insert(&mut selected, normalized, version)?;
    }
    Ok(selected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maven_reads_transitive_and_classifier_identity() {
        let input = r#"{"children":[{"groupId":"org.example","artifactId":"a","type":"jar","version":"1.0","children":[{"groupId":"org.example","artifactId":"b","type":"jar","classifier":"tests","version":"2.0"}]}]}"#;
        let selected = maven_selected(input).unwrap();
        assert_eq!(selected.len(), 2);
        assert_eq!(
            selected.get("org.example:b:jar:tests").map(String::as_str),
            Some("2.0")
        );
    }

    #[test]
    fn maven_rejects_conflicting_selection() {
        let input = r#"{"children":[{"groupId":"org.example","artifactId":"a","type":"jar","version":"1.0"},{"groupId":"org.example","artifactId":"a","type":"jar","version":"2.0"}]}"#;
        assert!(maven_selected(input).is_err());
    }

    #[test]
    fn nuget_requires_exact_target_and_normalizes_id() {
        let input = r#"{"version":3,"targets":{"net10.0/linux-x64":{"Example.Lib/1.2.3":{"type":"package"}},"net10.0/win-x64":{"Other.Lib/2.0.0":{"type":"package"}}}}"#;
        let selected = nuget_selected(input, "net10.0/linux-x64").unwrap();
        assert_eq!(
            selected,
            BTreeMap::from([("example.lib".into(), "1.2.3".into())])
        );
        assert!(nuget_selected(input, "net10.0").is_err());
    }

    #[test]
    fn nuget_rejects_duplicate_and_project_reference() {
        let duplicate = r#"{"version":3,"targets":{"net10.0":{"Example.Lib/1.2.3":{"type":"package"},"example.lib/1.2.3":{"type":"package"}}}}"#;
        assert!(nuget_selected(duplicate, "net10.0").is_err());
        let project = r#"{"version":3,"targets":{"net10.0":{"Example/1.0.0":{"type":"project"}}}}"#;
        assert!(nuget_selected(project, "net10.0").is_err());
    }
}

/// Compare native resolver output with the complete locked selected identities.
/// This is intentionally an exact set comparison, not a new version resolver.
/// It must be followed by graph-edge, origin, artifact and asset verification.
pub fn verify_locked_selection(
    locked: &BTreeMap<String, String>,
    selected: &BTreeMap<String, String>,
) -> Result<(), &'static str> {
    if locked.len() > 50_000 || selected.len() > 50_000 {
        return Err("too many selected identities");
    }
    for (id, version) in locked {
        match selected.get(id) {
            None => return Err("locked package missing from resolver selection"),
            Some(actual) if actual != version => return Err("resolved version drift"),
            Some(_) => {}
        }
    }
    if selected.len() != locked.len() {
        return Err("unexpected package in resolver selection");
    }
    Ok(())
}

#[cfg(test)]
mod frozen_selection_tests {
    use super::*;

    #[test]
    fn frozen_selection_rejects_missing_extra_and_changed_versions() {
        let locked = BTreeMap::from([
            ("example.a".into(), "1.0.0".into()),
            ("example.b".into(), "2.0.0".into()),
        ]);
        assert!(verify_locked_selection(&locked, &locked).is_ok());
        let mut selected = locked.clone();
        selected.remove("example.b");
        assert!(verify_locked_selection(&locked, &selected).is_err());
        selected.insert("example.b".into(), "2.0.1".into());
        assert!(verify_locked_selection(&locked, &selected).is_err());
        selected = locked.clone();
        selected.insert("example.c".into(), "1.0.0".into());
        assert!(verify_locked_selection(&locked, &selected).is_err());
    }

    // Exhaust the three-package, two-version selection domain. The independent
    // oracle compares each coordinate's presence/version, not map cardinality.
    #[test]
    fn frozen_selection_exhaustive_small_domain() {
        const IDS: [&str; 3] = ["example.a", "example.b", "example.c"];
        const VERSIONS: [&str; 3] = ["", "1.0.0", "2.0.0"];
        fn selection(mut code: usize) -> (BTreeMap<String, String>, [usize; 3]) {
            let mut map = BTreeMap::new();
            let mut digits = [0; 3];
            for (index, id) in IDS.iter().enumerate() {
                let digit = code % 3;
                code /= 3;
                digits[index] = digit;
                if digit != 0 {
                    map.insert((*id).into(), VERSIONS[digit].into());
                }
            }
            (map, digits)
        }
        let mut accepted = 0;
        let mut denied = 0;
        for locked_code in 0..27 {
            let (locked, expected) = selection(locked_code);
            for selected_code in 0..27 {
                let (selected, actual) = selection(selected_code);
                let admitted = verify_locked_selection(&locked, &selected).is_ok();
                assert_eq!(admitted, expected == actual);
                if admitted {
                    accepted += 1;
                } else {
                    denied += 1;
                }
            }
        }
        assert_eq!((accepted, denied), (27, 702));
    }

    #[test]
    fn rejects_non_string_maven_classifier() {
        let input = r#"{"children":[{"groupId":"org.example","artifactId":"a","type":"jar","classifier":123,"version":"1.0"}]}"#;
        assert!(maven_selected(input).is_err());
    }

    #[test]
    fn frozen_nuget_selection_is_target_specific() {
        let input = r#"{"version":3,"targets":{"net10.0/linux-x64":{"Example.A/1.0.0":{"type":"package"}},"net10.0/win-x64":{"Example.A/2.0.0":{"type":"package"}}}}"#;
        let locked = nuget_selected(input, "net10.0/linux-x64").unwrap();
        let windows = nuget_selected(input, "net10.0/win-x64").unwrap();
        assert!(verify_locked_selection(&locked, &windows).is_err());
    }
}
