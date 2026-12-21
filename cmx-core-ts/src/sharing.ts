import { checksumDir } from "./checksum.ts";
import { managedPlatforms } from "./config.ts";
import type { Filesystem } from "./gateway.ts";
import { loadLockFile } from "./lockfile.ts";
import type { ConfigPaths } from "./paths.ts";
import {
  PLATFORM_VALUES,
  type Platform,
  platformConfigDirs,
  platformInstallSubpath,
} from "./platform.ts";
import type { ArtifactKind, InstallScope, LockFile } from "./types.ts";

interface SharingContext {
  fs: Filesystem;
  paths: ConfigPaths;
}

/**
 * Every platform that installs `kind` at `scope` into the same directory as
 * `platform`, itself included, in platform order. Empty when `platform` does not
 * support `kind`.
 *
 * A copy in that directory is a copy for all of them, so any member's lock entry
 * speaks for it and removing it removes it for every member.
 */
export const sharing = (
  platform: Platform,
  kind: ArtifactKind,
  scope: InstallScope,
): Platform[] => {
  const dir = platformInstallSubpath(platform, kind, scope);
  return dir === null
    ? []
    : PLATFORM_VALUES.filter((other) => platformInstallSubpath(other, kind, scope) === dir);
};

/** `platforms`, then every platform that shares a directory with one of them, each once. */
export const withSharing = (
  platforms: readonly Platform[],
  kind: ArtifactKind,
  scope: InstallScope,
): Platform[] => [
  ...new Set([...platforms, ...platforms.flatMap((platform) => sharing(platform, kind, scope))]),
];

/**
 * The platforms there is a trace of on this machine, in platform order: managed
 * in `config.json`, holding a lock entry at either scope, or with a configuration
 * folder of their own.
 *
 * This is for naming platforms only. It never decides where a file goes or which
 * lock entry changes, so an unreadable file counts as no trace.
 */
export const seenPlatforms = async ({ fs, paths }: SharingContext): Promise<Platform[]> => {
  const managed = (await managedPlatforms(fs, paths).catch(() => undefined)) ?? [];
  const isSeen = async (platform: Platform): Promise<boolean> => {
    if (managed.includes(platform)) return true;
    for (const dir of platformConfigDirs(platform)) {
      if (await fs.isDirectory(`${paths.homeDir}/${dir}`)) return true;
    }
    for (const scope of ["global", "local"] as const) {
      const lock = await loadLockFile(scope, fs, paths.withPlatform(platform)).catch(
        () => undefined,
      );
      if (lock !== undefined && Object.keys(lock.packages).length > 0) return true;
    }
    return false;
  };
  const seen = await Promise.all(PLATFORM_VALUES.map(isSeen));
  return PLATFORM_VALUES.filter((_, index) => seen[index]);
};

/**
 * The active platform's lock file at `scope`, completed with the skills that the
 * platforms sharing its directory record there.
 *
 * The active platform's own entry comes first, then the others in platform order.
 * An entry that matches the copy on disk replaces one that does not.
 */
export const loadGroupLock = async (
  scope: InstallScope,
  { fs, paths }: SharingContext,
): Promise<LockFile> => {
  const own = await loadLockFile(scope, fs, paths);
  const group: LockFile = { ...own, packages: { ...own.packages } };
  const onDisk = async (name: string): Promise<string | undefined> => {
    const dir = paths.installedArtifactPath("skill", name, scope);
    return dir !== null && (await fs.exists(dir)) ? checksumDir(dir, fs) : undefined;
  };

  for (const mate of withSharing([paths.platform], "skill", scope).slice(1)) {
    const lock = await loadLockFile(scope, fs, paths.withPlatform(mate));
    for (const [name, entry] of Object.entries(lock.packages)) {
      if (entry.type !== "skill") continue;
      const current = group.packages[name];
      if (current !== undefined) {
        if (current.type !== "skill" || current.installed_checksum === entry.installed_checksum) {
          continue;
        }
        const actual = await onDisk(name);
        if (actual !== entry.installed_checksum) continue;
      }
      group.packages[name] = entry;
    }
  }
  return group;
};

/**
 * The platforms sharing `platform`'s directory whose own lock file has an entry
 * for `kind` `name` at `scope`, in platform order.
 */
export const holders = async (
  platform: Platform,
  kind: ArtifactKind,
  name: string,
  scope: InstallScope,
  { fs, paths }: SharingContext,
): Promise<Platform[]> => {
  const found: Platform[] = [];
  for (const member of sharing(platform, kind, scope)) {
    const lock = await loadLockFile(scope, fs, paths.withPlatform(member));
    if (lock.packages[name]?.type === kind) found.push(member);
  }
  return found;
};
