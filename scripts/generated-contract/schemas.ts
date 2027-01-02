/** JSON Schema at runtime: fixtures, `.cli-flags.toml` and route maps against the schemas of the repository. */

import { readdirSync, readFileSync, realpathSync } from "node:fs";
import { basename, dirname, extname, join, relative } from "node:path";

import { Ajv2020 } from "ajv/dist/2020.js";
import { parse } from "smol-toml";

import {
  directoriesIn, error, type Finding, findGeneratedDirs, generatedFiles, isDirectory, isFile, isSkipped, note, readPolicy, warning,
} from "./files.ts";

export type Table = Record<string, unknown>;
type Schema = Readonly<{ path: string; doc: Table }>;
const SCHEMA_DIR_NAMES = ["schema", "schemas", "json-schema"];
const TYPES = ["object", "array", "string", "number", "integer", "boolean"];
const TS_FIELD = /^\s*(?:readonly\s+)?([A-Za-z_][A-Za-z0-9_]*)\??\s*:/gm;
const DART_FIELD = /^\s*final\s+[^=;]+?\s+([A-Za-z_][A-Za-z0-9_]*)\s*;/gm;
const FLAGS_OUTPUT = ["env.dart", "cli-interfaces.ts", "cli_config.rs"];

export const isTable = (value: unknown): value is Table => typeof value === "object" && value !== null && !Array.isArray(value);

/** Undefined when it cannot be read as JSON. */
export function loadJson(path: string): unknown {
  try {
    return JSON.parse(readFileSync(path, "utf8"));
  } catch {
    return undefined;
  }
}

const looksLikeSchema = (doc: unknown): doc is Table =>
  isTable(doc) && (["$schema", "$id", "properties", "$defs"].some((key) => key in doc) || TYPES.includes(String(doc.type)));

function jsonFilesBelow(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = join(directory, entry.name);
    if (entry.isDirectory()) return isSkipped(entry.name) ? [] : jsonFilesBelow(path);
    return entry.name.endsWith(".json") && isFile(path) ? [path] : [];
  });
}

/** The JSON Schemas of the repository, each once. */
export function findSchemas(root: string): Schema[] {
  const paths = directoriesIn(root).flatMap((directory) => {
    const own = SCHEMA_DIR_NAMES.includes(basename(directory));
    if (!own && basename(directory) !== "generated") return [];
    return jsonFilesBelow(directory).filter((path) => own || basename(path).toLowerCase().includes("schema"));
  });
  const unique = new Map(paths.toReversed().map((path) => [realpathSync(path), path]));
  return [...unique.values()].sort().flatMap((path) => {
    const doc = loadJson(path);
    return looksLikeSchema(doc) ? [{ path, doc }] : [];
  });
}

/** Why `instance` does not satisfy the schema. Every schema counts as Draft 2020-12, and formats are not checked. */
export function problemsOf(instance: unknown, { $schema: _, ...schema }: Table): string[] {
  const ajv = new Ajv2020({ strict: false, allErrors: true, validateFormats: false, logger: false });
  try {
    const validate = ajv.compile(schema);
    if (validate(instance)) return [];
    return (validate.errors ?? []).map(({ instancePath, message, params }) => `${instancePath || "/"}: ${message} ${JSON.stringify(params)}`);
  } catch (reason) {
    return [`schema rejected by validator: ${reason instanceof Error ? reason.message : String(reason)}`];
  }
}

const jsonFiles = (directory: string): string[] =>
  isDirectory(directory)
    ? readdirSync(directory)
        .filter((name) => name.endsWith(".json"))
        .sort()
        .map((name) => join(directory, name))
        .filter(isFile)
    : [];

/** The name of a schema or fixture up to what says which kind of file it is. */
export const stemOf = (path: string): string => basename(path).replace(/(\.schema)?\.json$/, "");

/** The examples inside a schema, and those in `examples/` beside it. */
function checkExamples(root: string, { path, doc }: Schema): Finding[][] {
  const rel = relative(root, path);
  const embedded = Array.isArray(doc.examples) ? doc.examples : [];
  return [
    ...embedded.map((example) => problemsOf(example, doc).slice(0, 1).map((why) => error(`${rel}: embedded example failed runtime schema check: ${why}`))),
    ...jsonFiles(join(dirname(path), "examples")).map((fixture) => {
      const instance = loadJson(fixture);
      if (instance === undefined) return [error(`${relative(root, fixture)}: invalid JSON fixture`)];
      return problemsOf(instance, doc).slice(0, 1).map((why) => error(`${relative(root, fixture)}: failed ${rel}: ${why}`));
    }),
  ];
}

