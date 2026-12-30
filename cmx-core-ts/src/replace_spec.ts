import { afterEach, beforeEach, describe, expect, test } from "bun:test";
import {
  chmod,
  lstat,
  mkdir,
  mkdtemp,
  readdir,
  readFile,
  rm,
  stat,
  symlink,
  writeFile,
} from "node:fs/promises";
import os from "node:os";
import path from "node:path";
import { FixedClock } from "../test-support/helpers.ts";
import { ArtifactIdentity, ArtifactInstaller, BundledArtifact } from "./artifact-installer.ts";
import { saveConfig } from "./config.ts";
import { NodeFilesystem } from "./gateway.ts";
import { tmpPath } from "./json-file.ts";
import { ConfigPaths } from "./paths.ts";
import { type Existing, Replacements } from "./replace.ts";
import { BundledSkill, SkillInstaller, ToolIdentity } from "./skill-installer.ts";

/** The real file system, with a write or a rename that fails on one path. */
class FailingFilesystem extends NodeFilesystem {
  public failWriteTo: string | undefined;
  public failNextRenameTo: string | undefined;

  public override async write(targetPath: string, content: string): Promise<void> {
    this.checkWrite(targetPath);
    await super.write(targetPath, content);
  }

  public override async writeBytes(targetPath: string, content: Uint8Array): Promise<void> {
    this.checkWrite(targetPath);
    await super.writeBytes(targetPath, content);
  }

  public override async rename(from: string, to: string): Promise<void> {
    if (to === this.failNextRenameTo) {
      this.failNextRenameTo = undefined;
      throw new Error("injected rename failure");
    }
    await super.rename(from, to);
  }

  private checkWrite(targetPath: string): void {
    if (targetPath === this.failWriteTo) {
      throw new Error("injected write failure");
    }
  }
}

let root: string;
let fs: FailingFilesystem;

beforeEach(async () => {
  root = await mkdtemp(path.join(os.tmpdir(), "cmx-core-ts-replace-"));
  fs = new FailingFilesystem();
});

afterEach(async () => {
  await rm(root, { recursive: true, force: true });
});

/** Every file below `dir` with its content. */
const snapshot = async (dir: string): Promise<Record<string, string>> => {
  const files: Record<string, string> = {};
  for (const entry of await readdir(dir, { recursive: true, withFileTypes: true })) {
    if (entry.isFile()) {
      const file = path.join(entry.parentPath, entry.name);
      files[path.relative(dir, file)] = await readFile(file, "utf8");
    }
  }
  return files;
};

const installSkillOnDisk = async (dir: string): Promise<void> => {
  await mkdir(dir, { recursive: true });
  await writeFile(path.join(dir, "SKILL.md"), "old");
  await writeFile(path.join(dir, "notes.sh"), "mine");
  await chmod(path.join(dir, "notes.sh"), 0o755);
};

const replaceSkill = async (copies: Replacements, live: string, existing: Existing) =>
  await copies.replace(live, existing, async (staging) => {
    await fs.createDirAll(staging);
    await fs.write(path.join(staging, "SKILL.md"), "new");
  });

describe("Replacements", () => {
  test("discard replaces the directory, keep lays the new files over it", async () => {
    const live = path.join(root, "foo");
    await installSkillOnDisk(live);

    const kept = new Replacements(fs);
    await replaceSkill(kept, live, "keep");
    await kept.commit();
    expect(await snapshot(root)).toEqual({ "foo/SKILL.md": "new", "foo/notes.sh": "mine" });
    expect((await stat(path.join(live, "notes.sh"))).mode & 0o111).toBe(0o111);

    const discarded = new Replacements(fs);
    await replaceSkill(discarded, live, "discard");
    await discarded.commit();
    expect(await snapshot(root)).toEqual({ "foo/SKILL.md": "new" });
  });

  for (const step of [".foo.cmx-old", "foo"]) {
    test(`a failed rename to ${step} leaves the previous copy`, async () => {
      const live = path.join(root, "foo");
      await installSkillOnDisk(live);
      const before = await snapshot(root);

      fs.failNextRenameTo = path.join(root, step);
      await expect(replaceSkill(new Replacements(fs), live, "discard")).rejects.toThrow(
        "injected rename failure",
      );

      expect(await snapshot(root)).toEqual(before);
    });
  }

  test("a half-written new copy is removed", async () => {
    const live = path.join(root, "foo");
    fs.failWriteTo = path.join(root, ".foo.cmx-new", "SKILL.md");

    await expect(replaceSkill(new Replacements(fs), live, "keep")).rejects.toThrow(
      "injected write failure",
    );

    expect(await readdir(root)).toEqual([]);
  });

  test("rollback restores the previous copy and removes a fresh one", async () => {
    await installSkillOnDisk(path.join(root, "foo"));
    const before = await snapshot(root);

    const copies = new Replacements(fs);
    await replaceSkill(copies, path.join(root, "foo"), "discard");
    await replaceSkill(copies, path.join(root, "fresh"), "discard");
    await copies.rollback();

    expect(await snapshot(root)).toEqual(before);
    expect(await readdir(root)).toEqual(["foo"]);
  });

  test("rollback puts a removed copy back and commit deletes it", async () => {
    const live = path.join(root, "foo");
    await installSkillOnDisk(live);
    const before = await snapshot(root);

    const undone = new Replacements(fs);
    await undone.remove(live);
    expect(await fs.exists(live)).toBe(false);
    await undone.rollback();
    expect(await snapshot(root)).toEqual(before);

    const done = new Replacements(fs);
    await done.remove(live);
    await done.commit();
    expect(await readdir(root)).toEqual([]);
  });

  test("a crash between the two renames is repaired by the next replacement", async () => {
    await installSkillOnDisk(path.join(root, ".foo.cmx-old"));
    await installSkillOnDisk(path.join(root, ".foo.cmx-new"));

    const copies = new Replacements(fs);
    await replaceSkill(copies, path.join(root, "foo"), "keep");
    await copies.commit();

    expect(await snapshot(root)).toEqual({ "foo/SKILL.md": "new", "foo/notes.sh": "mine" });
  });

  test("one location reached through two paths is written once", async () => {
    const live = path.join(root, "skills", "foo");
    await installSkillOnDisk(live);
    await symlink(path.join(root, "skills"), path.join(root, "linked"));
    const before = await snapshot(path.join(root, "skills"));

    const copies = new Replacements(fs);
    await replaceSkill(copies, live, "discard");
    await replaceSkill(copies, path.join(root, "linked", "foo"), "discard");
    await copies.rollback();

    expect(await snapshot(path.join(root, "skills"))).toEqual(before);
  });

  test("keep follows a linked skill, discard replaces the link", async () => {
    const checkout = path.join(root, "checkout", "foo");
    const live = path.join(root, "skills", "foo");
    await installSkillOnDisk(checkout);
    await mkdir(path.dirname(live));
    await symlink(checkout, live);

    const kept = new Replacements(fs);
    await replaceSkill(kept, live, "keep");
    await kept.commit();
    expect((await lstat(live)).isSymbolicLink()).toBe(true);
    expect(await snapshot(checkout)).toEqual({ "SKILL.md": "new", "notes.sh": "mine" });

    const discarded = new Replacements(fs);
    await replaceSkill(discarded, live, "discard");
    await discarded.commit();
    expect((await lstat(live)).isSymbolicLink()).toBe(false);
    expect(await snapshot(checkout)).toEqual({ "SKILL.md": "new", "notes.sh": "mine" });
  });
});

