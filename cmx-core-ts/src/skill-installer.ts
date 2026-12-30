import path from "node:path/posix";

import { coerce, compare as compareSemver } from "semver";
import { checksumDir } from "./checksum.ts";
import {
  loadConfig,
  loadSources,
  managedOrAllPlatforms,
  managedPlatforms,
  mutateSources,
  resolveArtifactHome,
} from "./config.ts";
import { isNewest, readDeclaredVersion } from "./declared-version.ts";
import { reconcileSkillVersion } from "./frontmatter.ts";
import type { Clock, Filesystem } from "./gateway.ts";
import { entryOfKind, LockRollback, loadLockFile, mutateLockFile } from "./lockfile.ts";
import type { ConfigPaths } from "./paths.ts";
import { PLATFORM_VALUES, type Platform } from "./platform.ts";
import { discardLeftovers, Replacements } from "./replace.ts";
import { holders, loadGroupLock, seenPlatforms, sharing, withSharing } from "./sharing.ts";
import {
  canonicalFiles,
  checksumBundled,
  type SkillFile,
  textSkillFile,
  writeSkillFiles,
} from "./skill-fs.ts";
import { resolveTargets } from "./targets.ts";
import type { InstallScope, LockEntry, SourceEntry } from "./types.ts";

export type Scope = InstallScope;

export class ToolIdentity {
  public readonly name: string;
  public readonly version: string;

  public constructor(name: string, version: string) {
    this.name = name;
    this.version = version;
  }
}

export class BundledSkill {
  public readonly files: SkillFile[];

  public constructor(files: SkillFile[]) {
    this.files = files;
  }

  public static fromFiles(files: SkillFile[]): BundledSkill {
    return new BundledSkill(files);
  }

  public static singleMd(content: string): BundledSkill {
    return new BundledSkill([textSkillFile("SKILL.md", content)]);
  }

  public hasSkillMd(): boolean {
    return this.files.some((file) => file.relPath === "SKILL.md");
  }
}

export type DiskState = "missing" | "matches-source" | "drifted";

export type TargetAction =
  | { kind: "install" }
  | { kind: "update"; from: string | null }
  | { kind: "skip" }
  | { kind: "drifted-skip"; installed: string }
  | { kind: "refuse-newer"; installed: string }
  | { kind: "downgrade"; from: string };

export interface PlannedFile {
  rel_path: string;
  dest_path: string;
}

export interface TargetPlan {
  platform: Platform;
  scope: InstallScope;
  dest_dir: string;
  files: PlannedFile[];
  action: TargetAction;
  cmx_managed: boolean;
  /**
   * The platforms to name for the copy in `dest_dir`: this plan's targets that
   * read it, and the others that read it and were seen on this machine.
   */
  named_platforms: Platform[];
}

export interface InstallPlan {
  tool: ToolIdentity;
  scope: InstallScope;
  source_checksum: string;
  cmx_present: boolean;
  force: boolean;
  targets: TargetPlan[];
}

export interface TargetOutcome {
  platform: Platform;
  dest_dir: string;
  action: TargetAction;
  files_written: number;
  installed_checksum: string | null;
  discarded_paths: string[];
  /** The platforms to name for this copy (see `TargetPlan.named_platforms`). */
  named_platforms: Platform[];
}

export interface Report {
  tool: ToolIdentity;
  scope: InstallScope;
  targets: TargetOutcome[];
  source_registered: boolean;
}

export interface TargetStatus {
  platform: Platform;
  installed: boolean;
  installed_version: string | null;
  drifted: boolean;
  tracked: boolean;
}

export interface Status {
  tool_name: string;
  scope: InstallScope;
  targets: TargetStatus[];
}

export interface RemoveReport {
  tool_name: string;
  scope: InstallScope;
  removed_dirs: string[];
  platforms_cleared: Platform[];
  /**
   * The platforms to name as no longer having the skill: those whose lock entry
   * was cleared, and those that read a deleted copy and were seen on this machine.
   */
  removed_for: Platform[];
  source_unregistered: boolean;
  was_on_disk: boolean;
  was_tracked: boolean;
}

