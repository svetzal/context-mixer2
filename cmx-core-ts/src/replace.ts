import path from "node:path/posix";

import type { Filesystem } from "./gateway.ts";

/**
 * What happens to files of the previous copy that the new copy does not have.
 *
 * - `discard`: they go. An installed path that is a symlink is itself replaced;
 *   what it points to is not touched.
 * - `keep`: they stay, with the new files laid over them. An installed path that
 *   is a symlink is followed, and stays a symlink.
 */
export type Existing = "discard" | "keep";

interface Swapped {
  live: string;
  /** `live` with the links above it resolved, so two paths to one place match. */
  physical: string;
  hadPrevious: boolean;
}

const hiddenSibling = (live: string, suffix: string): string =>
  path.join(path.dirname(live), `.${path.basename(live)}.${suffix}`);

const stagingPath = (live: string): string => hiddenSibling(live, "cmx-new");
const backupPath = (live: string): string => hiddenSibling(live, "cmx-old");

const remove = async (targetPath: string, fs: Filesystem): Promise<void> => {
  if (await fs.exists(targetPath)) {
    await fs.removeDirAll(targetPath);
  }
};

/** For steps whose failure must not hide the error that is being handled. */
const attempt = async (step: () => Promise<void>): Promise<boolean> => {
  try {
    await step();
    return true;
  } catch {
    return false;
  }
};

/**
 * Clear what an interrupted replacement of `live` left beside it. A previous
 * copy that was aside when `live` itself was missing is put back first.
 */
export const settleLeftovers = async (live: string, fs: Filesystem): Promise<void> => {
  await remove(stagingPath(live), fs);
  const backup = backupPath(live);
  if ((await fs.exists(backup)) && !(await fs.exists(live))) {
    await fs.rename(backup, live);
    return;
  }
  await remove(backup, fs);
};

/** Delete what an interrupted replacement of `live` left, putting nothing back. */
export const discardLeftovers = async (live: string, fs: Filesystem): Promise<void> => {
  await remove(stagingPath(live), fs);
  await remove(backupPath(live), fs);
};

/**
 * Copies of agent files or skill directories put in place together.
 *
 * Each new copy is written completely to a hidden sibling and then swapped in
 * with two renames: the old copy aside, the new one in. The old copy stays
 * aside until `commit`; `rollback` puts it back. See SPEC.md section 9.1.
 */
export class Replacements {
  private readonly fs: Filesystem;
  private swapped: Swapped[] = [];

  public constructor(fs: Filesystem) {
    this.fs = fs;
  }

  /**
   * Put a new copy at `live`. `write` creates it at the staging path it is
   * given; when it throws, `live` is untouched.
   */
  public async replace(
    live: string,
    existing: Existing,
    write: (staging: string) => Promise<void>,
  ): Promise<void> {
    const fs = this.fs;
    await fs.createDirAll(path.dirname(live));
    const target = await this.targetPath(live, existing);
    const physical = await physicalPath(target, fs);
    if (this.swapped.some((copy) => copy.physical === physical)) {
      return;
    }
    await settleLeftovers(target, fs);

    const staging = stagingPath(target);
    const backup = backupPath(target);
    const hadPrevious = await fs.exists(target);
    try {
      if (existing === "keep" && (await fs.isDirectory(target))) {
        await copyTree(target, staging, fs);
      }
      await write(staging);
      if (hadPrevious) {
        await fs.rename(target, backup);
      }
      await fs.rename(staging, target);
    } catch (error) {
      await attempt(() => remove(staging, fs));
      if (
        hadPrevious &&
        !(await fs.exists(target)) &&
        !(await attempt(() => fs.rename(backup, target)))
      ) {
        throw new Error(
          `${error instanceof Error ? error.message : String(error)}. The previous copy could not be put back either; it is in ${backup} and the next install restores it`,
          { cause: error },
        );
      }
      throw error;
    }
    this.swapped.push({ live: target, physical, hadPrevious });
  }

  /**
   * Take away the copy at `live`. It waits in its backup path until `commit`
   * deletes it, and `rollback` puts it back. A second path to a location that
   * is already gone is not an error.
   */
  public async remove(live: string): Promise<void> {
    const fs = this.fs;
    if (!(await fs.exists(live))) {
      return;
    }
    const physical = await physicalPath(live, fs);
    await settleLeftovers(live, fs);
    await fs.rename(live, backupPath(live));
    this.swapped.push({ live, physical, hadPrevious: true });
  }

  /**
   * Keep the new copies and delete the previous ones. A previous copy that
   * cannot be deleted is not an error: it stays hidden until the next
   * replacement of the same path deletes it.
   */
  public async commit(): Promise<void> {
    for (const { live, hadPrevious } of this.swapped.splice(0)) {
      if (hadPrevious) {
        await attempt(() => remove(backupPath(live), this.fs));
      }
    }
  }

  /** Put every previous copy back. Never throws: it runs while handling an error. */
  public async rollback(): Promise<void> {
    const fs = this.fs;
    for (const { live, hadPrevious } of this.swapped.splice(0).reverse()) {
      const staging = stagingPath(live);
      await attempt(() => fs.rename(live, staging));
      if (hadPrevious && !(await attempt(() => fs.rename(backupPath(live), live)))) {
        await attempt(() => fs.rename(staging, live));
      }
      await attempt(() => remove(staging, fs));
    }
  }

  /** `live`, or what it links to when the previous copy is kept. */
  private async targetPath(live: string, existing: Existing): Promise<string> {
    const fs = this.fs;
    if (existing === "discard" || fs.canonicalize === undefined || !(await fs.exists(live))) {
      return live;
    }
    const resolved = await fs.canonicalize(live);
    return resolved === (await physicalPath(live, fs)) ? live : resolved;
  }
}

/** `live` with every link above it resolved. Its directory exists. */
const physicalPath = async (live: string, fs: Filesystem): Promise<string> =>
  fs.canonicalize === undefined
    ? live
    : path.join(await fs.canonicalize(path.dirname(live)), path.basename(live));

/** Copy a whole directory, hidden and generated files included. */
const copyTree = async (from: string, to: string, fs: Filesystem): Promise<void> => {
  await fs.createDirAll(to);
  for (const entry of await fs.listDir(from)) {
    const source = path.join(from, entry.fileName);
    const dest = path.join(to, entry.fileName);
    if (await fs.isDirectory(source)) {
      await copyTree(source, dest, fs);
    } else if (fs.copyFile !== undefined) {
      await fs.copyFile(source, dest);
    } else {
      await fs.writeBytes(dest, await fs.read(source));
    }
  }
};
