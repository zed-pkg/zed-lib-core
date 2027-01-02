import assert from "node:assert/strict";
import { test } from "node:test";

import { checkLock } from "../check-merge-contract.ts";
import { problemsOf } from "../generated-contract/schemas.ts";
import { negatives, sampleFor } from "../seed-contract-fixtures.ts";

const LOCKED = {
  sha256: "a".repeat(64),
  size: 1,
  format: "tar.gz",
  vcs_tag: "v1",
  vcs_commit: "b".repeat(40),
  source: "https://registry.zpkg.net",
};

test("a lock has to name exact archives and commits", () => {
  checkLock({ package: [LOCKED] });
  assert.throws(() => checkLock({ version: 1 }), /version-only or empty/);
  const wrong: [Record<string, unknown>, RegExp][] = [
    [{ sha256: "A".repeat(64) }, /invalid SHA-256/],
    [{ sha256: "0".repeat(64) }, /all-zero/],
    [{ size: 0 }, /artifact size/],
    [{ format: "directory" }, /artifact format/],
    [{ vcs_commit: "main" }, /VCS commit/],
    [{ source: "" }, /empty immutable provenance/],
  ];
  for (const [change, expected] of wrong) assert.throws(() => checkLock({ package: [{ ...LOCKED, ...change }] }), expected);
  const { vcs_tag: _, ...untagged } = LOCKED;
  assert.throws(() => checkLock({ package: [untagged] }), /missing vcs_tag/);
});

test("a seeded value satisfies its schema, and each change to it does not", () => {
  const schema = {
    type: "object",
    additionalProperties: false,
    required: ["id", "kind"],
    properties: { id: { type: "integer", minimum: 3 }, kind: { enum: ["a", "b"] }, name: { type: ["null", "string"] } },
  };
  const valid = sampleFor(schema);
  assert.deepEqual(valid, { id: 3, kind: "a" });
  assert.deepEqual(problemsOf(valid, schema), []);
  const changed = negatives(schema, valid);
  assert.deepEqual(changed.map(([name]) => name), ["missing-required-id", "missing-required-kind", "wrong-type-id", "unknown-field"]);
  for (const [name, instance] of changed) assert.notDeepEqual(problemsOf(instance, schema), [], name);
});