export interface InstallerContext {
  fs: Filesystem;
  clock: Clock;
  paths: ConfigPaths;
}

const willWrite = (action: TargetAction): boolean =>
  action.kind === "install" || action.kind === "update" || action.kind === "downgrade";

const isBlocked = (action: TargetAction): boolean => action.kind === "refuse-newer";

const formatTimestamp = (date: Date): string => {
  const pad = (value: number): string => `${value}`.padStart(2, "0");

  return (
    `${date.getUTCFullYear()}-${pad(date.getUTCMonth() + 1)}-${pad(date.getUTCDate())}` +
    `T${pad(date.getUTCHours())}:${pad(date.getUTCMinutes())}:${pad(date.getUTCSeconds())}+00:00`
  );
};

const compareVersions = (installedVersion: string | null, bundledVersion: string): number => {
  if (installedVersion === null) {
    return -1;
  }

  const installedSemver = coerce(installedVersion);
  const bundledSemver = coerce(bundledVersion);
  if (installedSemver !== null && bundledSemver !== null) {
    return compareSemver(installedSemver, bundledSemver);
  }

  return installedVersion === bundledVersion ? 0 : -1;
};

export interface VersionGuardDecisionInput {
  bundledVersion: string;
  tracked: boolean;
  installedVersion: string | null;
  /** The version the installed file declares, if any. */
  declaredVersion?: string | null;
  diskState: DiskState;
  force: boolean;
}

export const decideVersionGuardAction = (input: VersionGuardDecisionInput): TargetAction => {
  const declared = input.declaredVersion ?? null;
  const locked = input.tracked ? input.installedVersion : null;
  if (declared !== null && isNewest(declared, locked, input.bundledVersion)) {
    return input.force
      ? { kind: "downgrade", from: declared }
      : { kind: "refuse-newer", installed: declared };
  }

  if (!input.tracked) {
    return { kind: "install" };
  }

  const comparison = compareVersions(input.installedVersion, input.bundledVersion);
  if (comparison < 0) {
    return { kind: "update", from: input.installedVersion };
  }

  if (comparison === 0) {
    if (input.diskState === "missing") {
      return { kind: "install" };
    }

    if (input.diskState === "matches-source") {
      return { kind: "skip" };
    }

    return input.force
      ? { kind: "update", from: input.installedVersion }
      : {
          kind: "drifted-skip",
          installed: input.installedVersion ?? "unknown",
        };
  }

  return input.force
    ? { kind: "downgrade", from: input.installedVersion ?? "unknown" }
    : { kind: "refuse-newer", installed: input.installedVersion ?? "unknown" };
};

const buildLockEntry = (tool: ToolIdentity, checksum: string, installedAt: string): LockEntry => ({
  type: "skill",
  version: tool.version,
  installed_at: installedAt,
  source: {
    repo: `bundled:${tool.name}`,
    path: `skills/${tool.name}`,
  },
  source_checksum: checksum,
  installed_checksum: checksum,
});

const computeDiskState = async (
  skillDest: string,
  sourceChecksum: string,
  fs: Filesystem,
): Promise<DiskState> => {
  if (!(await fs.exists(skillDest))) {
    return "missing";
  }

  const diskChecksum = await checksumDir(skillDest, fs);
  return diskChecksum === sourceChecksum ? "matches-source" : "drifted";
};

const unique = <T>(values: Iterable<T>): T[] => [...new Set(values)];

const discardedPathsAgainstBundle = async (
  skillDest: string,
  bundledFiles: readonly SkillFile[],
  fs: Filesystem,
): Promise<string[]> => {
  if (!(await fs.exists(skillDest))) {
    return [];
  }

  const installedFiles = await collectFilesRecursive(skillDest, skillDest, fs);
  const installedByRel = new Map(installedFiles.map((file) => [file.relPath, file.bytes]));
  const bundledByRel = new Map(
    canonicalFiles(bundledFiles).map((file) => [file.relPath, file.bytes]),
  );
  const relativePaths = unique([...installedByRel.keys(), ...bundledByRel.keys()]).sort(
    (left, right) => left.localeCompare(right),
  );

  return relativePaths.flatMap((relPath) => {
    const installed = installedByRel.get(relPath);
    const bundled = bundledByRel.get(relPath);
    const equal =
      installed !== undefined &&
      bundled !== undefined &&
      installed.length === bundled.length &&
      installed.every((byte, index) => byte === bundled[index]);

    return equal ? [] : [path.join(skillDest, relPath)];
  });
};

