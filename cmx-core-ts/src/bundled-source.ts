// The cmx source that stands for an artifact a tool bundles: its name, the lock entry
// that refers to it, and its registration (cmx-core/SPEC.md §8.2). Internal: not
// exported from index.ts.
import path from "node:path/posix";

import { loadConfig, managedPlatforms, mutateSources, resolveArtifactHome } from "./config.ts";
import type { Replacements } from "./replace.ts";
import type { InstallerContext } from "./skill-installer.ts";
import type { ArtifactKind, LockEntry } from "./types.ts";

/** A bundled agent or skill, at the version its tool installs. */
export interface BundledIdentity {
  kind: ArtifactKind;
  name: string;
  version: string;
}

export const bundledSourceName = (name: string): string => `bundled:${name}`;

/** Where the artifact is in its source, and so below the artifact home. */
const relativePath = (kind: ArtifactKind, name: string): string =>
  kind === "agent" ? `agents/${name}.md` : `skills/${name}`;

/** The lock entry of an installed copy of a bundled artifact. */
export const bundledLockEntry = (
  { kind, name, version }: BundledIdentity,
  checksums: { source: string; installed: string },
  installedAt: string,
): LockEntry => ({
  type: kind,
  version,
  installed_at: installedAt,
  source: { repo: bundledSourceName(name), path: relativePath(kind, name) },
  source_checksum: checksums.source,
  installed_checksum: checksums.installed,
});

/**
 * Write the home copy with `write` and point the source entry at it, when cmx manages
 * this machine now. Resolves to whether it did.
 *
 * The entry is always written, because the artifact home can have moved since the last
 * time.
 */
export const registerBundledSource = async (
  { kind, name }: BundledIdentity,
  registeredAt: string,
  copies: Replacements,
  context: InstallerContext,
  write: (staging: string) => Promise<void>,
): Promise<boolean> => {
  if ((await managedPlatforms(context.fs, context.paths)) === undefined) return false;
  const config = await loadConfig(context.fs, context.paths);
  const homeCopy = path.join(resolveArtifactHome(config, context.paths), relativePath(kind, name));
  await copies.replace(homeCopy, "keep", write);
  await mutateSources(context.fs, context.paths, (sources) => {
    sources.sources[bundledSourceName(name)] = {
      type: "local",
      path: homeCopy,
      last_updated: registeredAt,
    };
  });
  return true;
};
