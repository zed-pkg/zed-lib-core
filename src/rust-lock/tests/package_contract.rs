//! Fails when the Cargo and the Zed package of zed-lock, its tasks or its
//! provenance no longer agree.
//!
//! zed-lock is the `src/rust-lock` slice of zed-pkg/zed-lib-core: a member of
//! the workspace and a nested Zed package, published under `lock/v{version}`.

use std::{fs, path::Path};

use anyhow::{Context, Result, ensure};
use toml::{Table, Value};

const SOURCE_COMMIT: &str = "fd3b08eb1ac170518cb795e662318ae2714b1176";
const REPOSITORY: &str = "https://github.com/zed-pkg/zed-lib-core";
const FILES: [&str; 5] = [
    "Cargo.toml",
    ".zpkg.toml",
    "zed-env.toml",
    "PROVENANCE.md",
    "lib.rs",
];
const TASKS: [(&str, &str); 4] = [
    (
        "package-contract",
        "cargo test --locked --test package_contract",
    ),
    ("format", "cargo fmt --all --check"),
    ("lint", "cargo clippy --locked --all-targets -- -D warnings"),
    ("test", "cargo test --locked --all-targets"),
];

/// The text of every file that the contract is about.
struct Package {
    cargo: String,
    zpkg: String,
    tasks: String,
    provenance: String,
    source: String,
    /// `.zpkg.lock`, which is not there as long as nothing is needed.
    lock: Option<String>,
}

impl Package {
    fn current() -> Result<Self> {
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        let [cargo, zpkg, tasks, provenance, source] = FILES.map(|name| {
            fs::read_to_string(root.join(name))
                // A checkout on Windows may have other line ends.
                .map(|text| text.replace("\r\n", "\n"))
                .with_context(|| format!("missing required package file: {name}"))
        });
        Ok(Self {
            cargo: cargo?,
            zpkg: zpkg?,
            tasks: tasks?,
            provenance: provenance?,
            source: source?,
            lock: fs::read_to_string(root.join(".zpkg.lock")).ok(),
        })
    }
}

/// The value at a path such as `package.repository.url`.
fn at<'a>(table: &'a Table, path: &str) -> Option<&'a Value> {
    let (first, rest) = path
        .split_once('.')
        .map_or((path, None), |(first, rest)| (first, Some(rest)));
    let value = table.get(first)?;
    rest.map_or(Some(value), |rest| at(value.as_table()?, rest))
}

fn text<'a>(table: &'a Table, path: &str) -> Option<&'a str> {
    at(table, path)?.as_str()
}

fn keys(table: &Table, path: &str) -> Vec<String> {
    let mut names: Vec<String> = at(table, path)
        .and_then(Value::as_table)
        .map(|found| found.keys().cloned().collect())
        .unwrap_or_default();
    names.sort();
    names
}

fn manifest_problems(cargo: &Table, zpkg: &Table) -> Vec<String> {
    let expected = [
        ("Cargo", cargo, "package.name", "zed-lock"),
        ("Cargo", cargo, "package.version", "0.1.1"),
        ("Cargo", cargo, "package.license", "MIT"),
        // The first compiler that takes the let chains of the source.
        ("Cargo", cargo, "package.rust-version", "1.88"),
        ("Cargo", cargo, "package.repository", REPOSITORY),
        // The crate root is beside the manifest, as in every other slice.
        ("Cargo", cargo, "lib.name", "zed_lock"),
        ("Cargo", cargo, "lib.path", "lib.rs"),
        ("Zed", zpkg, "package.name", "zed-lock"),
        ("Zed", zpkg, "package.version", "0.1.1"),
        ("Zed", zpkg, "package.license", "MIT"),
        ("Zed", zpkg, "package.org", "zed-pkg"),
        ("Zed", zpkg, "package.language", "rust"),
        ("Zed", zpkg, "package.repository.vcs", "git"),
        ("Zed", zpkg, "package.repository.url", REPOSITORY),
        // So that its tags are not those of the repository or of the ORM.
        ("Zed", zpkg, "publish.tag_format", "lock/v{version}"),
        ("Zed", zpkg, "install.adapter", "rust"),
        (
            "Zed",
            zpkg,
            "scripts.test",
            "cargo test --locked --all-targets",
        ),
    ];
    let differing = expected
        .into_iter()
        .filter_map(|(manifest, table, path, value)| {
            let found = at(table, path);
            (found.and_then(Value::as_str) != Some(value))
                .then(|| format!("{manifest} {path} must be {value:?}, got {found:?}"))
        });
    let smoke_test = text(zpkg, "publish.smoke_test").unwrap_or_default();
    let more = [
        (
            !smoke_test.contains("cargo test --locked --manifest-path"),
            "Zed publish.smoke_test must run Cargo with --locked against the nested Cargo.toml",
        ),
        // Two places that publish one crate would be one too many.
        (
            zpkg.contains_key("targets"),
            "the nested Zed package must not declare targets",
        ),
        (
            keys(zpkg, "scripts") != ["test"],
            "Zed [scripts] must contain exactly the package-level 'test' hook",
        ),
    ];
    differing
        .chain(
            more.into_iter()
                .filter(|(wrong, _)| *wrong)
                .map(|(_, problem)| problem.to_owned()),
        )
        .collect()
}

fn task_problems(tasks: &Table) -> Vec<String> {
    let mut names = TASKS.map(|(name, _)| name);
    names.sort_unstable();
    let schema = (at(tasks, "schema").and_then(Value::as_integer) != Some(2))
        .then(|| "zed-env.toml must declare schema = 2".to_owned());
    let others = (keys(tasks, "tasks") != names)
        .then(|| format!("zed-env.toml tasks must be exactly {}", names.join(", ")));
    let runs = TASKS.into_iter().filter_map(|(name, command)| {
        let expected = Value::Array(vec![Value::from(command)]);
        (at(tasks, &format!("tasks.{name}.run")) != Some(&expected))
            .then(|| format!("zed-env.toml tasks.{name}.run must be [{command:?}]"))
    });
    schema.into_iter().chain(others).chain(runs).collect()
}

