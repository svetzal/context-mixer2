// Runs the fixtures shared with the Rust port against the whole public surface,
// so it specifies the package, not one module. It sits at the root of `src/`
// like its Rust twin, `cmx-core/src/conformance/mod.rs`.
import { afterEach, describe, expect, test } from "bun:test";
import path from "node:path";
import {
  FixedClock,
  loadBundledSkillFiles,
  loadFixtureJson,
  loadFixtureLocks,
  loadFixtureTree,
  makeTempFilesystem,
  materializeFixtureLocks,
  materializeFixtureTree,
  snapshotLocks,
  snapshotPlan,
  snapshotReport,
  snapshotTree,
} from "../test-support/helpers.ts";
import { declaredVersion } from "./declared-version.ts";
import {
  ArtifactIdentity,
  ArtifactInstaller,
  BundledArtifact,
  BundledSkill,
  canonicalFiles,
  checksumBundled,
  checksumBytes,
  checksumDir,
  decideVersionGuardAction,
  loadLockFile,
  lockFileName,
  markdownToCodexToml,
  PLATFORM_VALUES,
  platformInstallSubpath,
  preservedFrontmatter,
  reconcileDocumentVersion,
  reconcileSkillVersion,
  resolveTargets,
  SkillInstaller,
  saveConfig,
  saveLockFileTo,
  seenPlatforms,
  sharing,
  ToolIdentity,
  textSkillFile,
} from "./index.ts";
import type { Platform } from "./platform.ts";
import { defaultCmxConfig, type InstallScope } from "./types.ts";

const fixtureRoot = path.resolve(import.meta.dir, "../../cmx-core/conformance");
const cleanups: Array<() => Promise<void>> = [];
const checksumManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: { files: Array<{ path: string; content_utf8: string }> };
    expected: {
      sha256: string;
      canonical_order: string[];
      canonical_included_paths: string[];
    };
  }>;
}>(path.join(fixtureRoot, "checksum/manifest.json"));
const frontmatterManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: { version: string; skill_md_path: string };
    expected: { skill_md_path: string; idempotent_second_pass: boolean };
  }>;
}>(path.join(fixtureRoot, "frontmatter/manifest.json"));
const agentTransformManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: { artifact_name: string; version: string; markdown: string };
    expected: {
      reconciled_markdown: string;
      codex_toml: string;
      preserved_frontmatter: string | null;
      source_checksum: string;
      codex_checksum: string;
    };
  }>;
}>(path.join(fixtureRoot, "agent-transform/manifest.json"));
const declaredVersionManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: { document: string };
    expected: { declared_version: string | null };
  }>;
}>(path.join(fixtureRoot, "declared-version/manifest.json"));
const versionGuardManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: {
      bundled_version: string;
      tracked: boolean;
      installed_version: string | null;
      declared_version?: string;
      disk_state: "missing" | "matches-source" | "drifted";
      force: boolean;
    };
    expected: {
      kind: string;
      from: string | null;
      installed: string | null;
      will_write: boolean;
      blocked: boolean;
    };
  }>;
}>(path.join(fixtureRoot, "version-guard/manifest.json"));
const pathsManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: { platform: Platform; kind: "skill"; scope: InstallScope };
    expected: { subpath: string; lockname: string };
  }>;
}>(path.join(fixtureRoot, "paths/manifest.json"));
interface MachineInput {
  config_platforms: Platform[];
  sources_json?: string;
  home_dirs: string[];
  skill_dirs: string[];
  records: Array<{ platform: Platform; kind: "agent" | "skill"; scope: InstallScope }>;
  unparseable_locks?: Platform[];
}
const sharingManifest = await loadFixtureJson<{
  groups: Array<{
    name: string;
    input: { platform: Platform; kind: "agent" | "skill"; scope: InstallScope };
    expected: { platforms: Platform[] };
  }>;
  seen: Array<{
    name: string;
    input: MachineInput;
    expected: { seen_platforms: Platform[] };
  }>;
  install: Array<{
    name: string;
    selector: Platform;
    input: MachineInput;
    expected: { named_platforms: Platform[]; recorded_versions: Record<string, string | null> };
  }>;
  remove: Array<{
    name: string;
    selector: Platform | null;
    input: MachineInput;
    expected:
      | {
          removed_dirs: string[];
          platforms_cleared: Platform[];
          removed_for: Platform[];
          remaining_records: Platform[];
        }
      | { error: string };
  }>;
}>(path.join(fixtureRoot, "sharing/manifest.json"));
const targetResolveManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: {
      scope: InstallScope;
      kind: "agent" | "skill";
      selector: Platform | null;
      config_platforms: string[];
      non_empty_locks: string[];
    };
    expected: { resolved_platforms: string[] } | { error: string };
  }>;
}>(path.join(fixtureRoot, "target-resolve/manifest.json"));
const sourceRegistrationManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: {
      kind: "agent" | "skill";
      artifact_name: string;
      version: string;
      markdown: string;
      config_platforms: Platform[];
      home: string | null;
      sources: Record<string, unknown> | null;
    };
    expected: {
      source_registered: boolean;
      sources: { sources: Record<string, { path: string }> } | null;
    };
  }>;
}>(path.join(fixtureRoot, "source-registration/manifest.json"));
const installE2eManifest = await loadFixtureJson<{
  cases: Array<{
    name: string;
    input: {
      tool_name: string;
      tool_version: string;
      scope: InstallScope;
      force: boolean;
      bundle_dir: string;
      pre_tree_dir: string;
      pre_locks_dir: string;
    };
    expected: {
      tree_dir: string;
      locks_dir: string;
      report_path: string;
    };
  }>;
}>(path.join(fixtureRoot, "install-e2e/manifest.json"));

