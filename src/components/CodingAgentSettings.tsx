import { useEffect, useState } from "react";
import { RefreshCw } from "lucide-react";
import { api, type CodingAgentPreference, type CodingAgentsReport } from "@/lib/api";
import { agentOptions, describeAgent, describeSelection } from "@/lib/codingAgents";
import { Label } from "@/components/ui/label";
import { Button } from "@/components/ui/button";
import { SelectComponent } from "@/components/ui/select";

/**
 * Which coding agent new chats use: Claude Code, Codex, or whichever is
 * installed (Auto). A resumed chat keeps the agent that started it.
 */
export function CodingAgentSettings() {
  const [report, setReport] = useState<CodingAgentsReport | null>(null);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const load = (refresh: boolean) => {
    setBusy(true);
    api
      .detectCodingAgents(refresh)
      .then((r) => {
        setReport(r);
        setError(null);
      })
      .catch((e) => setError(String(e)))
      .finally(() => setBusy(false));
  };

  useEffect(() => load(false), []);

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between gap-4">
        <div className="space-y-0.5 flex-1">
          <Label>Coding agent</Label>
          <p className="text-caption text-muted-foreground">
            The agent new chats run. Auto uses Claude Code when it's installed and signed in, and Codex otherwise.
            A chat you go back to keeps the agent it started with.
          </p>
        </div>
        <SelectComponent
          className="w-52"
          value={report?.preference ?? "auto"}
          disabled={report === null || busy}
          onValueChange={(value) => {
            setBusy(true);
            api
              .setCodingAgent(value as CodingAgentPreference)
              .then(setReport)
              .catch((e) => setError(String(e)))
              .finally(() => setBusy(false));
          }}
          options={agentOptions(report)}
        />
      </div>
      {report && (
        <div className="rounded-md border border-border p-3 space-y-1.5">
          {report.agents.map((agent) => (
            <div key={agent.id} className="flex items-center justify-between text-caption">
              <span className="font-medium">{agent.name}</span>
              <span className="text-muted-foreground" title={agent.path ?? undefined}>
                {describeAgent(agent)}
              </span>
            </div>
          ))}
          <div className="flex items-center justify-between pt-1">
            <span className="text-caption">{describeSelection(report)}</span>
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => load(true)}>
              <RefreshCw className={busy ? "h-3 w-3 animate-spin" : "h-3 w-3"} />
              <span className="ml-1">Detect again</span>
            </Button>
          </div>
        </div>
      )}
      {error && <p className="text-caption text-destructive">{error}</p>}
    </div>
  );
}
