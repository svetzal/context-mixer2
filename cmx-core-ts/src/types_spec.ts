import { describe, expect, test } from "bun:test";

import {
  defaultCmxConfig,
  defaultLockFile,
  defaultSourcesFile,
  installedArtifactPath,
} from "./types.ts";

describe("type defaults", () => {
  test("provide stable defaults", () => {
    expect(defaultCmxConfig()).toEqual({
      version: 1,
      llm: {
        gateway: "openai",
        model: "gpt-5.4",
      },
      external: [],
      platforms: [],
    });
    expect(defaultSourcesFile()).toEqual({ version: 1, sources: {} });
    expect(defaultLockFile()).toEqual({ version: 1, packages: {} });
  });

  test("derives installed artifact leaf names", () => {
    expect(installedArtifactPath("agent", "reviewer", "/tmp/agents", "md")).toBe(
      "/tmp/agents/reviewer.md",
    );
    expect(installedArtifactPath("skill", "reviewer", "/tmp/skills", "md")).toBe(
      "/tmp/skills/reviewer",
    );
  });
});