const onlyFile = <T>(value: T | undefined, message: string): T => {
  if (value === undefined) {
    throw new Error(message);
  }

  return value;
};

afterEach(async () => {
  while (cleanups.length > 0) {
    const cleanup = cleanups.pop();
    if (cleanup !== undefined) {
      await cleanup();
    }
  }
});

describe("checksum fixtures", () => {
  for (const fixture of checksumManifest.cases) {
    test(fixture.name, () => {
      const files = fixture.input.files.map((file) => textSkillFile(file.path, file.content_utf8));
      expect(checksumBundled(files)).toBe(fixture.expected.sha256);
      expect(canonicalFiles(files).map((file) => file.relPath)).toEqual(
        fixture.expected.canonical_order,
      );
      expect(canonicalFiles(files).map((file) => file.relPath)).toEqual(
        fixture.expected.canonical_included_paths,
      );
    });
  }
});

describe("frontmatter fixtures", () => {
  for (const fixture of frontmatterManifest.cases) {
    test(fixture.name, async () => {
      const inputPath = path.join(fixtureRoot, "frontmatter", fixture.input.skill_md_path);
      const expectedPath = path.join(fixtureRoot, "frontmatter", fixture.expected.skill_md_path);
      const input = await Bun.file(inputPath).text();
      const expected = await Bun.file(expectedPath).text();
      const once = onlyFile(
        reconcileSkillVersion([textSkillFile("SKILL.md", input)], fixture.input.version)[0],
        "expected reconciled SKILL.md output",
      );
      expect(new TextDecoder().decode(once.bytes)).toBe(expected);

      if (fixture.expected.idempotent_second_pass) {
        const twice = onlyFile(
          reconcileSkillVersion([once], fixture.input.version)[0],
          "expected idempotent SKILL.md output",
        );
        expect(new TextDecoder().decode(twice.bytes)).toBe(expected);
      }
    });
  }
});

