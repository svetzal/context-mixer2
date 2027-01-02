// Applying the plan of a bundled artifact: the checks, and the order of the writes that
// lets a failure at any step change nothing (cmx-core/SPEC.md §9). Shared by the skill
// and agent installers. Internal: not exported from index.ts.
import { type BundledIdentity, registerBundledSource } from "./bundled-source.ts";
import { LockRollback } from "./lockfile.ts";
import type { Platform } from "./platform.ts";
import { Replacements } from "./replace.ts";
import type { InstallerContext, TargetAction } from "./skill-installer.ts";
import type { InstallScope } from "./types.ts";

export const willWrite = (action: TargetAction): boolean =>
  action.kind === "install" || action.kind === "update" || action.kind === "downgrade";

const isBlocked = (action: TargetAction): boolean => action.kind === "refuse-newer";

const formatTimestamp = (date: Date): string => date.toISOString().replace(/\.\d{3}Z$/, "+00:00");

/** What the workflow needs to know of a plan, whichever kind it installs. */
export interface BundledApply<T> {
  artifact: BundledIdentity;
  /** What the caller calls the bundle, for the message when it has changed. */
  bundleType: "BundledArtifact" | "BundledSkill";
  plan: { scope: InstallScope; source_checksum: string; targets: Array<{ action: TargetAction }> };
  /** Checksum of the bundle that was given to `apply`. */
  currentChecksum: string;
  /** Every platform whose lock file `install` can change. */
  platforms: Platform[];
  /** Put the copies in place and write their lock entries. */
  install: (copies: Replacements, installedAt: string) => Promise<T>;
  writeHomeCopy: (staging: string) => Promise<void>;
}

/** Check the plan, install the copies, and register the bundled source. */
export const applyBundled = async <T>(
  apply: BundledApply<T>,
  context: InstallerContext,
): Promise<{ installed: T; sourceRegistered: boolean }> => {
  const { artifact, plan } = apply;
  if (plan.targets.some((target) => isBlocked(target.action))) {
    throw new Error(
      `Install plan for '${artifact.name}' is blocked. Run with force=true to override.`,
    );
  }
  if (apply.currentChecksum !== plan.source_checksum) {
    throw new Error(
      `Parity check failed for '${artifact.name}': the ${apply.bundleType} has changed since plan() was called.`,
    );
  }

  const appliedAt = formatTimestamp(context.clock.now());
  const locks = await LockRollback.capture(plan.scope, apply.platforms, context.fs, context.paths);
  const copies = new Replacements(context.fs);
  try {
    const installed = await apply.install(copies, appliedAt);
    const sourceRegistered = await registerBundledSource(
      artifact,
      appliedAt,
      copies,
      context,
      apply.writeHomeCopy,
    );
    await copies.commit();
    return { installed, sourceRegistered };
  } catch (error) {
    await copies.rollback();
    await locks.rollback();
    throw error;
  }
};
