/**
 * One `generated/` tree against the policy that its README declares. The README
 * must not claim something that git does not do.
 *
 * - `frozen`: committed, and not to be edited by hand. On disk nobody may write to it.
 * - `writable`: committed, and edited on purpose, such as a scaffold.
 * - `ignored`: made at build time and not in git, apart from the README. Also
 *   frozen on disk, so that an edit by hand is noticed.
 */

import { join, relative } from "node:path";

import {
  contentIgnored, error, type Finding, freezeTree, inGitRepo, isFile, isWritable, note, outputFiles, generatedFiles, type Policy, readPolicy,
  trackedFiles, warning,
} from "./files.ts";

export type PolicyOptions = Readonly<{ freeze?: boolean; requireReadonly?: boolean; checkVcs?: boolean }>;

function missingPolicy(root: string, generatedDir: string, checkVcs: boolean): Finding {
  const rel = relative(root, generatedDir);
  // Nobody has decided about this tree yet. That is no reason to fail a build.
  const undecided = checkVcs && inGitRepo(root) && trackedFiles(root, generatedDir).length === 0 && !contentIgnored(root, generatedDir);
  return undecided
    ? warning(
        `${rel}: unclassified generated tree -- no policy README, nothing tracked, no .gitignore rule. Decide whether it is ` +
          "frozen (commit it), ignored (gitignore it) or writable, then add the matching README.",
      )
    : error(
        `${rel}: missing policy README. Add one of \`<!-- generated-policy: frozen -->\`, ` +
          "`<!-- generated-policy: writable -->`, or `<!-- generated-policy: ignored -->`",
      );
}

function ignoredInGit(root: string, generatedDir: string): Finding[] {
  const rel = relative(root, generatedDir);
  const readme = join(generatedDir, "README.md");
  const tracked = trackedFiles(root, generatedDir).filter((path) => !path.trim().endsWith("README.md"));
  return [
    ...(contentIgnored(root, generatedDir) === false
      ? [
          error(
            `${rel}: declares policy=ignored but the generated files are not gitignored. Add to .gitignore:\n` +
              `        /${rel}/*\n        !/${rel}/README.md\n` +
              "    (ignore the contents, not the directory: git cannot re-include a file whose parent directory is excluded, so " +
              `\`/${rel}/\` would bury the README too.)`,
          ),
        ]
      : []),
    ...(isFile(readme) && trackedFiles(root, readme).length === 0
      ? [
          error(
            `${relative(root, readme)}: policy=ignored but the README is not tracked. Add \`!${relative(root, readme)}\` to .gitignore ` +
              "and commit it, otherwise the policy does not survive a clone.",
          ),
        ]
      : []),
    ...(tracked.length > 0
      ? [
          error(
            `${rel}: policy=ignored but ${tracked.length} generated file(s) are tracked (e.g. ${tracked[0]}). ` +
              "Either untrack them or change the policy to frozen.",
          ),
        ]
      : []),
  ];
}

function committedInGit(root: string, generatedDir: string, policy: Policy): Finding[] {
  const rel = relative(root, generatedDir);
  if (contentIgnored(root, generatedDir)) {
    return [
      error(
        `${rel}: policy=${policy} but the generated files are gitignored, so they are not in VCS at all. ` +
          "Use policy=ignored, or remove the .gitignore rule.",
      ),
    ];
  }
  return trackedFiles(root, generatedDir).length === 0 && generatedFiles(generatedDir).length > 0
    ? [
        error(
          `${rel}: policy=${policy} implies these files live in VCS, but none are tracked. Commit them, or switch to ` +
            "policy=ignored and gitignore the directory.",
        ),
      ]
    : [];
}

export function checkGeneratedDir(root: string, generatedDir: string, options: PolicyOptions = {}): Finding[] {
  const { freeze = false, requireReadonly = false, checkVcs = true } = options;
  const rel = relative(root, generatedDir);
  const policy = readPolicy(generatedDir);
  if (policy === null) return [missingPolicy(root, generatedDir, checkVcs)];

  const inGit =
    checkVcs && inGitRepo(root) ? (policy === "ignored" ? ignoredInGit(root, generatedDir) : committedInGit(root, generatedDir, policy)) : [];
  const found = [note(`${rel}: policy=${policy}`), ...inGit];
  if (policy === "writable") return freeze ? [...found, note(`${rel}: writable tree left unchanged`)] : found;

  const frozen = freeze ? [note(`${rel}: froze ${freezeTree(generatedDir)} file(s) (chmod a-w, README kept writable)`)] : [];
  const writable = requireReadonly
    ? outputFiles(generatedDir)
        .filter(isWritable)
        .map((path) =>
          error(`${relative(root, path)}: frozen generated file is writable; re-run with --freeze, or chmod a-w after regenerating`),
        )
    : [];
  return [...found, ...frozen, ...writable];
}