describe("agent transform fixtures", () => {
  for (const fixture of agentTransformManifest.cases) {
    test(fixture.name, () => {
      const reconciled = reconcileDocumentVersion(fixture.input.markdown, fixture.input.version);
      const codex = markdownToCodexToml(reconciled, fixture.input.artifact_name);
      expect(reconciled).toBe(fixture.expected.reconciled_markdown);
      expect(codex).toBe(fixture.expected.codex_toml);
      expect(preservedFrontmatter(codex) ?? null).toBe(fixture.expected.preserved_frontmatter);
      expect(checksumBytes(new TextEncoder().encode(reconciled))).toBe(
        fixture.expected.source_checksum,
      );
      expect(checksumBytes(new TextEncoder().encode(codex))).toBe(fixture.expected.codex_checksum);
    });
  }
});

describe("declared version fixtures", () => {
  for (const fixture of declaredVersionManifest.cases) {
    test(fixture.name, () => {
      expect(declaredVersion(fixture.input.document) ?? null).toBe(
        fixture.expected.declared_version,
      );
    });
  }
});

describe("version guard fixtures", () => {
  for (const fixture of versionGuardManifest.cases) {
    test(fixture.name, () => {
      const action = decideVersionGuardAction({
        bundledVersion: fixture.input.bundled_version,
        tracked: fixture.input.tracked,
        installedVersion: fixture.input.installed_version,
        declaredVersion: fixture.input.declared_version ?? null,
        diskState: fixture.input.disk_state,
        force: fixture.input.force,
      });
      const snapshot =
        action.kind === "install" || action.kind === "skip"
          ? {
              kind: action.kind,
              from: null,
              installed: null,
              will_write: action.kind === "install",
              blocked: false,
            }
          : action.kind === "update" || action.kind === "downgrade"
            ? {
                kind: action.kind,
                from: action.from,
                installed: null,
                will_write: true,
                blocked: false,
              }
            : {
                kind: action.kind,
                from: null,
                installed: action.installed,
                will_write: false,
                blocked: action.kind === "refuse-newer",
              };

      expect(snapshot as Record<string, unknown>).toEqual({
        kind: fixture.expected.kind,
        from: fixture.expected.from,
        installed: fixture.expected.installed,
        will_write: fixture.expected.will_write,
        blocked: fixture.expected.blocked,
      });
    });
  }
});

describe("paths fixtures", () => {
  for (const fixture of pathsManifest.cases) {
    test(fixture.name, () => {
      expect(
        platformInstallSubpath(fixture.input.platform, fixture.input.kind, fixture.input.scope),
      ).toBe(fixture.expected.subpath);
      expect(lockFileName(fixture.input.platform)).toBe(fixture.expected.lockname);
    });
  }
});

const fixtureEntry = (kind: "agent" | "skill", version = "1.0.0", checksum = "sha256:x") => ({
  type: kind,
  version,
  installed_at: "2026-07-05T12:00:00+00:00",
  source: { repo: "bundled:fixture-tool", path: "skills/fixture-tool" },
  source_checksum: checksum,
  installed_checksum: checksum,
});

const buildMachine = async (input: MachineInput) => {
  const { fs, paths, cleanup } = await makeTempFilesystem();
  cleanups.push(cleanup);
  if (input.config_platforms.length > 0) {
    await saveConfig({ ...defaultCmxConfig(), platforms: input.config_platforms }, fs, paths);
  }
  if (input.sources_json !== undefined) {
    await fs.createDirAll(path.dirname(paths.sourcesPath()));
    await fs.write(paths.sourcesPath(), input.sources_json);
  }
  for (const dir of input.home_dirs) {
    await fs.createDirAll(`${paths.homeDir}/${dir}`);
  }
  for (const dir of input.skill_dirs) {
    await fs.createDirAll(`${paths.homeDir}/${dir}/fixture-tool`);
    await fs.write(`${paths.homeDir}/${dir}/fixture-tool/SKILL.md`, "# Fixture skill\n");
  }
  for (const { platform, kind, scope } of input.records) {
    await saveLockFileTo(
      { version: 1, packages: { "fixture-tool": fixtureEntry(kind) } },
      paths.withPlatform(platform).lockPath(scope),
      fs,
    );
  }
  for (const platform of input.unparseable_locks ?? []) {
    const lockPath = paths.withPlatform(platform).lockPath("global");
    await fs.createDirAll(path.dirname(lockPath));
    await fs.write(lockPath, "not JSON");
  }
  return { fs, paths, clock: new FixedClock() };
};

