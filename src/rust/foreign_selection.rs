//! Read-only adapters for native resolver output. These inspect selected
//! package identities, not artifact bytes, and do not execute native tools.
//! A caller must still verify target, graph completeness, provenance and assets.

use std::collections::BTreeMap;

use serde_json::Value;

type Selection = BTreeMap<String, String>;

fn field<'a>(value: &'a Value, name: &str) -> Result<&'a str, &'static str> {
    value.get(name).and_then(Value::as_str).ok_or("missing string field")
}

fn token(value: &str) -> bool {
    !value.is_empty() && value.len() <= 256 && value != "." && value != ".."
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn exact_version(value: &str) -> bool {
    token(value) && value.bytes().next().is_some_and(|b| b.is_ascii_digit())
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
    let children = root.get("children").and_then(Value::as_array).ok_or("missing root children")?;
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
        let classifier = node.get("classifier").and_then(Value::as_str).unwrap_or("");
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
    let packages = root.get("targets").and_then(|v| v.get(target))
        .and_then(Value::as_object).ok_or("missing exact NuGet target")?;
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
        assert_eq!(selected.get("org.example:b:jar:tests").map(String::as_str), Some("2.0"));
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
        assert_eq!(selected, BTreeMap::from([("example.lib".into(), "1.2.3".into())]));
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
