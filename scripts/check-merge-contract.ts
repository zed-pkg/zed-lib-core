#!/usr/bin/env node
/** Checks what has to stay true after two histories became zed-lib-core: history, packages, schema ownership and routes. */

import { spawnSync } from "node:child_process";
import { existsSync, readFileSync, statSync } from "node:fs";
import { join } from "node:path";
import { isDeepStrictEqual } from "node:util";

import { parse } from "smol-toml";

import { isMain } from "./is-main.ts";

type Table = Record<string, unknown>;
const ROOT = join(import.meta.dirname, "..");
const MERGE = "f27f72cc65640407409d38953c8d30ee4c95f3a6";
const SEMANTIC_FOLD = "9fdc5fed96b707b99b3b02e6541060831c3d70fd";
const PARENTS = ["430aafe24b6c3ab1263f1351ab4941545f592f19", "a5dabf3685db94ffdf5ae30cb3b3e4cc1cce298f"];
const DEFS_REVISION = "a1fb823890d4a36dfab67c311f0d728d7b22c1c9";
const REGISTRY_BLOB = "c0869ca29c10e1c77bd9d9b8236fc61eac826ab9";
const GRAPH_BLOB = "86f1b1a0b3b0d8bee26cab98aa9bf67ece738de2";
const VISIBILITY_BLOB = "8612f037dce7de6d7db66ee96db7996b33b32ea9";
const PACKAGE = "zed-pkg/zed-lib-core";
const ORM_PACKAGE = "zed-pkg/zed-orm-core";
const SCHEMA_PACKAGE = "zed-pkg/zed-schema";
const SCHEMA_AUTHORITY = "zed-pkg/zed-lib-core:src/rust-orm/sql";
const ORM_MANIFEST = "src/rust-orm/.zpkg.toml";
const SCHEMA_MANIFEST = "src/rust-orm/sql/.zpkg.toml";
const SHARED_MIGRATIONS = "pg-defs/schema/orgs/zed-pkg/migrations/";
const GRAPH_FILE = "2026-08-11-dependency-graph-artifacts.sql";
const VISIBILITY_FILE = "2026-08-11-public-visibility-is-permanent.sql";
const TABLES = [
  "zed_users", "zed_orgs", "zed_projects", "zed_packages", "zed_package_versions", "zed_dependency_graph_artifacts", "zed_dependency_graph_edges",
  "zed_package_licenses", "zed_entity_embeddings", "zed_package_uploads", "zed_package_downloads", "zed_api_tokens", "zed_audit_log",
];

class ContractError extends Error {}

function must(condition: unknown, message: string): asserts condition {
  if (!condition) throw new ContractError(message);
}

const isTable = (value: unknown): value is Table => typeof value === "object" && value !== null && !Array.isArray(value);
const table = (value: unknown): Table => (isTable(value) ? value : {});
const show = (value: unknown): string => JSON.stringify(value) ?? "nothing";
/** Regardless of the order of keys, and of how the parser makes its objects. */
const same = (value: unknown, expected: unknown): boolean => isDeepStrictEqual(structuredClone(value), expected);

const read = (path: string): string => readFileSync(join(ROOT, path), "utf8");
const isFile = (path: string): boolean => statSync(join(ROOT, path), { throwIfNoEntry: false })?.isFile() ?? false;
const isDirectory = (path: string): boolean => statSync(join(ROOT, path), { throwIfNoEntry: false })?.isDirectory() ?? false;
const readToml = (path: string): Table => parse(read(path));

function readJson(path: string): Table {
  const value: unknown = JSON.parse(read(path));
  must(isTable(value), `${path} must contain an object`);
  return value;
}

const git = (...args: string[]): { ok: boolean; out: string } => {
  const { status, stdout } = spawnSync("git", ["-C", ROOT, ...args], { encoding: "utf8" });
  return { ok: status === 0, out: (stdout ?? "").trim() };
};
const blobOf = (path: string): string => git("hash-object", path).out;
const identityOf = (manifest: Table): string => `${String(table(manifest.package).org)}/${String(table(manifest.package).name)}`;