/** What an installer needs on a machine where Claude and Codex are managed. */
const contextForClaudeAndCodex = async () => {
  const paths = new ConfigPaths({
    configDir: path.join(root, "config"),
    homeDir: root,
    platform: "claude",
    projectRoot: path.join(root, "project"),
  });
  await saveConfig(
    {
      version: 1,
      llm: { gateway: "openai", model: "gpt-5.4" },
      external: [],
      platforms: ["claude", "codex"],
    },
    fs,
    paths,
  );
  return { fs, clock: new FixedClock(), paths };
};

describe("a failed apply", () => {
  for (const kind of ["agent", "skill"] as const) {
    test(`leaves every platform's ${kind} and lock file as they were`, async () => {
      const context = await contextForClaudeAndCodex();
      const { paths } = context;
      const bundle = (body: string) => {
        const markdown = `---\nname: helper\ndescription: Helps\n---\n${body}\n`;
        return kind === "agent"
          ? BundledArtifact.agent(markdown)
          : BundledArtifact.skillMd(markdown);
      };
      const install = async (version: string, body: string, force: boolean) => {
        const installer = new ArtifactInstaller(new ArtifactIdentity("helper", version));
        const plan = await installer.plan(bundle(body), "global", force, context);
        await installer.apply(bundle(body), plan, context);
      };
      await install("1.0.0", "One.", false);
      const before = await snapshot(root);

      const codexLock = paths.withPlatform("codex").lockPath("global");
      for (const failing of [codexLock, paths.sourcesPath()]) {
        for (const force of [false, true]) {
          fs.failWriteTo = tmpPath(failing);
          await expect(install("2.0.0", "Two.", force)).rejects.toThrow("injected write failure");
          expect(await snapshot(root)).toEqual(before);
        }
      }
    });
  }
});

describe("remove", () => {
  const installer = new SkillInstaller(new ToolIdentity("helper", "1.0.0"));
  const installForClaudeAndCodex = async () => {
    const context = await contextForClaudeAndCodex();
    const skill = BundledSkill.singleMd("---\nname: helper\n---\n# Helper\n");
    await installer.apply(skill, await installer.plan(skill, "global", false, context), context);
    return context;
  };

  test("that cannot write a lock file changes nothing", async () => {
    const context = await installForClaudeAndCodex();
    const before = await snapshot(root);

    fs.failWriteTo = tmpPath(context.paths.withPlatform("codex").lockPath("global"));
    await expect(installer.remove("global", context)).rejects.toThrow("injected write failure");

    expect(await snapshot(root)).toEqual(before);
  });

  for (const skills of [".claude/skills", ".agents/skills"]) {
    test(`that cannot move the copy in ${skills} changes nothing`, async () => {
      const context = await installForClaudeAndCodex();
      const before = await snapshot(root);

      fs.failNextRenameTo = path.join(root, skills, ".helper.cmx-old");
      await expect(installer.remove("global", context)).rejects.toThrow("injected rename failure");

      expect(await snapshot(root)).toEqual(before);
    });
  }

  test("deletes a copy that two paths lead to, and leaves no sibling", async () => {
    const context = await installForClaudeAndCodex();
    await rm(path.join(root, ".claude/skills"), { recursive: true });
    await symlink(path.join(root, ".agents/skills"), path.join(root, ".claude/skills"));

    const report = await installer.remove("global", context);

    expect(report.platforms_cleared).toEqual(["claude", "codex"]);
    expect(await readdir(path.join(root, ".agents/skills"))).toEqual([]);
  });
});
