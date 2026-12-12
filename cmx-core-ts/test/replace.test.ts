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

import { ArtifactIdentity, ArtifactInstaller, BundledArtifact } from "../src/artifact-installer.ts";
import { saveConfig } from "../src/config.ts";
import { NodeFilesystem } from "../src/gateway.ts";
import { tmpPath } from "../src/json-file.ts";
import { ConfigPaths } from "../src/paths.ts";
import { type Existing, Replacements } from "../src/replace.ts";
import { FixedClock } from "./helpers.ts";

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

describe("a failed apply", () => {
  for (const kind of ["agent", "skill"] as const) {
    test(`leaves every platform's ${kind} and lock file as they were`, async () => {
      const paths = new ConfigPaths({
        configDir: path.join(root, "config"),
        homeDir: root,
        platform: "claude",
        projectRoot: path.join(root, "project"),
      });
      const context = { fs, clock: new FixedClock(), paths };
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
