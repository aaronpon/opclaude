import { describe, expect, test } from "bun:test";
import { backgroundTasks, workingLabel } from "./liveActivity";

describe("workingLabel", () => {
  test("a running tool call comes first", () => {
    expect(workingLabel("Reading api.rs", ["Run the build"])).toBe("Reading api.rs");
  });

  test("with no tool call, names the background task being waited for", () => {
    expect(workingLabel(null, ["Run the build"])).toBe("Waiting for Run the build");
    expect(workingLabel(null, ["Run the build", "Start Metro"])).toBe("Waiting for Run the build (+1 more)");
  });

  test("nothing to name leaves the verb", () => {
    expect(workingLabel(null, [])).toBeNull();
  });
});

describe("backgroundTasks", () => {
  const changed = (tasks: any[]) => ({ type: "system", subtype: "background_tasks_changed", tasks });

  test("reads the newest list Claude Code sent", () => {
    const messages = [
      changed([{ task_type: "local_bash", description: "Sleep 40 seconds then echo done, in background" }]),
      { type: "result", subtype: "success" },
    ];
    expect(backgroundTasks(messages)).toEqual(["Sleep 40 seconds then echo done, in background"]);
    expect(backgroundTasks([...messages, changed([])])).toEqual([]);
  });

  test("a process that exited runs nothing", () => {
    const messages = [changed([{ description: "Run the build" }]), { type: "system", subtype: "opcode_process_exited" }];
    expect(backgroundTasks(messages)).toEqual([]);
  });
});