const recordedVersions = async (
  context: Awaited<ReturnType<typeof buildMachine>>,
): Promise<Record<string, string | null>> => {
  const versions: Record<string, string | null> = {};
  for (const platform of PLATFORM_VALUES) {
    const lock = await loadLockFile("global", context.fs, context.paths.withPlatform(platform));
    const entry = lock.packages["fixture-tool"];
    if (entry !== undefined) versions[platform] = entry.version ?? null;
  }
  return versions;
};

describe("sharing fixtures", () => {
  for (const { name, input, expected } of sharingManifest.groups) {
    test(name, () => {
      expect(sharing(input.platform, input.kind, input.scope)).toEqual(expected.platforms);
    });
  }

  for (const { name, input, expected } of sharingManifest.seen) {
    test(`seen: ${name}`, async () => {
      expect(await seenPlatforms(await buildMachine(input))).toEqual(expected.seen_platforms);
    });
  }

  for (const { name, selector, input, expected } of sharingManifest.install) {
    test(`install: ${name}`, async () => {
      const context = await buildMachine(input);
      const skill = BundledSkill.singleMd("---\nname: fixture-tool\n---\n# Fixture skill\n");
      const installer = new SkillInstaller(new ToolIdentity("fixture-tool", "2.4.6"));
      const plan = await installer.planForPlatform(skill, "global", false, selector, context);
      await installer.apply(skill, plan, context);
      expect({
        named_platforms: plan.targets[0]?.named_platforms,
        recorded_versions: await recordedVersions(context),
      }).toEqual(expected);
    });
  }

  for (const { name, selector, input, expected } of sharingManifest.remove) {
    test(`remove: ${name}`, async () => {
      const context = await buildMachine(input);
      const installer = new SkillInstaller(new ToolIdentity("fixture-tool", "2.4.6"));
      const removing = () => installer.removeForPlatform("global", selector ?? undefined, context);
      if ("error" in expected) {
        const before = await context.fs.snapshotFiles();
        await expect(removing()).rejects.toThrow(expected.error);
        expect(await context.fs.snapshotFiles()).toEqual(before);
        return;
      }
      const report = await removing();
      expect({
        removed_dirs: report.removed_dirs,
        platforms_cleared: report.platforms_cleared,
        removed_for: report.removed_for,
        remaining_records: Object.keys(await recordedVersions(context)) as Platform[],
      }).toEqual(expected);
    });
  }

  test("removing for one platform keeps the source until the last copy goes", async () => {
    const context = await buildMachine({
      config_platforms: ["claude", "codex"],
      home_dirs: [],
      skill_dirs: [],
      records: [],
    });
    const skill = BundledSkill.singleMd("---\nname: fixture-tool\n---\n# Fixture skill\n");
    const installer = new SkillInstaller(new ToolIdentity("fixture-tool", "2.4.6"));
    await installer.apply(skill, await installer.plan(skill, "global", false, context), context);

    const first = await installer.removeForPlatform("global", "pi", context);
    expect(first.platforms_cleared).toEqual(["codex"]);
    expect(first.source_unregistered).toBe(false);

    const last = await installer.removeForPlatform("global", "claude", context);
    expect(last.platforms_cleared).toEqual(["claude"]);
    expect(last.source_unregistered).toBe(true);
  });

  test("status rejects when a tracked copy cannot be read", async () => {
    const context = await buildMachine({
      config_platforms: ["claude"],
      home_dirs: [".claude/skills"],
      skill_dirs: [],
      records: [{ platform: "claude", kind: "skill", scope: "global" }],
    });
    // A file is where the folder of the skill should be.
    await context.fs.write("/home/testuser/.claude/skills/fixture-tool", "not a folder");
    const installer = new SkillInstaller(new ToolIdentity("fixture-tool", "2.4.6"));
    await expect(installer.status("global", context)).rejects.toThrow("ENOTDIR");
  });

  test("the record that matches the copy on disk speaks for the group", async () => {
    const context = await buildMachine({
      config_platforms: ["pi"],
      home_dirs: [],
      skill_dirs: [".agents/skills"],
      records: [{ platform: "pi", kind: "skill", scope: "global" }],
    });
    const actual = await checksumDir("/home/testuser/.agents/skills/fixture-tool", context.fs);
    await saveLockFileTo(
      { version: 1, packages: { "fixture-tool": fixtureEntry("skill", "2.0.0", actual) } },
      context.paths.withPlatform("codex").lockPath("global"),
      context.fs,
    );

    const status = await new SkillInstaller(new ToolIdentity("fixture-tool", "2.4.6")).status(
      "global",
      context,
    );
    expect(status.targets).toEqual([
      {
        platform: "pi",
        installed: true,
        installed_version: "2.0.0",
        drifted: false,
        tracked: true,
      },
    ]);
  });
});