const collectFilesRecursive = async (
  rootDir: string,
  currentDir: string,
  fs: Filesystem,
): Promise<SkillFile[]> => {
  if (!(await fs.exists(currentDir))) {
    return [];
  }

  const entries = await fs.listDir(currentDir);
  const files: SkillFile[] = [];

  for (const entry of entries) {
    const absolutePath = path.join(currentDir, entry.fileName);
    if (entry.isDirectory) {
      files.push(...(await collectFilesRecursive(rootDir, absolutePath, fs)));
      continue;
    }

    files.push({
      relPath: path.relative(rootDir, absolutePath),
      bytes: await fs.read(absolutePath),
    });
  }

  return files;
};

export class SkillInstaller {
  public readonly tool: ToolIdentity;

  public constructor(tool: ToolIdentity) {
    this.tool = tool;
  }

  public async plan(
    skill: BundledSkill,
    scope: Scope,
    force: boolean,
    context: InstallerContext,
  ): Promise<InstallPlan> {
    return this.planForPlatform(skill, scope, force, undefined, context);
  }

  public async planForPlatform(
    skill: BundledSkill,
    scope: Scope,
    force: boolean,
    platform: Platform | undefined,
    context: InstallerContext,
  ): Promise<InstallPlan> {
    if (!skill.hasSkillMd()) {
      throw new Error(`BundledSkill for '${this.tool.name}' is missing SKILL.md`);
    }

    const files = reconcileSkillVersion(skill.files, this.tool.version);
    const sourceChecksum = checksumBundled(files);
    const targets = await resolveTargets(platform, "skill", scope, context);
    const managed = await managedPlatforms(context.fs, context.paths);
    const cmxManaged = managed !== undefined;
    const cmxPresent =
      cmxManaged ||
      (
        await Promise.all(
          PLATFORM_VALUES.map(async (platform) => {
            const lockFile = await loadLockFile(
              scope,
              context.fs,
              context.paths.withPlatform(platform),
            );
            return Object.keys(lockFile.packages).length > 0;
          }),
        )
      ).some(Boolean);

    const seen = await seenPlatforms(context);
    const targetPlans: TargetPlan[] = [];
    for (const platform of targets) {
      const platformPaths = context.paths.withPlatform(platform);
      const skillDest = path.join(platformPaths.requireInstallDir("skill", scope), this.tool.name);
      const plannedFiles = files.map((file) => ({
        rel_path: file.relPath,
        dest_path: path.join(skillDest, file.relPath),
      }));
      const lockFile = await loadLockFile(scope, context.fs, platformPaths);
      const entry = entryOfKind(lockFile, this.tool.name, "skill");
      const mate = await this.entrySharingDir(entry, platform, scope, context);
      const guard = {
        bundledVersion: this.tool.version,
        declaredVersion: await readDeclaredVersion(path.join(skillDest, "SKILL.md"), context.fs),
        // Only a tracked copy is compared, so an untracked one is not read whole.
        diskState:
          entry === undefined && mate === undefined
            ? ("missing" as const)
            : await computeDiskState(skillDest, sourceChecksum, context.fs),
        force,
      };
      const decide = (locked: LockEntry | undefined): TargetAction =>
        decideVersionGuardAction({
          ...guard,
          tracked: locked !== undefined,
          installedVersion: locked?.version ?? null,
        });
      const shared = mate === undefined ? undefined : decide(mate);
      const action =
        shared === undefined || shared.kind === "install" || shared.kind === "skip"
          ? decide(entry)
          : shared;

      targetPlans.push({
        platform,
        scope,
        dest_dir: skillDest,
        files: plannedFiles,
        action,
        cmx_managed: cmxManaged,
        named_platforms: sharing(platform, "skill", scope).filter(
          (member) => seen.includes(member) || targets.includes(member),
        ),
      });
    }

    return {
      tool: this.tool,
      scope,
      source_checksum: sourceChecksum,
      cmx_present: cmxPresent,
      force,
      targets: targetPlans,
    };
  }

