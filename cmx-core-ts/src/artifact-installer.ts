import { markdownToCodexToml } from "./agent.ts";
import { applyBundled, willWrite } from "./bundled-apply.ts";
import { type BundledIdentity, bundledLockEntry } from "./bundled-source.ts";
import { checksumBytes } from "./checksum.ts";
import { managedPlatforms } from "./config.ts";
import { readDeclaredVersion } from "./declared-version.ts";
import { reconcileDocumentVersion } from "./frontmatter.ts";
import { entryOfKind, loadLockFile, mutateLockFile } from "./lockfile.ts";
import type { Platform } from "./platform.ts";
import type { Replacements } from "./replace.ts";
import {
  BundledSkill,
  decideVersionGuardAction,
  type InstallerContext,
  type InstallPlan,
  type Report,
  SkillInstaller,
  type TargetAction,
  ToolIdentity,
} from "./skill-installer.ts";
import { resolveTargets } from "./targets.ts";
import type { ArtifactKind, InstallScope } from "./types.ts";

const encoder = new TextEncoder();

export class ArtifactIdentity {
  public constructor(
    public readonly name: string,
    public readonly version: string,
  ) {}
}

export class BundledArtifact {
  private constructor(
    public readonly kind: ArtifactKind,
    public readonly agentMarkdown?: string,
    public readonly skill?: BundledSkill,
  ) {}

  public static agent(markdown: string): BundledArtifact {
    return new BundledArtifact("agent", markdown);
  }

  public static skillMd(markdown: string): BundledArtifact {
    return new BundledArtifact("skill", undefined, BundledSkill.singleMd(markdown));
  }

  public static skillBundle(skill: BundledSkill): BundledArtifact {
    return new BundledArtifact("skill", undefined, skill);
  }
}

export interface AgentTargetPlan {
  platform: Platform;
  dest_path: string;
  action: TargetAction;
  installed_bytes: Uint8Array;
  installed_checksum: string;
}

export interface AgentInstallPlan {
  artifact: ArtifactIdentity;
  scope: InstallScope;
  source_checksum: string;
  targets: AgentTargetPlan[];
  force: boolean;
  /**
   * Whether cmx had an explicit managed platform set when the plan was made. `apply`
   * reads the config again to decide whether to register the source.
   */
  cmx_managed: boolean;
}

export type ArtifactInstallPlan =
  { kind: "agent"; plan: AgentInstallPlan } | { kind: "skill"; plan: InstallPlan };

export interface AgentTargetOutcome {
  platform: Platform;
  dest_path: string;
  action: TargetAction;
}

export interface AgentInstallReport {
  artifact: ArtifactIdentity;
  targets: AgentTargetOutcome[];
  source_registered: boolean;
}

export type ArtifactInstallReport =
  { kind: "agent"; report: AgentInstallReport } | { kind: "skill"; report: Report };

export class ArtifactInstaller {
  public constructor(public readonly artifact: ArtifactIdentity) {}

  public async plan(
    bundle: BundledArtifact,
    scope: InstallScope,
    force: boolean,
    context: InstallerContext,
  ): Promise<ArtifactInstallPlan> {
    return this.planForPlatform(bundle, scope, force, undefined, context);
  }