fn source_problems(package: &Package) -> Vec<String> {
    let commit = format!("source commit: `{SOURCE_COMMIT}`");
    let provenance = [
        "source repository: `zed-pkg/zed-cli`",
        commit.as_str(),
        "source path: `crates/zed-lock`",
        "folded into: `zed-pkg/zed-lib-core`",
        "fold path: `src/rust-lock`",
    ]
    .into_iter()
    .filter(|line| !package.provenance.contains(line))
    .map(|line| format!("PROVENANCE.md is missing {line:?}"));
    let production = package
        .source
        .split("\n#[cfg(test)]")
        .next()
        .unwrap_or_default();
    let placeholder = package
        .lock
        .as_deref()
        .is_some_and(|lock| lock.trim() == "version = 1");
    let more = [
        (
            placeholder,
            ".zpkg.lock is an empty placeholder; omit it until the package has Zed dependencies",
        ),
        (
            !production.contains("FileExt::lock_exclusive"),
            "the source no longer takes the lock of the kernel",
        ),
        (
            production.contains("thread::sleep"),
            "production source must not wait for the lock with thread::sleep",
        ),
    ];
    provenance
        .chain(
            more.into_iter()
                .filter(|(wrong, _)| *wrong)
                .map(|(_, problem)| problem.to_owned()),
        )
        .collect()
}

fn problems(package: &Package) -> Result<Vec<String>> {
    let cargo = package.cargo.parse().context("parse Cargo.toml")?;
    let zpkg = package.zpkg.parse().context("parse .zpkg.toml")?;
    let tasks = package.tasks.parse().context("parse zed-env.toml")?;
    Ok([
        manifest_problems(&cargo, &zpkg),
        task_problems(&tasks),
        source_problems(package),
    ]
    .concat())
}

/// `text` with `from` replaced, which has to be in it.
fn replaced(text: &str, from: &str, to: &str) -> Result<String> {
    ensure!(
        text.contains(from),
        "the package no longer contains {from:?}"
    );
    Ok(text.replace(from, to))
}

fn ensure_refused(package: &Package, expected: &str) -> Result<()> {
    let found = problems(package)?;
    ensure!(
        found.iter().any(|problem| problem.contains(expected)),
        "expected a problem with {expected:?}, got {found:?}"
    );
    Ok(())
}

#[test]
fn the_package_is_consistent() -> Result<()> {
    let found = problems(&Package::current()?)?;
    ensure!(found.is_empty(), "{}", found.join("\n"));
    Ok(())
}

#[test]
fn targets_of_its_own_are_refused() -> Result<()> {
    let package = Package::current()?;
    let zpkg = format!(
        "{}\n[targets.rust]\ndir = \".\"\nadapter = \"rust\"\n",
        package.zpkg
    );
    ensure_refused(&Package { zpkg, ..package }, "must not declare targets")
}

#[test]
fn tags_of_the_repository_are_refused() -> Result<()> {
    let package = Package::current()?;
    let zpkg = replaced(&package.zpkg, "\"lock/v{version}\"", "\"v{version}\"")?;
    ensure_refused(&Package { zpkg, ..package }, "lock/v{version}")
}

#[test]
fn another_package_script_is_refused() -> Result<()> {
    let package = Package::current()?;
    let zpkg = replaced(
        &package.zpkg,
        "[scripts]\n",
        "[scripts]\nlint = \"cargo clippy --all-targets\"\n",
    )?;
    ensure_refused(
        &Package { zpkg, ..package },
        "exactly the package-level 'test' hook",
    )
}

#[test]
fn cargo_without_locked_is_refused() -> Result<()> {
    let package = Package::current()?;
    let zpkg = replaced(&package.zpkg, "cargo test --locked", "cargo test")?;
    let package = Package { zpkg, ..package };
    ensure_refused(&package, "smoke_test must run Cargo with --locked")?;
    ensure_refused(&package, "scripts.test")
}

#[test]
fn another_schema_or_task_is_refused() -> Result<()> {
    let package = Package::current()?;
    let tasks = replaced(&package.tasks, "schema = 2", "schema = 1")?;
    let tasks = replaced(&tasks, "[tasks.lint]", "[tasks.clippy]")?;
    let package = Package { tasks, ..package };
    ensure_refused(&package, "schema = 2")?;
    ensure_refused(&package, "tasks must be exactly")?;
    ensure_refused(&package, "tasks.lint.run")
}

#[test]
fn an_empty_lock_is_refused() -> Result<()> {
    let package = Package::current()?;
    let lock = Some("version = 1\r\n".to_owned());
    ensure_refused(&Package { lock, ..package }, "empty placeholder")
}

#[test]
fn lost_provenance_is_refused() -> Result<()> {
    let package = Package::current()?;
    let provenance = replaced(&package.provenance, SOURCE_COMMIT, "unknown")?;
    ensure_refused(
        &Package {
            provenance,
            ..package
        },
        "PROVENANCE.md is missing",
    )
}

#[test]
fn waiting_by_sleeping_is_refused() -> Result<()> {
    let package = Package::current()?;
    let source = replaced(
        &package.source,
        "\n#[cfg(test)]",
        "\n// thread::sleep(Duration::from_millis(1));\n#[cfg(test)]",
    )?;
    ensure_refused(&Package { source, ..package }, "thread::sleep")
}
