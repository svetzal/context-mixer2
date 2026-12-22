import { describe, expect, test } from "bun:test";

import { platformInstallSubpath } from "./platform.ts";

describe("platform helpers", () => {
  test("covers scope-divergent skill paths", () => {
    expect(platformInstallSubpath("amp", "skill", "global")).toBe(".config/agents/skills");
    expect(platformInstallSubpath("amp", "skill", "local")).toBe(".agents/skills");
    expect(platformInstallSubpath("hermes", "skill", "global")).toBe(".hermes/skills");
    expect(platformInstallSubpath("copilot", "agent", "global")).toBe(".copilot/agents");
    expect(platformInstallSubpath("copilot", "agent", "local")).toBe(".github/agents");
    expect(platformInstallSubpath("windsurf", "agent", "global")).toBe(".codeium/windsurf/agents");
    expect(platformInstallSubpath("opencode", "agent", "local")).toBe(".opencode/agent");
    expect(platformInstallSubpath("codex", "agent", "global")).toBe(".codex/agents");
    expect(platformInstallSubpath("pi", "agent", "global")).toBeNull();
  });
});
