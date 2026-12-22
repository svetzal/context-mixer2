import { describe, expect, test } from "bun:test";

import { ConfigPaths } from "./paths.ts";

describe("ConfigPaths", () => {
  const paths = new ConfigPaths({
    configDir: "/home/testuser/.config/context-mixer",
    homeDir: "/home/testuser",
    platform: "copilot",
    projectRoot: "/project",
  });

  test("derives config file locations", () => {
    expect(paths.sourcesPath()).toBe("/home/testuser/.config/context-mixer/sources.json");
    expect(paths.gitClonesDir()).toBe("/home/testuser/.config/context-mixer/sources");
    expect(paths.configPath()).toBe("/home/testuser/.config/context-mixer/config.json");
    expect(paths.defaultArtifactHome()).toBe("/home/testuser/.config/context-mixer/home");
    expect(paths.setsPath("global")).toBe("/home/testuser/.config/context-mixer/sets.json");
    expect(paths.setsPath("local")).toBe("/project/.context-mixer/sets.json");
  });

  test("derives scope-aware lock and install paths", () => {
    expect(paths.lockPath("global")).toBe(
      "/home/testuser/.config/context-mixer/cmx-lock-copilot.json",
    );
    expect(paths.lockPath("local")).toBe("/project/.context-mixer/cmx-lock-copilot.json");
    expect(paths.installDir("skill", "global")).toBe("/home/testuser/.copilot/skills");
    expect(paths.installDir("skill", "local")).toBe("/project/.github/skills");
    expect(paths.installedArtifactPath("skill", "fixture-tool", "global")).toBe(
      "/home/testuser/.copilot/skills/fixture-tool",
    );
  });

  test("rejects unsupported artifact kinds", () => {
    const piPaths = paths.withPlatform("pi");
    expect(() => piPaths.requireInstallDir("agent", "global")).toThrow(
      "The pi platform does not support agents.",
    );
    expect(() => piPaths.ensureSupports("agent")).toThrow(
      "The pi platform does not support agents.",
    );
  });
});
