import { describe, expect, test } from "bun:test";
import type { CodingAgentStatus, CodingAgentsReport } from "../src/lib/api";
import { agentOptions, describeAgent, describeSelection } from "../src/lib/codingAgents";

const agent = (over: Partial<CodingAgentStatus>): CodingAgentStatus => ({
  id: "codex",
  name: "Codex",
  installed: true,
  path: "/usr/local/bin/codex",
  source: "path",
  version: "0.177.3",
  minVersion: "0.160.0",
  usable: true,
  signedIn: true,
  ...over,
});

const report = (over: Partial<CodingAgentsReport>): CodingAgentsReport => ({
  agents: [agent({ id: "claude", name: "Claude Code", version: "2.1.346", minVersion: "2.0.0" }), agent({})],
  preference: "auto",
  envOverride: null,
  selected: "claude",
  ...over,
});

describe("describeAgent", () => {
  test("names the version of a ready agent", () => {
    expect(describeAgent(agent({}))).toBe("0.177.3");
  });
  test("says what's missing", () => {
    expect(describeAgent(agent({ installed: false, path: null, version: null, usable: false }))).toBe("Not found");
    expect(describeAgent(agent({ version: "0.99.0", usable: false }))).toBe("0.99.0, needs 0.160.0 or newer");
    expect(describeAgent(agent({ signedIn: false }))).toBe("0.177.3, not signed in");
    expect(describeAgent(agent({ version: null, usable: false }))).toBe("Found, but --version didn't answer");
  });
});

describe("describeSelection", () => {
  test("says which agent new chats use and why", () => {
    expect(describeSelection(report({}))).toBe("New chats use Claude Code (detected).");
    expect(describeSelection(report({ preference: "codex", selected: "codex" }))).toBe("New chats use Codex (chosen).");
    expect(describeSelection(report({ envOverride: "codex", selected: "codex" }))).toBe(
      "New chats use Codex (set by OPCLAUDE_AGENT=codex).",
    );
  });
  test("says when nothing can run", () => {
    expect(describeSelection(report({ selected: null }))).toBe("No coding agent found. Install Claude Code or Codex.");
    expect(describeSelection(report({ preference: "codex", selected: null }))).toBe("Codex isn't installed.");
  });
});

describe("agentOptions", () => {
  test("marks agents that weren't found", () => {
    const r = report({ agents: [agent({ id: "claude", name: "Claude Code" }), agent({ installed: false })] });
    expect(agentOptions(r).map((o) => o.label)).toEqual(["Auto (detect)", "Claude Code", "Codex (not found)"]);
    expect(agentOptions(null).map((o) => o.value)).toEqual(["auto", "claude", "codex"]);
  });
});
