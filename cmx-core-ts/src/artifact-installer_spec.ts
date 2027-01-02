import { describe, expect, test } from "bun:test";
import path from "node:path/posix";
import { FixedClock, makeTempFilesystem } from "../test-support/helpers.ts";
import { markdownToCodexToml } from "./agent.ts";
import { ArtifactIdentity, ArtifactInstaller, BundledArtifact } from "./artifact-installer.ts";
import { loadSources, saveConfig } from "./config.ts";
import { reconcileDocumentVersion } from "./frontmatter.ts";
import { loadLockFile } from "./lockfile.ts";
import { defaultCmxConfig } from "./types.ts";

describe("ArtifactInstaller", () => {
  for (const kind of ["agent", "skill"] as const) {
    test(`explicit Codex ${kind} keeps preview, drift, and newer-version guards`, async () => {
      const fixture = await makeTempFilesystem();
      try {
        await saveConfig(
          {
            version: 1,
            llm: { gateway: "openai", model: "gpt-5.4" },
            external: [],
            platforms: ["claude"],
          },
          fixture.fs,
          fixture.paths,
        );
        const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
        const bundle =
          kind === "agent"
            ? BundledArtifact.agent("---\nname: helper\ndescription: Helps\n---\nBe helpful.\n")
            : BundledArtifact.skillMd("---\nname: helper\ndescription: Helps\n---\n# Helper\n");
        const newer = new ArtifactInstaller(new ArtifactIdentity("helper", "2.0.0"));
        const first = await newer.planForPlatform(bundle, "global", false, "codex", context);
        const dest = fixture.paths
          .withPlatform("codex")
          .installedArtifactPath(kind, "helper", "global");
        expect(dest).not.toBeNull();
        expect(await fixture.fs.exists(dest ?? "")).toBe(false);
        await expect(
          newer.apply(
            kind === "agent"
              ? BundledArtifact.agent("---\nname: helper\ndescription: Helps\n---\nChanged.\n")
              : BundledArtifact.skillMd("---\nname: helper\ndescription: Helps\n---\n# Changed\n"),
            first,
            context,
          ),
        ).rejects.toThrow();
        expect(await fixture.fs.exists(dest ?? "")).toBe(false);
        await newer.apply(bundle, first, context);
        const current = await newer.planForPlatform(bundle, "global", false, "codex", context);
        expect(current.plan.targets[0]?.action.kind).toBe("skip");
        const older = new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0"));
        const blocked = await older.planForPlatform(bundle, "global", false, "codex", context);
        expect(blocked.plan.targets[0]?.action.kind).toBe("refuse-newer");
        await expect(older.apply(bundle, blocked, context)).rejects.toThrow();
        const file = kind === "agent" ? (dest ?? "") : `${dest}/SKILL.md`;
        await fixture.fs.write(file, "edited locally");
        const drifted = await newer.planForPlatform(bundle, "global", false, "codex", context);
        expect(drifted.plan.targets[0]?.action.kind).toBe("drifted-skip");
        await newer.apply(bundle, drifted, context);
        expect(await fixture.fs.readText(file)).toBe("edited locally");
      } finally {
        await fixture.cleanup();
      }
    });
  }

  for (const platform of ["claude", "codex"] as const) {
    test(`an untracked ${platform} agent that declares a newer version is guarded`, async () => {
      const fixture = await makeTempFilesystem();
      try {
        const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
        const markdown = "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n";
        const bundle = BundledArtifact.agent(markdown);
        const paths = fixture.paths.withPlatform(platform);
        const dest = paths.installedArtifactPath("agent", "helper", "global") ?? "";
        const source = reconcileDocumentVersion(markdown, "3.0.0");
        await fixture.fs.createDirAll(path.dirname(dest));
        await fixture.fs.write(
          dest,
          platform === "codex" ? markdownToCodexToml(source, "helper") : source,
        );
        const actionOf = async (version: string, force: boolean) => {
          const installer = new ArtifactInstaller(new ArtifactIdentity("helper", version));
          const plan = await installer.planForPlatform(bundle, "global", force, platform, context);
          return plan.plan.targets[0]?.action;
        };

        expect(await actionOf("2.0.0", false)).toEqual({
          kind: "refuse-newer",
          installed: "3.0.0",
        });
        expect(await actionOf("2.0.0", true)).toEqual({ kind: "downgrade", from: "3.0.0" });
        expect(await actionOf("3.0.0", false)).toEqual({ kind: "install" });
      } finally {
        await fixture.cleanup();
      }
    });
  }

  for (const kind of ["agent", "skill"] as const) {
    test(`the entry of the other kind with the same name does not decide for a new ${kind}`, async () => {
      const fixture = await makeTempFilesystem();
      try {
        const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
        const markdown = "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n";
        const bundles = {
          agent: BundledArtifact.agent(markdown),
          skill: BundledArtifact.skillMd(markdown),
        };
        const other = kind === "agent" ? "skill" : "agent";
        const newer = new ArtifactInstaller(new ArtifactIdentity("helper", "5.0.0"));
        await newer.apply(
          bundles[other],
          await newer.plan(bundles[other], "global", false, context),
          context,
        );

        const older = new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0"));
        const plan = await older.plan(bundles[kind], "global", false, context);

        expect(plan.plan.targets[0]?.action).toEqual({ kind: "install" });
      } finally {
        await fixture.cleanup();
      }
    });
  }

  test("an untracked skill whose SKILL.md cannot be read is installed over", async () => {
    const notUtf8 = new Uint8Array([
      ...new TextEncoder().encode("---\nversion: 9.0.0\n---\n"),
      0xff,
    ]);
    for (const skillMd of [notUtf8, undefined]) {
      const fixture = await makeTempFilesystem();
      try {
        const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
        const dest = fixture.paths.installedArtifactPath("skill", "helper", "global") ?? "";
        await fixture.fs.createDirAll(dest);
        if (skillMd !== undefined) await fixture.fs.writeBytes(`${dest}/SKILL.md`, skillMd);
        const plan = await new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0")).plan(
          BundledArtifact.skillMd("---\nname: helper\n---\n# Helper\n"),
          "global",
          false,
          context,
        );
        expect(plan.plan.targets[0]?.action).toEqual({ kind: "install" });
      } finally {
        await fixture.cleanup();
      }
    }
  });

  for (const kind of ["agent", "skill"] as const) {
    describe(`registering the source of a bundled ${kind}`, () => {
      const markdown = "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n";
      const bundle =
        kind === "agent" ? BundledArtifact.agent(markdown) : BundledArtifact.skillMd(markdown);
      const installer = new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0"));

      test("records the same timestamp everywhere, whatever the precision of the clock", async () => {
        const fixture = await makeTempFilesystem();
        try {
          const clock = { now: () => new Date("2026-07-05T12:00:00.123Z") };
          const context = { fs: fixture.fs, clock, paths: fixture.paths };
          await saveConfig(
            { ...defaultCmxConfig(), platforms: ["claude"] },
            fixture.fs,
            fixture.paths,
          );
          await installer.apply(
            bundle,
            await installer.plan(bundle, "global", false, context),
            context,
          );

          const lock = await loadLockFile("global", fixture.fs, fixture.paths);
          const sources = await loadSources(fixture.fs, fixture.paths);
          expect(lock.packages.helper?.installed_at).toBe("2026-07-05T12:00:00+00:00");
          expect(sources.sources["bundled:helper"]?.last_updated).toBe("2026-07-05T12:00:00+00:00");
        } finally {
          await fixture.cleanup();
        }
      });

      for (const managedAtApply of [true, false]) {
        test(`follows the config at apply time (managed: ${managedAtApply})`, async () => {
          const fixture = await makeTempFilesystem();
          try {
            const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
            const saveManaged = (managed: boolean) =>
              saveConfig(
                { ...defaultCmxConfig(), platforms: managed ? ["claude"] : [] },
                fixture.fs,
                fixture.paths,
              );
            await saveManaged(!managedAtApply);
            const plan = await installer.plan(bundle, "global", false, context);
            await saveManaged(managedAtApply);

            const { report } = await installer.apply(bundle, plan, context);

            expect(report.source_registered).toBe(managedAtApply);
            const { sources } = await loadSources(fixture.fs, fixture.paths);
            expect("bundled:helper" in sources).toBe(managedAtApply);
          } finally {
            await fixture.cleanup();
          }
        });
      }
    });
  }

  test("writes a Codex TOML agent and tracks it", async () => {
    const fixture = await makeTempFilesystem();
    try {
      await saveConfig(
        {
          version: 1,
          llm: { gateway: "openai", model: "gpt-5.4" },
          external: [],
          platforms: ["codex"],
        },
        fixture.fs,
        fixture.paths,
      );
      const context = { fs: fixture.fs, clock: new FixedClock(), paths: fixture.paths };
      const bundle = BundledArtifact.agent(
        "---\nname: helper\ndescription: Helps\n---\nBe helpful.\n",
      );
      const installer = new ArtifactInstaller(new ArtifactIdentity("helper", "1.0.0"));
      const plan = await installer.plan(bundle, "global", false, context);
      const result = await installer.apply(bundle, plan, context);

      expect(result.kind).toBe("agent");
      const codexPath = fixture.paths
        .withPlatform("codex")
        .installedArtifactPath("agent", "helper", "global");
      expect(codexPath).not.toBeNull();
      expect(await fixture.fs.readText(codexPath ?? "")).toContain(
        'developer_instructions = "Be helpful."',
      );
    } finally {
      await fixture.cleanup();
    }
  });
});