describe("target resolve fixtures", () => {
  for (const fixture of targetResolveManifest.cases) {
    test(fixture.name, async () => {
      const { fs, paths, cleanup } = await makeTempFilesystem();
      cleanups.push(cleanup);

      if (fixture.input.config_platforms.length > 0) {
        await saveConfig(
          {
            ...defaultCmxConfig(),
            platforms: fixture.input.config_platforms,
          },
          fs,
          paths,
        );
      }

      for (const platform of fixture.input.non_empty_locks) {
        const lockPath = paths.withPlatform(platform as Platform).lockPath(fixture.input.scope);
        await saveLockFileTo(
          {
            version: 1,
            packages: {
              fixture: {
                type: "skill",
                version: "1.0.0",
                installed_at: "2026-07-05T12:00:00+00:00",
                source: { repo: "bundled:fixture", path: "skills/fixture" },
                source_checksum: "sha256:test",
                installed_checksum: "sha256:test",
              },
            },
          },
          lockPath,
          fs,
        );
      }

      const resolving = resolveTargets(
        fixture.input.selector ?? undefined,
        fixture.input.kind,
        fixture.input.scope,
        { fs, paths },
      );
      if ("error" in fixture.expected) {
        await expect(resolving).rejects.toThrow(new Error(fixture.expected.error));
        return;
      }
      const resolved = await resolving;
      expect([...resolved] as string[]).toEqual([...fixture.expected.resolved_platforms]);

      if (fixture.name.startsWith("explicit-codex-") || fixture.name.startsWith("implicit-")) {
        const bundle =
          fixture.input.kind === "agent"
            ? BundledArtifact.agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n")
            : BundledArtifact.skillMd("---\nname: helper\ndescription: Helps\n---\n# Helper\n");
        const installer = new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0"));
        const context = { fs, paths, clock: new FixedClock() };
        const plan = await installer.planForPlatform(
          bundle,
          fixture.input.scope,
          false,
          fixture.input.selector ?? undefined,
          context,
        );
        const targets = plan.plan.targets;
        expect(targets.map((target) => target.platform) as string[]).toEqual(
          fixture.expected.resolved_platforms,
        );
        expect(targets.map((target) => target.action.kind)).toEqual(["install"]);
        await installer.apply(bundle, plan, context);
        const platform = fixture.expected.resolved_platforms[0] as Platform;
        const dest = paths
          .withPlatform(platform)
          .installedArtifactPath(fixture.input.kind, "helper", fixture.input.scope);
        expect(dest).not.toBeNull();
        expect(await fs.exists(dest ?? "")).toBe(true);
        if (fixture.input.kind === "agent") {
          const contents = await fs.readText(dest ?? "");
          expect(contents).toContain(
            platform === "codex" ? 'developer_instructions = "Be helpful."' : "Be helpful.",
          );
        }
        const lock = await snapshotLocks(fs, paths, fixture.input.scope);
        expect(JSON.stringify(lock)).toContain('"helper"');
      }
    });
  }
});

