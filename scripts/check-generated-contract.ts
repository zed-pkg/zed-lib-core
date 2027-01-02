#!/usr/bin/env node
/**
 * Checks the `generated/` trees of this repository.
 *
 * 1. Each has a README with a policy, and git does what the policy says.
 * 2. Nobody may write to frozen files. Git does not keep the write bit, so
 *    `--freeze` takes it away again after a checkout.
 * 3. JSON Schema accepts the valid fixtures and refuses the invalid ones.
 * 4. Schemas and generated types agree with `.cli-flags.toml` and route maps,
 *    where there are any.
 *
 *     node scripts/check-generated-contract.ts [--root DIR] [--freeze] [--require-readonly] [--no-vcs-check] [--policy-only]
 *
 * `--policy-only` stops after 2, and needs no installed packages. The rest
 * needs `npm ci --prefix scripts`.
 */

import { join, resolve } from "node:path";
import { parseArgs } from "node:util";

import { type Finding, findGeneratedDirs, warning } from "./generated-contract/files.ts";
import { checkGeneratedDir, type PolicyOptions } from "./generated-contract/policy.ts";
import { isMain } from "./is-main.ts";

export async function runChecks(root: string, options: PolicyOptions & Readonly<{ policyOnly?: boolean }> = {}): Promise<Finding[]> {
  const trees = findGeneratedDirs(root);
  const policies = trees.length === 0 ? [warning("no generated/ directory found")] : trees.flatMap((tree) => checkGeneratedDir(root, tree, options));
  if (options.policyOnly) return policies;
  const { checkCliFlags, checkRouteMaps, checkSchemas } = await import("./generated-contract/schemas.ts");
  return [...policies, ...checkSchemas(root), ...checkCliFlags(root), ...checkRouteMaps(root)];
}

/** Prints what was found, and returns whether all is well. */
function report(findings: readonly Finding[]): boolean {
  for (const { level, message } of findings) (level === "note" ? console.log : console.error)(`${level}: ${message}`);
  const ok = findings.every(({ level }) => level !== "error");
  if (ok) console.log("generated-contract: ok");
  return ok;
}

if (isMain(import.meta.filename)) {
  const { values } = parseArgs({
    options: {
      root: { type: "string", default: join(import.meta.dirname, "..") },
      freeze: { type: "boolean", default: false },
      "require-readonly": { type: "boolean", default: false },
      "no-vcs-check": { type: "boolean", default: false },
      "policy-only": { type: "boolean", default: false },
    },
  });
  const findings = await runChecks(resolve(values.root), {
    freeze: values.freeze,
    requireReadonly: values["require-readonly"],
    checkVcs: !values["no-vcs-check"],
    policyOnly: values["policy-only"],
  });
  process.exitCode = report(findings) ? 0 : 1;
}
