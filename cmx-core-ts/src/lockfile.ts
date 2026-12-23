import type { Filesystem } from "./gateway.ts";
import { loadJson, saveJson, writeAtomically } from "./json-file.ts";
import type { ConfigPaths } from "./paths.ts";
import type { Platform } from "./platform.ts";
import {
  type ArtifactKind,
  defaultLockFile,
  type InstallScope,
  type LockEntry,
  type LockFile,
} from "./types.ts";

const normalizeLockEntry = (entry: LockEntry): LockEntry => ({
  type: entry.type,
  version: entry.version,
  installed_at: entry.installed_at,
  source: {
    repo: entry.source.repo,
    path: entry.source.path,
  },
  source_checksum: entry.source_checksum,
  installed_checksum: entry.installed_checksum,
});

const normalizeLockFile = (lockFile: LockFile): LockFile => ({
  version: lockFile.version ?? 1,
  packages: Object.fromEntries(
    Object.entries(lockFile.packages ?? {})
      .sort(([left], [right]) => left.localeCompare(right))
      .map(([name, entry]) => [name, normalizeLockEntry(entry)]),
  ),
});

/**
 * The entry for the artifact of `kind` named `name`. An agent and a skill with the
 * same name share one key, so an entry of the other kind counts as none.
 */
export const entryOfKind = (
  lockFile: LockFile,
  name: string,
  kind: ArtifactKind,
): LockEntry | undefined => {
  const entry = lockFile.packages[name];
  return entry?.type === kind ? entry : undefined;
};

export const loadLockFileFrom = async (targetPath: string, fs: Filesystem): Promise<LockFile> =>
  normalizeLockFile(await loadJson(targetPath, fs, defaultLockFile));

export const saveLockFileTo = async (
  lockFile: LockFile,
  targetPath: string,
  fs: Filesystem,
): Promise<void> => {
  await saveJson(normalizeLockFile(lockFile), targetPath, fs);
};

export const loadLockFile = async (
  scope: InstallScope,
  fs: Filesystem,
  paths: ConfigPaths,
): Promise<LockFile> => await loadLockFileFrom(paths.lockPath(scope), fs);

export const saveLockFile = async (
  lockFile: LockFile,
  scope: InstallScope,
  fs: Filesystem,
  paths: ConfigPaths,
): Promise<void> => {
  await saveLockFileTo(lockFile, paths.lockPath(scope), fs);
};

export const mutateLockFile = async <T>(
  scope: InstallScope,
  fs: Filesystem,
  paths: ConfigPaths,
  mutator: (lockFile: LockFile) => T | Promise<T>,
): Promise<T> => {
  const lockFile = await loadLockFile(scope, fs, paths);
  const result = await mutator(lockFile);
  await saveLockFile(lockFile, scope, fs, paths);
  return result;
};

/**
 * The lock files of some platforms as they were, so that an operation that
 * fails after it wrote one of them can put it back.
 */
export class LockRollback {
  private readonly fs: Filesystem;
  private readonly before: Map<string, string | undefined>;

  private constructor(fs: Filesystem, before: Map<string, string | undefined>) {
    this.fs = fs;
    this.before = before;
  }

  public static async capture(
    scope: InstallScope,
    platforms: readonly Platform[],
    fs: Filesystem,
    paths: ConfigPaths,
  ): Promise<LockRollback> {
    const before = new Map<string, string | undefined>();
    for (const platform of platforms) {
      const lockPath = paths.withPlatform(platform).lockPath(scope);
      before.set(lockPath, (await fs.exists(lockPath)) ? await fs.readText(lockPath) : undefined);
    }
    return new LockRollback(fs, before);
  }

  /** Never throws: it runs while handling another error. */
  public async rollback(): Promise<void> {
    for (const [lockPath, content] of this.before) {
      try {
        const now = (await this.fs.exists(lockPath)) ? await this.fs.readText(lockPath) : undefined;
        if (now === content) {
          continue;
        }
        if (content === undefined) {
          await this.fs.removeDirAll(lockPath);
        } else {
          await writeAtomically(lockPath, content, this.fs);
        }
      } catch {
        // The caller reports the error that caused the rollback.
      }
    }
  }
}