  /**
   * The lock entry of another platform that decides for the copy `platform` reads,
   * because `own` is absent or older than the bundle and the other entry is not.
   *
   * Several platforms read one skills directory. Each has its own lock file, so
   * one of them can know about a copy that `platform` has no entry for. A newer
   * entry comes before one equal to the bundle, then platform order decides.
   */
  private async entrySharingDir(
    own: LockEntry | undefined,
    platform: Platform,
    scope: Scope,
    context: InstallerContext,
  ): Promise<LockEntry | undefined> {
    const againstBundle = (entry: LockEntry): number =>
      compareVersions(entry.version ?? null, this.tool.version);
    if (own !== undefined && againstBundle(own) >= 0) return undefined;

    let equal: LockEntry | undefined;
    for (const other of sharing(platform, "skill", scope)) {
      if (other === platform) continue;
      const paths = context.paths.withPlatform(other);
      const lockFile = await loadLockFile(scope, context.fs, paths);
      const entry = entryOfKind(lockFile, this.tool.name, "skill");
      if (entry === undefined) continue;
      const comparison = againstBundle(entry);
      if (comparison > 0) return entry;
      if (comparison === 0) equal ??= entry;
    }
    return equal;
  }

  /**
   * Write what `plan` reported. A failure at any step leaves the installed
   * copies and the lock files as they were.
   */
  public async apply(
    skill: BundledSkill,
    plan: InstallPlan,
    context: InstallerContext,
  ): Promise<Report> {
    if (plan.targets.some((target) => isBlocked(target.action))) {
      throw new Error(
        `Install plan for '${this.tool.name}' is blocked. Run with force=true to override.`,
      );
    }

    const files = reconcileSkillVersion(skill.files, this.tool.version);
    const currentChecksum = checksumBundled(files);
    if (currentChecksum !== plan.source_checksum) {
      throw new Error(
        `Parity check failed for '${this.tool.name}': the BundledSkill has changed since plan() was called.`,
      );
    }

    const dirsToWrite = unique(
      plan.targets.filter((target) => willWrite(target.action)).map((target) => target.dest_dir),
    );
    const replaceDirs = unique(
      plan.targets
        .filter(
          (target) =>
            plan.force && (target.action.kind === "update" || target.action.kind === "downgrade"),
        )
        .map((target) => target.dest_dir),
    );
    const discardedByDir = new Map<string, string[]>();

    for (const dir of replaceDirs) {
      discardedByDir.set(dir, await discardedPathsAgainstBundle(dir, files, context.fs));
    }

    const locks = await LockRollback.capture(
      plan.scope,
      withSharing(
        plan.targets.map((target) => target.platform),
        "skill",
        plan.scope,
      ),
      context.fs,
      context.paths,
    );
    const copies = new Replacements(context.fs);
    try {
      for (const dir of dirsToWrite) {
        await copies.replace(dir, replaceDirs.includes(dir) ? "discard" : "keep", (staging) =>
          writeSkillFiles(staging, files, context.fs),
        );
      }
      const report = await this.record(plan, files, discardedByDir, copies, context);
      await copies.commit();
      return report;
    } catch (error) {
      await copies.rollback();
      await locks.rollback();
      throw error;
    }
  }