function checkHistory(): void {
  for (const commit of [MERGE, SEMANTIC_FOLD, ...PARENTS]) must(git("cat-file", "-e", `${commit}^{commit}`).ok, `required history commit is missing: ${commit}`);
  const parents = git("show", "-s", "--format=%P", MERGE).out.split(" ");
  must(same(parents, PARENTS), `merge parents differ: ${show(parents)}`);
  must(git("merge-base", "--is-ancestor", MERGE, "HEAD").ok, "two-history merge is not an ancestor of HEAD");
  must(git("merge-base", "--is-ancestor", SEMANTIC_FOLD, "HEAD").ok, "semantic fold is not an ancestor of HEAD");
}

function checkTargets(manifest: Table): void {
  const targets = table(manifest.targets);
  // zed-lock is a package of its own below src/rust-lock, so it is not a target here.
  // The root target has this name in the manifest model of zed-interfaces. Older names, such as `whole`, no longer parse.
  const names = Object.keys(targets).sort();
  must(same(names, ["conformance", "dart", "repository", "rust", "typescript"]), `target set differs: ${show(names)}`);
  for (const [name, target] of Object.entries(targets)) {
    const { dir } = table(target);
    must(typeof dir === "string" && isDirectory(dir), `target ${name} directory is missing: ${show(dir)}`);
  }
}

function checkLockPackage(): void {
  const manifest = readToml("src/rust-lock/.zpkg.toml");
  must(Object.keys(table(manifest.targets)).length === 0, "folded zed-lock manifest must not declare nested targets");
  must(identityOf(manifest) === "zed-pkg/zed-lock", "folded zed-lock package identity differs");
  must(table(manifest.publish).tag_format === "lock/v{version}", "folded zed-lock release tag namespace differs");
}

function checkOrmPackages(version: unknown): void {
  const orm = readToml(ORM_MANIFEST);
  must(identityOf(orm) === ORM_PACKAGE, `unexpected ORM package identity: ${identityOf(orm)}`);
  must(table(orm.package).version === version, "ORM package version differs from the source release");
  must(same(orm.dependencies, { "zed-pkg/zed-interfaces": "^0.1.0" }), "ORM package dependency boundary differs");
  must(table(orm.install).adapter === "rust", "ORM package adapter must remain rust");
  must(table(orm.publish).smoke_test === 'sh "$ZED_PKG_TEST_TARGET/orm-package-smoke.sh"', "ORM package consumer smoke test differs");

  const schema = readToml(SCHEMA_MANIFEST);
  must(identityOf(schema) === SCHEMA_PACKAGE, `unexpected schema package identity: ${identityOf(schema)}`);
  must(table(schema.package).version === version, "schema package version differs from the source release");
  must(Object.keys(table(schema.dependencies)).length === 0, "schema package must not have runtime package dependencies");
  must(table(schema.install).adapter === "none", "schema package adapter must remain none");
  must(table(schema.publish).smoke_test === 'sh "$ZED_PKG_TEST_TARGET/schema-package-smoke.sh"', "schema package consumer smoke test differs");
}

const isText = (value: unknown): value is string => typeof value === "string" && value !== "";

/** Every package in a lock names the exact archive and commit that it stands for. */
export function checkLock(lock: Table): void {
  const packages = Array.isArray(lock.package) ? lock.package : [];
  must(packages.length > 0, "a committed lock cannot be version-only or empty");
  for (const item of packages.map(table)) {
    for (const field of ["sha256", "size", "format", "vcs_tag", "vcs_commit", "source"]) must(field in item, `lock entry is missing ${field}`);
    const { sha256, size, format, vcs_commit: commit } = item;
    must(isText(sha256) && /^[0-9a-f]{64}$/.test(sha256), "lock contains an invalid SHA-256");
    must(!/^0+$/.test(sha256), "lock contains an all-zero SHA-256");
    must(typeof size === "number" && Number.isInteger(size) && size > 0, "lock contains an invalid artifact size");
    must(["tar.gz", "tar.zst", "zip"].includes(String(format)), "lock contains an unsupported artifact format");
    must(isText(commit) && /^[0-9a-f]{40}$/.test(commit), "lock contains an invalid VCS commit");
    must(isText(item.vcs_tag) && isText(item.source), "lock contains empty immutable provenance");
  }
}