  public async planForPlatform(
    bundle: BundledArtifact,
    scope: InstallScope,
    force: boolean,
    platform: Platform | undefined,
    context: InstallerContext,
  ): Promise<ArtifactInstallPlan> {
    if (bundle.kind === "skill") {
      if (bundle.skill === undefined) throw new Error("skill bundle is missing");
      const installer = new SkillInstaller(
        new ToolIdentity(this.artifact.name, this.artifact.version),
      );
      return {
        kind: "skill",
        plan: await installer.planForPlatform(bundle.skill, scope, force, platform, context),
      };
    }
    if (bundle.agentMarkdown === undefined) throw new Error("agent markdown is missing");
    const source = reconcileDocumentVersion(bundle.agentMarkdown, this.artifact.version);
    const sourceChecksum = checksumBytes(encoder.encode(source));
    const platforms = await resolveTargets(platform, "agent", scope, context);
    const cmxManaged = (await managedPlatforms(context.fs, context.paths)) !== undefined;
    const targets: AgentTargetPlan[] = [];

    for (const platform of platforms) {
      const platformPaths = context.paths.withPlatform(platform);
      const destPath = platformPaths.installedArtifactPath("agent", this.artifact.name, scope);
      if (destPath === null) throw new Error(`The ${platform} platform does not support agents.`);
      const installedBytes = encoder.encode(
        platform === "codex" ? markdownToCodexToml(source, this.artifact.name) : source,
      );
      const installedChecksum = checksumBytes(installedBytes);
      const lock = await loadLockFile(scope, context.fs, platformPaths);
      const entry = entryOfKind(lock, this.artifact.name, "agent");
      let diskState: "missing" | "matches-source" | "drifted" = "missing";
      if (await context.fs.exists(destPath)) {
        diskState =
          checksumBytes(await context.fs.read(destPath)) === installedChecksum
            ? "matches-source"
            : "drifted";
      }
      const action = decideVersionGuardAction({
        bundledVersion: this.artifact.version,
        tracked: entry !== undefined,
        installedVersion: entry?.version ?? null,
        declaredVersion: await readDeclaredVersion(destPath, context.fs),
        diskState,
        force,
      });
      targets.push({
        platform,
        dest_path: destPath,
        action,
        installed_bytes: installedBytes,
        installed_checksum: installedChecksum,
      });
    }
    return {
      kind: "agent",
      plan: {
        artifact: this.artifact,
        scope,
        source_checksum: sourceChecksum,
        targets,
        force,
        cmx_managed: cmxManaged,
      },
    };
  }

  /**
   * Write what the plan reported. A failure at any step leaves the installed
   * copies and the lock files as they were.
   */
  public async apply(
    bundle: BundledArtifact,
    installPlan: ArtifactInstallPlan,
    context: InstallerContext,
  ): Promise<ArtifactInstallReport> {
    if (bundle.kind === "skill" && installPlan.kind === "skill") {
      if (bundle.skill === undefined) throw new Error("skill bundle is missing");
      const installer = new SkillInstaller(
        new ToolIdentity(this.artifact.name, this.artifact.version),
      );
      return {
        kind: "skill",
        report: await installer.apply(bundle.skill, installPlan.plan, context),
      };
    }
    if (
      bundle.kind !== "agent" ||
      installPlan.kind !== "agent" ||
      bundle.agentMarkdown === undefined
    ) {
      throw new Error("artifact kind does not match install plan");
    }
    const plan = installPlan.plan;
    const source = reconcileDocumentVersion(bundle.agentMarkdown, this.artifact.version);
    const artifact: BundledIdentity = {
      kind: "agent",
      name: this.artifact.name,
      version: this.artifact.version,
    };
    const { sourceRegistered } = await applyBundled(
      {
        artifact,
        bundleType: "BundledArtifact",
        plan,
        currentChecksum: checksumBytes(encoder.encode(source)),
        platforms: plan.targets.map((target) => target.platform),
        install: (copies, installedAt) =>
          installAgent(artifact, plan, copies, installedAt, context),
        writeHomeCopy: (staging) => context.fs.write(staging, source),
      },
      context,
    );
    return {
      kind: "agent",
      report: {
        artifact: this.artifact,
        targets: plan.targets.map((target) => ({
          platform: target.platform,
          dest_path: target.dest_path,
          action: target.action,
        })),
        source_registered: sourceRegistered,
      },
    };
  }
}

/** Put the agent files in place and write their lock entries. */
const installAgent = async (
  artifact: BundledIdentity,
  plan: AgentInstallPlan,
  copies: Replacements,
  installedAt: string,
  context: InstallerContext,
): Promise<void> => {
  for (const target of plan.targets) {
    if (!willWrite(target.action)) continue;
    await copies.replace(target.dest_path, "keep", (staging) =>
      context.fs.writeBytes(staging, target.installed_bytes),
    );
    const platformPaths = context.paths.withPlatform(target.platform);
    await mutateLockFile(plan.scope, context.fs, platformPaths, (lock) => {
      lock.packages[artifact.name] = bundledLockEntry(
        artifact,
        { source: plan.source_checksum, installed: target.installed_checksum },
        installedAt,
      );
    });
  }
};