/**
 * Fixtures belong to a schema by name: `flag.json` and `flag.missing-id.json`
 * are both for the schema `flag`. With only one schema, every fixture is for it.
 */
function checkFixtures(root: string, schemas: readonly Schema[]): { checked: number; findings: Finding[] } {
  const byStem = new Map(schemas.toReversed().map((schema) => [stemOf(schema.path), schema]));
  const only = byStem.size === 1 ? [...byStem.values()][0] : undefined;
  const fixtures = (["valid", "invalid"] as const).flatMap((kind) =>
    jsonFiles(join(root, "tests", "generated-contract", kind)).map((path) => ({
      kind,
      path,
      schema: byStem.get(basename(path).split(".")[0] ?? "") ?? only,
    })),
  );
  const unpaired = fixtures.filter(({ schema }) => !schema);
  const findings = fixtures.flatMap(({ kind, path, schema }): Finding[] => {
    if (!schema) return [];
    const [fixture, rel] = [relative(root, path), relative(root, schema.path)];
    const instance = loadJson(path);
    if (instance === undefined) return kind === "valid" ? [error(`${fixture}: invalid JSON`)] : [];
    const [why] = problemsOf(instance, schema.doc);
    if (kind === "valid") return why ? [error(`${fixture} must satisfy ${rel}: ${why}`)] : [];
    return why ? [] : [error(`${fixture} must be rejected by ${rel}`)];
  });
  const first = unpaired[0];
  return {
    checked: fixtures.length - unpaired.length,
    findings: first
      ? [
          ...findings,
          warning(
            `${unpaired.length} fixture(s) match no schema by name (e.g. ${relative(root, first.path)}); name a fixture <schema-stem>[.case].json`,
          ),
        ]
      : findings,
  };
}

export function checkSchemas(root: string): Finding[] {
  const schemas = findSchemas(root);
  if (schemas.length === 0) return [note("no JSON Schema documents found to runtime-check")];
  const examples = schemas.flatMap((schema) => checkExamples(root, schema));
  const fixtures = checkFixtures(root, schemas);
  return [...examples.flat(), ...fixtures.findings, note(`runtime JSON Schema checks exercised ${examples.length + fixtures.checked} instance(s)`)];
}

/** Every flag with an `env`, of the program and of its commands, by that name. */
function flagsByEnv(table: Table): Map<string, Table> {
  const own = Object.values(isTable(table.flags) ? table.flags : {})
    .filter(isTable)
    .flatMap((flag): [string, Table][] => (typeof flag.env === "string" ? [[flag.env, flag]] : []));
  const below = Object.values(isTable(table.commands) ? table.commands : {})
    .filter(isTable)
    .flatMap((command) => [...flagsByEnv(command)]);
  return new Map([...own, ...below]);
}

/** The default of a flag as its declared type, or as it is when that does not work. */
export function defaultOf(flag: Table): unknown {
  const value = flag.default;
  const number = (convert: (value: number) => number): unknown => {
    const converted = typeof value === "string" && value.trim() === "" ? Number.NaN : convert(Number(value));
    return Number.isNaN(converted) ? value : converted;
  };
  switch (String(flag.type ?? "string").toLowerCase()) {
    case "bool":
    case "boolean":
      return typeof value === "boolean" ? value : ["1", "true", "yes", "on"].includes(String(value).toLowerCase());
    case "integer":
    case "int":
      return number(Math.trunc);
    case "double":
    case "float":
    case "number":
      return number((one) => one);
    case "json":
    case "array":
    case "map":
    case "object":
      try {
        return typeof value === "string" ? JSON.parse(value) : value;
      } catch {
        return value;
      }
    default:
      return value;
  }
}

const without = (names: Iterable<string>, taken: ReadonlySet<string>): string[] => [...names].filter((name) => !taken.has(name)).sort();
const list = (names: readonly string[]): string => names.slice(0, 12).join(", ");

