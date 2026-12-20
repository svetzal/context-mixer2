/**
 * The version an installed copy declares about itself. Twin of
 * `cmx-core/src/declared_version.rs`; the `declared-version` and
 * `version-guard` conformance fixtures pin it.
 */

import { compare, parse, type SemVer } from "semver";
import {
  frontmatterLines,
  nestedLines,
  preservedFrontmatter,
  scalar,
  splitMarkdown,
} from "./agent.ts";
import type { Filesystem } from "./gateway.ts";

/**
 * Read `metadata.version`, or else a top-level `version`, from the frontmatter
 * of a `SKILL.md`, a Markdown agent, or a generated Codex agent.
 */
export const declaredVersion = (document: string): string | undefined => {
  const inner = splitMarkdown(document).frontmatter ?? preservedFrontmatter(document);
  if (inner === undefined) return undefined;
  const lines = frontmatterLines(inner);
  return scalar(nestedLines(lines, "metadata"), "version") || scalar(lines, "version") || undefined;
};

/** `declaredVersion` of a file, or `null` when it cannot be read or declares none. */
export const readDeclaredVersion = async (
  installedFile: string,
  fs: Filesystem,
): Promise<string | null> => {
  try {
    const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
    return declaredVersion(decoder.decode(await fs.read(installedFile))) ?? null;
  } catch {
    return null;
  }
};

/** `parse` also accepts a `v` prefix and surrounding space, which are not semver. */
const parseStrict = (version: string): SemVer | null =>
  /^\d\S*$/u.test(version) ? parse(version) : null;

/**
 * Whether `declared` is newer than `bundled` and than `locked`, by semver
 * precedence. A `locked` version that is not semver counts as older.
 */
export const isNewest = (declared: string, locked: string | null, bundled: string): boolean => {
  const declaredSemver = parseStrict(declared);
  const bundledSemver = parseStrict(bundled);
  if (declaredSemver === null || bundledSemver === null) return false;
  const lockedSemver = locked === null ? null : parseStrict(locked);
  return (
    compare(declaredSemver, bundledSemver) > 0 &&
    (lockedSemver === null || compare(declaredSemver, lockedSemver) > 0)
  );
};