describe("source registration fixtures", () => {
  for (const { name, input, expected } of sourceRegistrationManifest.cases) {
    test(name, async () => {
      const { fs, paths, cleanup } = await makeTempFilesystem();
      cleanups.push(cleanup);
      await saveConfig(
        {
          ...defaultCmxConfig(),
          platforms: input.config_platforms,
          ...(input.home === null ? {} : { home: input.home }),
        },
        fs,
        paths,
      );
      const sourcesPath = paths.sourcesPath();
      if (input.sources !== null) await fs.write(sourcesPath, JSON.stringify(input.sources));

      const bundle =
        input.kind === "agent"
          ? BundledArtifact.agent(input.markdown)
          : BundledArtifact.skillMd(input.markdown);
      const installer = new ArtifactInstaller(
        new ArtifactIdentity(input.artifact_name, input.version),
      );
      const context = { fs, paths, clock: new FixedClock() };
      const plan = await installer.plan(bundle, "global", false, context);
      const { report } = await installer.apply(bundle, plan, context);

      expect({
        source_registered: report.source_registered,
        sources: (await fs.exists(sourcesPath)) ? JSON.parse(await fs.readText(sourcesPath)) : null,
      }).toEqual(expected);
      for (const entry of Object.values(expected.sources?.sources ?? {})) {
        expect(await fs.exists(entry.path)).toBe(true);
      }
    });
  }
});

describe("install e2e fixtures", () => {
  for (const fixture of installE2eManifest.cases) {
    test(fixture.name, async () => {
      const { fs, paths, cleanup } = await makeTempFilesystem();
      cleanups.push(cleanup);

      const bundleDir = path.join(fixtureRoot, "install-e2e", fixture.input.bundle_dir);
      const preTreeDir = path.join(fixtureRoot, "install-e2e", fixture.input.pre_tree_dir);
      const preLocksDir = path.join(fixtureRoot, "install-e2e", fixture.input.pre_locks_dir);
      const expectedTreeDir = path.join(fixtureRoot, "install-e2e", fixture.expected.tree_dir);
      const expectedLocksDir = path.join(fixtureRoot, "install-e2e", fixture.expected.locks_dir);
      const expectedReportPath = path.join(
        fixtureRoot,
        "install-e2e",
        fixture.expected.report_path,
      );

      await materializeFixtureTree(fs, preTreeDir);
      await materializeFixtureLocks(fs, fixture.input.scope, preLocksDir);

      const bundleFiles = await loadBundledSkillFiles(bundleDir);
      const skill = BundledSkill.fromFiles(
        bundleFiles.map((file) => textSkillFile(file.relPath, file.content)),
      );
      const installer = new SkillInstaller(
        new ToolIdentity(fixture.input.tool_name, fixture.input.tool_version),
      );
      const context = {
        fs,
        clock: new FixedClock(),
        paths,
      };

      const plan = await installer.plan(skill, fixture.input.scope, fixture.input.force, context);
      const planSnapshot = snapshotPlan(plan);

      let applySnapshot: Record<string, unknown>;
      try {
        const report = await installer.apply(skill, plan, context);
        applySnapshot = {
          status: "applied",
          error: null,
          report: snapshotReport(report),
        };
      } catch (error) {
        applySnapshot = {
          status: "blocked",
          error: error instanceof Error ? error.message : String(error),
          report: null,
        };
      }

      expect(await snapshotTree(fs, paths, fixture.input.scope)).toEqual(
        await loadFixtureTree(expectedTreeDir),
      );
      expect(await snapshotLocks(fs, paths, fixture.input.scope)).toEqual(
        await loadFixtureLocks(expectedLocksDir),
      );
      expect({ plan: planSnapshot, apply: applySnapshot }).toEqual(
        await loadFixtureJson(expectedReportPath),
      );
    });
  }
});