  /** Write the lock entries of the copies in place and register the source. */
  private async record(
    plan: InstallPlan,
    files: SkillFile[],
    discardedByDir: ReadonlyMap<string, string[]>,
    copies: Replacements,
    context: InstallerContext,
  ): Promise<Report> {
    const installedAt = formatTimestamp(context.clock.now());
    const installedChecksum = plan.source_checksum;
    const targets: TargetOutcome[] = [];

    for (const target of plan.targets) {
      if (!willWrite(target.action)) {
        targets.push({
          platform: target.platform,
          dest_dir: target.dest_dir,
          action: target.action,
          files_written: 0,
          installed_checksum: null,
          discarded_paths: [],
          named_platforms: target.named_platforms,
        });
        continue;
      }

      // A platform that shares the directory and has an entry gets the new one
      // too: its copy was just rewritten.
      const recorded = new Set([
        ...(await holders(target.platform, "skill", this.tool.name, target.scope, context)),
        target.platform,
      ]);
      for (const platform of recorded) {
        await mutateLockFile(
          scopeFromPlan(target.scope),
          context.fs,
          context.paths.withPlatform(platform),
          (lockFile) => {
            lockFile.packages[this.tool.name] = buildLockEntry(
              this.tool,
              installedChecksum,
              installedAt,
            );
          },
        );
      }

      targets.push({
        platform: target.platform,
        dest_dir: target.dest_dir,
        action: target.action,
        files_written: target.files.length,
        installed_checksum: installedChecksum,
        discarded_paths: discardedByDir.get(target.dest_dir) ?? [],
        named_platforms: target.named_platforms,
      });
    }

    const sourceRegistered =
      (await managedPlatforms(context.fs, context.paths)) !== undefined
        ? await this.registerManagedSource(files, copies, context)
        : false;

    return {
      tool: this.tool,
      scope: plan.scope,
      targets,
      source_registered: sourceRegistered,
    };
  }

  /**
   * The install status of this skill across the relevant platforms.
   *
   * Rejects when a tracked copy cannot be read, because it is then unknown whether
   * the copy has drifted.
   */
  public async status(scope: Scope, context: InstallerContext): Promise<Status> {
    const targets = await resolveTargets(undefined, "skill", scope, context);
    const statuses: TargetStatus[] = [];

    for (const platform of targets) {
      const platformPaths = context.paths.withPlatform(platform);
      const skillDir = path.join(platformPaths.requireInstallDir("skill", scope), this.tool.name);
      const installed = await context.fs.exists(skillDir);
      const lockFile = await loadGroupLock(scope, { fs: context.fs, paths: platformPaths });
      const entry = entryOfKind(lockFile, this.tool.name, "skill");
      const tracked = entry !== undefined;
      const drifted =
        installed && tracked
          ? (await checksumDir(skillDir, context.fs)) !== entry.installed_checksum
          : false;

      statuses.push({
        platform,
        installed,
        installed_version: entry?.version ?? null,
        drifted,
        tracked,
      });
    }

    return {
      tool_name: this.tool.name,
      scope,
      targets: statuses,
    };
  }

  /**
   * Remove this skill from all relevant platforms.
   *
   * Rejects, and removes nothing, when `sources.json` cannot be read or parsed,
   * or when a copy cannot be moved or a lock file read or written.
   */
  public async remove(scope: Scope, context: InstallerContext): Promise<RemoveReport> {
    return this.removeForPlatform(scope, undefined, context);
  }

