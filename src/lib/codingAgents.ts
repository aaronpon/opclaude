import type { CodingAgentPreference, CodingAgentStatus, CodingAgentsReport } from "./api";

/** One line on what detection found for an agent, for Settings. */
export function describeAgent(agent: CodingAgentStatus): string {
  if (!agent.installed) return "Not found";
  const version = agent.version ? `${agent.version}` : "version unknown";
  if (!agent.usable) {
    return agent.version
      ? `${version}, needs ${agent.minVersion} or newer`
      : "Found, but --version didn't answer";
  }
  if (agent.signedIn === false) return `${version}, not signed in`;
  return version;
}

/** What new chats will use, in words. */
export function describeSelection(report: CodingAgentsReport): string {
  const selected = report.agents.find((a) => a.id === report.selected);
  if (!selected) {
    return report.preference === "auto"
      ? "No coding agent found. Install Claude Code or Codex."
      : `${nameFor(report.preference)} isn't installed.`;
  }
  const how = report.envOverride
    ? `set by OPCLAUDE_AGENT=${report.envOverride}`
    : report.preference === "auto"
      ? "detected"
      : "chosen";
  return `New chats use ${selected.name} (${how}).`;
}

export function nameFor(preference: CodingAgentPreference): string {
  switch (preference) {
    case "claude":
      return "Claude Code";
    case "codex":
      return "Codex";
    default:
      return "Auto";
  }
}

/** The options for the picker: Auto, then each agent with what was found. */
export function agentOptions(report: CodingAgentsReport | null): { value: CodingAgentPreference; label: string }[] {
  const options: { value: CodingAgentPreference; label: string }[] = [{ value: "auto", label: "Auto (detect)" }];
  for (const id of ["claude", "codex"] as const) {
    const agent = report?.agents.find((a) => a.id === id);
    options.push({ value: id, label: agent && !agent.installed ? `${nameFor(id)} (not found)` : nameFor(id) });
  }
  return options;
}