function checkPackages(): void {
  const manifest = readToml(".zpkg.toml");
  const { version } = table(manifest.package);
  must(identityOf(manifest) === PACKAGE && version === "0.1.0", `unexpected package identity: ${identityOf(manifest)}@${String(version)}`);
  checkTargets(manifest);
  checkLockPackage();
  checkOrmPackages(version);
  if (isFile(".zpkg.lock")) checkLock(readToml(".zpkg.lock"));
  must(!("oresoftware/k8s-libs-and-shared-defs" in table(manifest.dependencies)), "product package still depends on shared definitions");
}

function checkMigration(path: string, blob: string, what: string, required: readonly string[]): string {
  must(isFile(path), `package-owned ${what} migration is missing`);
  must(blobOf(path) === blob, `vendored ${what} migration blob differs: ${blobOf(path)}`);
  const text = read(path).toLowerCase();
  for (const fragment of required) must(text.includes(fragment), `${what} migration is missing ${fragment}`);
  return text;
}

function checkSchemaOwnership(): void {
  const expected = {
    mode: "historical-import-only",
    current_authority: SCHEMA_AUTHORITY,
    revision: DEFS_REVISION,
    registry_blob_sha: REGISTRY_BLOB,
    dependency_graph_revision: DEFS_REVISION,
    dependency_graph_migration: SHARED_MIGRATIONS + GRAPH_FILE,
    dependency_graph_migration_blob_sha: GRAPH_BLOB,
    vendored_dependency_graph_migration: `src/rust-orm/sql/${GRAPH_FILE}`,
    visibility_immutability_revision: DEFS_REVISION,
    visibility_immutability_migration: SHARED_MIGRATIONS + VISIBILITY_FILE,
    visibility_immutability_blob_sha: VISIBILITY_BLOB,
    vendored_visibility_immutability_migration: `src/rust-orm/sql/${VISIBILITY_FILE}`,
  };
  const lock = readJson("shared-defs.lock.json");
  for (const [field, value] of Object.entries(expected)) must(lock[field] === value, `shared-defs.lock.json: ${field} differs: ${show(lock[field])}`);

  const source = lock.vendored_copy;
  must(isText(source) && isFile(source), "package-owned registry SQL is missing");
  must(blobOf(source) === REGISTRY_BLOB, `package-owned registry SQL blob differs: ${blobOf(source)}`);
  const graph = checkMigration(expected.vendored_dependency_graph_migration, GRAPH_BLOB, "dependency-graph", [
    "create table if not exists zed_dependency_graph_artifacts", "create table if not exists zed_dependency_graph_edges",
    "zed_dependency_graph_artifacts_document_binding_chk", "zed_dependency_graph_artifacts_immutable", "zed_dependency_graph_edges_immutable",
    "must be inserted unsealed", "zd004", "zd005",
  ]);
  must(!graph.includes("public package % cannot become non-public"), "dependency-graph migration mixes visibility policy");
  const visibility = checkMigration(expected.vendored_visibility_immutability_migration, VISIBILITY_BLOB, "visibility", ["create or replace function", "zd003"]);
  for (const ddl of ["create trigger", "alter table", "create table"]) must(!visibility.includes(`\n${ddl}`), `visibility migration replays base DDL: ${ddl}`);

  const registry = read(source).toLowerCase();
  const missing = TABLES.filter((name) => !registry.includes(`create table if not exists ${name}`));
  must(missing.length === 0, `package-owned registry SQL is missing tables: ${missing.join(", ")}`);
  for (const fragment of ["zd001", "zd002", "zd003", "public package % cannot become non-public", "zed_packages_visibility_guard"]) {
    must(registry.includes(fragment), `registry policy is missing ${fragment}`);
  }
}