  /**
   * Remove this skill from one platform, and from those that read the same
   * directory, or from all relevant platforms when `platform` is undefined.
   *
   * With a platform, the bundled source stays registered while any platform
   * still has the skill recorded, at either scope.
   *
   * Rejects, and removes nothing, when `sources.json` cannot be read or parsed,
   * or when a copy cannot be moved or a lock file read or written.
   */
  public async removeForPlatform(
    scope: Scope,
    platform: Platform | undefined,
    context: InstallerContext,
  ): Promise<RemoveReport> {
    const targets =
      platform === undefined ? await managedOrAllPlatforms(context.fs, context.paths) : [platform];
    // Before anything is deleted: whether the bundled source is registered must be
    // known, or it would stay behind without a word.
    const sources = await loadSources(context.fs, context.paths);
    // Removing a copy removes it for every platform that reads it.
    const platforms = withSharing(targets, "skill", scope);
    // Before anything is cleared: a lock entry is one of the traces.
    const seen = await seenPlatforms(context);
    const removedFor = new Set<Platform>();
    const skillDirs = new Set<string>();
    const removedDirs: string[] = [];
    const platformsCleared: Platform[] = [];

    for (const reader of platforms) {
      const platformPaths = context.paths.withPlatform(reader);
      const skillDir = path.join(platformPaths.requireInstallDir("skill", scope), this.tool.name);
      if (await context.fs.exists(skillDir)) {
        if (!removedDirs.includes(skillDir)) removedDirs.push(skillDir);
        if (seen.includes(reader)) removedFor.add(reader);
      }
      skillDirs.add(skillDir);

      const lockFile = await loadLockFile(scope, context.fs, platformPaths);
      if (entryOfKind(lockFile, this.tool.name, "skill") !== undefined) {
        platformsCleared.push(reader);
        removedFor.add(reader);
      }
    }

    // Every lock file is readable. A failure from here on puts everything back.
    const locks = await LockRollback.capture(scope, platformsCleared, context.fs, context.paths);
    const copies = new Replacements(context.fs);
    try {
      for (const dir of removedDirs) {
        await copies.remove(dir);
      }
      for (const reader of platformsCleared) {
        await mutateLockFile(scope, context.fs, context.paths.withPlatform(reader), (lock) => {
          delete lock.packages[this.tool.name];
        });
      }
    } catch (error) {
      await copies.rollback();
      await locks.rollback();
      throw error;
    }
    await copies.commit();
    // Otherwise a copy that an interrupted install set aside would come back
    // with the next install.
    for (const skillDir of skillDirs) {
      await discardLeftovers(skillDir, context.fs);
    }

    const sourceName = `bundled:${this.tool.name}`;
    const sourceInUse = platform !== undefined && (await this.isRecordedAnywhere(context));
    const entry = sourceInUse ? undefined : sources.sources[sourceName];
    if (entry !== undefined) {
      if (entry.path !== undefined && (await context.fs.exists(entry.path))) {
        await context.fs.removeDirAll(entry.path);
        await discardLeftovers(entry.path, context.fs);
      }
      await mutateSources(context.fs, context.paths, (mutableSources) => {
        delete mutableSources.sources[sourceName];
      });
    }

    return {
      tool_name: this.tool.name,
      scope,
      removed_dirs: removedDirs,
      platforms_cleared: platformsCleared,
      removed_for: PLATFORM_VALUES.filter((reader) => removedFor.has(reader)),
      source_unregistered: entry !== undefined,
      was_on_disk: removedDirs.length > 0,
      was_tracked: platformsCleared.length > 0,
    };
  }

  /** Whether any platform's lock file, at either scope, records this skill. */
  private async isRecordedAnywhere(context: InstallerContext): Promise<boolean> {
    for (const scope of ["global", "local"] as const) {
      for (const platform of PLATFORM_VALUES) {
        const lock = await loadLockFile(scope, context.fs, context.paths.withPlatform(platform));
        if (lock.packages[this.tool.name]?.type === "skill") return true;
      }
    }
    return false;
  }

  private async registerManagedSource(
    files: SkillFile[],
    copies: Replacements,
    context: InstallerContext,
  ): Promise<boolean> {
    const config = await loadConfig(context.fs, context.paths);
    const materializedDir = path.join(
      resolveArtifactHome(config, context.paths),
      "skills",
      this.tool.name,
    );
    await copies.replace(materializedDir, "keep", (staging) =>
      writeSkillFiles(staging, files, context.fs),
    );

    const sourceName = `bundled:${this.tool.name}`;
    const now = formatTimestamp(context.clock.now());
    await mutateSources(context.fs, context.paths, (sources) => {
      if (sources.sources[sourceName] === undefined) {
        const entry: SourceEntry = {
          type: "local",
          path: materializedDir,
          last_updated: now,
        };
        sources.sources[sourceName] = entry;
      }
    });
    return true;
  }
}

const scopeFromPlan = (scope: InstallScope): InstallScope => scope;
