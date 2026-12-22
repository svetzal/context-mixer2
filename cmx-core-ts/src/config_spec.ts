import { describe, expect, test } from "bun:test";

import { resolveLocalPath } from "./config.ts";

describe("config", () => {
  test("resolves local and git source paths", () => {
    expect(resolveLocalPath({ type: "local", path: "/tmp/source" })).toBe("/tmp/source");
    expect(resolveLocalPath({ type: "git", local_clone: "/tmp/clone" })).toBe("/tmp/clone");
    expect(() => resolveLocalPath({ type: "local" })).toThrow(
      "Local source has no path configured",
    );
  });
});