function checkFlagSchema(root: string, { path, doc }: Schema, envs: ReadonlySet<string>, defaults: Table): Finding[] {
  const rel = relative(root, path);
  const keys = new Set(Object.keys(isTable(doc.properties) ? doc.properties : {}));
  const [missing, extra] = [without(envs, keys), without(keys, envs)];
  const [why] = problemsOf(defaults, doc);
  const loose = doc.additionalProperties === false && problemsOf({ ...defaults, UNDECLARED_F2E_CONTRACT_PROBE: "no" }, doc).length === 0;
  return [
    ...(missing.length > 0 ? [error(`${rel}: JSON Schema missing env keys from .cli-flags.toml: ${list(missing)}`)] : []),
    ...(extra.length > 0 ? [warning(`${rel}: schema has keys not in .cli-flags.toml: ${list(extra)}`)] : []),
    ...(Object.keys(defaults).length === 0
      ? []
      : [
          why
            ? error(`${rel}: defaults from .cli-flags.toml failed runtime schema: ${why}`)
            : note(`${rel}: .cli-flags.toml defaults satisfy generated/declared schema`),
          ...(loose ? [error(`${rel}: additionalProperties=false did not reject undeclared key`)] : []),
        ]),
  ];
}

const fieldsIn = (path: string): string[] => {
  const pattern = { ".ts": TS_FIELD, ".dart": DART_FIELD }[extname(path)];
  return pattern ? [...readFileSync(path, "utf8").matchAll(pattern)].flatMap(([, name]) => (name ? [name] : [])) : [];
};

function checkFlagTypes(root: string, generatedDir: string, envs: ReadonlySet<string>): Finding[] {
  const files = generatedFiles(generatedDir);
  const fields = new Set(files.flatMap(fieldsIn));
  const overlap = [...fields].filter((name) => envs.has(name));
  if (overlap.length === 0) return [];
  const rel = relative(root, generatedDir);
  const missing = without(envs, fields);
  // Only for what flags-2-env clearly wrote.
  const fromFlags = files.some((path) => FLAGS_OUTPUT.includes(basename(path)) || readFileSync(path, "utf8").toLowerCase().includes("flags2env"));
  return fromFlags && missing.length > 0
    ? [error(`${rel}: generated types missing env keys: ${list(missing)}`)]
    : [note(`${rel}: generated types overlap .cli-flags.toml on ${overlap.length} env key(s)`)];
}

function parsed(path: string): Table | null {
  try {
    return parse(readFileSync(path, "utf8"));
  } catch {
    return null;
  }
}

export function checkCliFlags(root: string): Finding[] {
  const path = join(root, ".cli-flags.toml");
  if (!isFile(path)) return [];
  const table = parsed(path);
  if (!table) return [warning(".cli-flags.toml is not valid TOML")];
  const flags = flagsByEnv(table);
  if (flags.size === 0) return [note(".cli-flags.toml has no flag env destinations")];
  const envs = new Set(flags.keys());
  const defaults = Object.fromEntries([...flags].filter(([, flag]) => "default" in flag).map(([env, flag]) => [env, defaultOf(flag)]));
  return [
    ...findSchemas(root)
      .filter(({ doc }) => isTable(doc.properties) && Object.keys(doc.properties).some((key) => envs.has(key)))
      .flatMap((schema) => checkFlagSchema(root, schema, envs, defaults)),
    ...findGeneratedDirs(root)
      .filter((generatedDir) => readPolicy(generatedDir) !== "writable")
      .flatMap((generatedDir) => checkFlagTypes(root, generatedDir, envs)),
  ];
}

export function checkRouteMaps(root: string): Finding[] {
  const schema = loadJson(join(root, "json-schema", "route-map.schema.json"));
  return [root, join(root, "examples")]
    .flatMap(jsonFiles)
    .filter((path) => path.endsWith(".route-map.json"))
    .flatMap((path): Finding[] => {
      const rel = relative(root, path);
      const map = loadJson(path);
      if (!isTable(map)) return [error(`${rel}: route map is not a JSON object`)];
      if (!isTable(schema)) return [];
      const [why] = problemsOf(map, schema);
      return [why ? error(`${rel} failed route-map schema at runtime: ${why}`) : note(`${rel} satisfies json-schema/route-map.schema.json`)];
    });
}
