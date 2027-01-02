/** Files, git and the write bit, for the checks of `generated/` trees. Needs no packages, so that git hooks can use it. */

import { spawnSync } from "node:child_process";
import { chmodSync, lstatSync, readdirSync, readFileSync, statSync } from "node:fs";
import { basename, join, relative } from "node:path";

export type Level = "note" | "warning" | "error";
export type Finding = Readonly<{ level: Level; message: string }>;
export const note = (message: string): Finding => ({ level: "note", message });
export const warning = (message: string): Finding => ({ level: "warning", message });
export const error = (message: string): Finding => ({ level: "error", message });

const POLICIES = ["frozen", "writable", "ignored"] as const;
export type Policy = (typeof POLICIES)[number];
const POLICY = /<!--\s*generated-policy:\s*(frozen|writable|ignored)\s*-->/i;
const README_NAMES = ["README.md", "readme.md"];
const SKIPPED = new Set([
  ".git", "node_modules", "target", "vendor", "build", "dist", ".dart_tool", "__pycache__", "tmp", "_to_delete", ".staging",
]);

export const isSkipped = (name: string): boolean => SKIPPED.has(name);
export const isReadme = (path: string): boolean => README_NAMES.includes(basename(path));
export const isFile = (path: string): boolean => statSync(path, { throwIfNoEntry: false })?.isFile() ?? false;
export const isDirectory = (path: string): boolean => statSync(path, { throwIfNoEntry: false })?.isDirectory() ?? false;
const isSymlink = (path: string): boolean => lstatSync(path).isSymbolicLink();

/** `directory` and every directory below it, without hidden ones, build output and links. */
export function directoriesIn(directory: string): string[] {
  const below = readdirSync(directory, { withFileTypes: true })
    .filter((entry) => entry.isDirectory() && !isSkipped(entry.name) && !entry.name.startsWith("."))
    .map((entry) => join(directory, entry.name))
    .sort();
  return [directory, ...below.flatMap(directoriesIn)];
}

export const findGeneratedDirs = (root: string): string[] => directoriesIn(root).filter((path) => basename(path) === "generated");

export const generatedFiles = (generatedDir: string): string[] =>
  directoriesIn(generatedDir).flatMap((directory) =>
    readdirSync(directory)
      .sort()
      .map((name) => join(directory, name))
      .filter(isFile),
  );

/** What a policy is about: the output, not its README and not links. */
export const outputFiles = (generatedDir: string): string[] => generatedFiles(generatedDir).filter((path) => !isReadme(path) && !isSymlink(path));

export function readPolicy(generatedDir: string): Policy | null {
  for (const readme of README_NAMES.map((name) => join(generatedDir, name)).filter(isFile)) {
    const found = POLICY.exec(readFileSync(readme, "utf8"))?.[1]?.toLowerCase();
    const policy = POLICIES.find((one) => one === found);
    if (policy) return policy;
  }
  return null;
}

/** Somebody may write to it. */
export const isWritable = (path: string): boolean => (statSync(path).mode & 0o222) !== 0;
export const thaw = (path: string): void => chmodSync(path, statSync(path).mode | 0o200);

/** Take the write bit from the output, and return how many files that were. */
export function freezeTree(generatedDir: string): number {
  const files = outputFiles(generatedDir);
  for (const path of files) chmodSync(path, statSync(path).mode & ~0o222);
  return files.length;
}

function git(root: string, ...args: string[]): { ok: boolean; out: string } {
  const { status, stdout } = spawnSync("git", args, { cwd: root, encoding: "utf8", timeout: 30_000 });
  return { ok: status === 0, out: stdout ?? "" };
}

export function inGitRepo(root: string): boolean {
  const { ok, out } = git(root, "rev-parse", "--is-inside-work-tree");
  return ok && out.trim() === "true";
}

export function trackedFiles(root: string, path: string): string[] {
  const { ok, out } = git(root, "ls-files", "--", relative(root, path));
  return ok ? out.split("\n").filter((line) => line.trim() !== "") : [];
}

/**
 * Whether git ignores the generated *files*, or null when there are none.
 *
 * Not whether it ignores the directory. Git cannot include a file again whose
 * directory is excluded, so the only way to ignore the output and still commit
 * the README is
 *
 *     /generated/*
 *     !/generated/README.md
 *
 * and that leaves the directory itself as not ignored.
 */
export function contentIgnored(root: string, generatedDir: string): boolean | null {
  const samples = outputFiles(generatedDir).slice(0, 25);
  if (samples.length === 0) return null;
  return samples.every((path) => git(root, "check-ignore", "-q", relative(root, path)).ok);
}

