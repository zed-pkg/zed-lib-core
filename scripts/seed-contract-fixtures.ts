#!/usr/bin/env node
/**
 * Writes first fixtures for the JSON Schemas of this repository: one valid, and
 * some that the schema has to refuse. Add real payloads afterwards, because
 * those find what an example made from the schema never will.
 *
 *     node scripts/seed-contract-fixtures.ts [--root DIR]            # only says what it would write
 *     node scripts/seed-contract-fixtures.ts [--root DIR] --write
 */

import { mkdirSync, writeFileSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { parseArgs } from "node:util";

import { findSchemas, isTable, problemsOf, stemOf, type Table } from "./generated-contract/schemas.ts";
import { isMain } from "./is-main.ts";

const numberOr = (value: unknown, otherwise: number): number => (typeof value === "number" ? value : otherwise);
const textList = (value: unknown): string[] => (Array.isArray(value) ? value.filter((one) => typeof one === "string") : []);
const isFilled = (value: unknown): value is unknown[] => Array.isArray(value) && value.length > 0;

/** The type of a schema, without `null` where there is another one. */
const typeOf = ({ type }: Table): unknown => (Array.isArray(type) ? (type.find((one) => one !== "null") ?? type[0]) : type);

/** A schema with the first branch of `key` merged into it. */
function withFirstBranch(schema: Table, key: string): Table {
  const { [key]: branches, ...own } = schema;
  const branch = isFilled(branches) && isTable(branches[0]) ? branches[0] : {};
  return {
    ...branch,
    ...own,
    ...(isTable(own.properties) && isTable(branch.properties) ? { properties: { ...own.properties, ...branch.properties } } : {}),
    ...(Array.isArray(own.required) ? { required: [...new Set([...textList(own.required), ...textList(branch.required)])] } : {}),
  };
}

function sampleText({ format, minLength }: Table): string {
  switch (format) {
    case "date-time":
      return "2026-01-01T00:00:00Z";
    case "uri":
      return "https://example.invalid/x";
    case "uuid":
      return "00000000-0000-4000-8000-000000000000";
    default:
      return "x".repeat(Math.max(1, numberOr(minLength, 1)));
  }
}

/** A small value for this schema. It may still be wrong, so check it. */
export function sampleFor(schema: Table, depth = 0): unknown {
  if (depth > 6) return null;
  if ("const" in schema) return schema.const;
  if (isFilled(schema.enum)) return schema.enum[0];
  if ("default" in schema) return schema.default;
  if (isFilled(schema.examples)) return schema.examples[0];
  const composed = ["allOf", "oneOf", "anyOf"].find((key) => isFilled(schema[key]));
  if (composed) return sampleFor(withFirstBranch(schema, composed), depth + 1);

  const type = typeOf(schema);
  if (type === "object" || "properties" in schema) {
    const properties = isTable(schema.properties) ? schema.properties : {};
    const names = Array.isArray(schema.required) ? textList(schema.required) : Object.keys(properties).slice(0, 3);
    return Object.fromEntries(names.map((name) => [name, sampleFor(isTable(properties[name]) ? properties[name] : {}, depth + 1)]));
  }
  switch (type) {
    case "array": {
      const items = isTable(schema.items) ? schema.items : {};
      return Array.from({ length: Math.min(2, Math.max(1, numberOr(schema.minItems, 1))) }, () => sampleFor(items, depth + 1));
    }
    case "integer":
      return Math.trunc(numberOr(schema.minimum, 1));
    case "number":
      return numberOr(schema.minimum, 1);
    case "boolean":
      return true;
    case "null":
      return null;
    default:
      return sampleText(schema);
  }
}

function wrongValues(name: string, schema: Table): [string, unknown][] {
  switch (Array.isArray(schema.type) ? schema.type[0] : schema.type) {
    case "string":
      return [[`wrong-type-${name}`, 12345], ...(numberOr(schema.minLength, 0) > 0 ? ([[`empty-${name}`, ""]] satisfies [string, unknown][]) : [])];
    case "integer":
    case "number":
      return [[`wrong-type-${name}`, "not-a-number"]];
    case "object":
      return [[`wrong-type-${name}`, []]];
    default:
      return [];
  }
}

/** Changes to a valid value that each break one rule, by a name for the rule. */
export function negatives(schema: Table, valid: unknown): [string, unknown][] {
  if (!isTable(valid)) return [];
  const properties = Object.entries(isTable(schema.properties) ? schema.properties : {});
  return [
    ...textList(schema.required)
      .filter((name) => name in valid)
      .map((name): [string, unknown] => [`missing-required-${name}`, Object.fromEntries(Object.entries(valid).filter(([key]) => key !== name))]),
    ...properties
      .slice(0, 3)
      .filter(([name]) => name in valid)
      .flatMap(([name, property]) => wrongValues(name, isTable(property) ? property : {}).map(([label, value]): [string, unknown] => [label, { ...valid, [name]: value }])),
    // What a newer sender does.
    ...(schema.additionalProperties === false ? ([["unknown-field", { ...valid, __unexpected_field__: "drift" }]] satisfies [string, unknown][]) : []),
  ];
}

function write(directory: string, name: string, value: unknown): void {
  mkdirSync(directory, { recursive: true });
  writeFileSync(join(directory, `${name}.json`), `${JSON.stringify(value, null, 2)}\n`);
}

if (isMain(import.meta.filename)) {
  const { values } = parseArgs({ options: { root: { type: "string", default: "." }, write: { type: "boolean", default: false } } });
  const root = resolve(values.root);
  const fixtures = join(root, "tests", "generated-contract");
  const schemas = findSchemas(root);
  if (schemas.length === 0) console.log("no JSON Schema documents found; nothing to seed");
  const counts = schemas.map(({ path, doc }) => {
    const valid = sampleFor(doc);
    if (problemsOf(valid, doc).length > 0) {
      console.log(`${relative(root, path)} -> SKIPPED (could not derive a valid instance)`);
      return 0;
    }
    const invalid = negatives(doc, valid).filter(([, instance]) => problemsOf(instance, doc).length > 0);
    console.log(`${relative(root, path)} -> 1 valid + ${invalid.length} invalid`);
    if (!values.write) return 0;
    write(join(fixtures, "valid"), stemOf(path), valid);
    for (const [label, instance] of invalid) write(join(fixtures, "invalid"), `${stemOf(path)}.${label}`, instance);
    return 1 + invalid.length;
  });
  if (values.write) console.log(`wrote ${counts.reduce((sum, count) => sum + count, 0)} fixture(s) under tests/generated-contract/`);
  else if (schemas.length > 0) console.log("(dry run -- pass --write to create these)");
}