function checkRustSchema(): void {
  const schema = read("src/rust-orm/schema.rs");
  const expected = {
    SCHEMA_REPOSITORY: PACKAGE,
    SCHEMA_PACKAGE,
    SCHEMA_PACKAGE_MANIFEST: SCHEMA_MANIFEST,
    REGISTRY_DDL_PATH: "src/rust-orm/sql/registry.sql",
    REGISTRY_DDL_BLOB_SHA: REGISTRY_BLOB,
    DEPENDENCY_GRAPH_MIGRATION_IDENTITY_SUFFIX: DEFS_REVISION,
    DEPENDENCY_GRAPH_MIGRATION_PATH: `src/rust-orm/sql/${GRAPH_FILE}`,
    DEPENDENCY_GRAPH_MIGRATION_BLOB_SHA: GRAPH_BLOB,
    VISIBILITY_IMMUTABILITY_MIGRATION_IDENTITY_SUFFIX: DEFS_REVISION,
    VISIBILITY_IMMUTABILITY_MIGRATION_PATH: `src/rust-orm/sql/${VISIBILITY_FILE}`,
    VISIBILITY_IMMUTABILITY_MIGRATION_BLOB_SHA: VISIBILITY_BLOB,
  };
  for (const [name, value] of Object.entries(expected)) {
    const found = new RegExp(`pub const ${name}: &str =\\s*"([^"]+)";`).exec(schema)?.[1];
    must(found !== undefined, `Rust schema constant is missing or is not a string: ${name}`);
    must(found === value, `Rust schema constant ${name} differs from its locked migration`);
  }
  const migrations = read("src/rust-orm/migrations.rs");
  must(migrations.includes("registry@c8bdc06d74746acc6439f9527ebd02697fdf028b"), "historical base ledger identity changed");
  must(
    migrations.includes("Self::HistoricalBase,\n        Self::DependencyGraph,\n        Self::VisibilityImmutability"),
    "ordered migration ledger differs",
  );
  for (const file of [GRAPH_FILE, VISIBILITY_FILE]) must(migrations.includes(`include_str!("sql/${file}")`), `migration runner does not include sql/${file}`);
}

function checkRoutes(): void {
  const contract = readJson("contracts/api-routes.v1.json");
  must(contract.schemaVersion === 1, "route contract version differs");
  must(
    same(contract.prefixes, { internalApi: "/v1", edgeApi: "/api/v1", registry: "/api/v1/registry" }),
    `route prefixes differ: ${show(contract.prefixes)}`,
  );
  const { registry } = table(contract.routes);
  must(
    Array.isArray(registry) && registry.length > 0 && registry.every((route) => String(route).includes("/api/v1/registry/")),
    "every registry route must remain under /api/v1/registry",
  );
  const storage = table(contract.artifactStorage);
  must(storage.backend === "cloudflare-r2", "artifact backend must be Cloudflare R2");
  must(storage.keyTemplate === "zed/v1/packages/{org}/{package}/{version}/{sha256}.{extension}", "R2 key template differs");
  const download = {
    apiAuthorizes: true,
    ledgerBeforeRedirect: true,
    status: 307,
    presignedR2Url: true,
    apiProxiesArtifactBytes: false,
    webProxiesArtifactBytes: false,
  };
  must(same(storage.download, download), `download boundary differs: ${show(storage.download)}`);
  const pages = Array.isArray(contract.webPages) ? contract.webPages : [];
  const missing = ["/", "/search", "/packages", "/dashboard", "/publish", "/developers", "/settings"].filter((path) => !pages.includes(`GET ${path}`));
  must(missing.length === 0, `web page contract is incomplete: ${missing.join(", ")}`);
}

function checkSingleOrm(): void {
  for (const path of ["src/rust-orm-core", "src/zed-orm"]) must(!existsSync(join(ROOT, path)), `parallel ORM authority reappeared: ${path}`);
  const cargo = readToml("src/rust-orm/Cargo.toml");
  must(table(cargo.package).name === "zed-orm-core", "compatibility ORM crate identity changed");
  must("read-write" in table(cargo.features), "write surface is no longer feature-gated");
}

if (isMain(import.meta.filename)) {
  try {
    for (const check of [checkHistory, checkPackages, checkSchemaOwnership, checkRustSchema, checkRoutes, checkSingleOrm]) check();
    console.log(JSON.stringify({ package: PACKAGE, schemaPackage: SCHEMA_PACKAGE, schemaAuthority: SCHEMA_AUTHORITY, merge: MERGE, semanticFold: SEMANTIC_FOLD }));
  } catch (reason) {
    if (!(reason instanceof ContractError)) throw reason;
    console.error(`zed-lib-core merge contract: ${reason.message}`);
    process.exitCode = 1;
  }
}
