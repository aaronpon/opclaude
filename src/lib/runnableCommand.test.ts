import { describe, expect, test } from "bun:test";
import { commandFromBlock, inlineBangCommand, runReport, runnableShell } from "./runnableCommand";

describe("runnableShell", () => {
  test("shell languages run, others do not", () => {
    expect(runnableShell("bash")).toBe("bash");
    expect(runnableShell("PowerShell")).toBe("powershell");
    expect(runnableShell("cmd")).toBe("cmd");
    expect(runnableShell("python")).toBeNull();
    expect(runnableShell("")).toBeNull();
    expect(runnableShell(undefined)).toBeNull();
  });
});

describe("commandFromBlock", () => {
  test("plain commands stay as they are", () => {
    expect(commandFromBlock("npm install\nnpm test\n")).toBe("npm install\nnpm test");
  });

  test("prompt characters are removed", () => {
    expect(commandFromBlock("$ cswap add")).toBe("cswap add");
    expect(commandFromBlock("PS C:\\Users\\me> Get-ChildItem")).toBe("Get-ChildItem");
    expect(commandFromBlock("! gcloud auth login")).toBe("gcloud auth login");
  });

  test("output lines after prompted commands are dropped", () => {
    expect(commandFromBlock("$ python --version\nPython 3.12.1\n$ pip --version\npip 24.0")).toBe("python --version\npip --version");
  });
});

describe("inlineBangCommand", () => {
  test("only `! command` suggestions", () => {
    expect(inlineBangCommand("! gcloud auth login")).toBe("gcloud auth login");
    expect(inlineBangCommand("!cswap list")).toBe("cswap list");
    expect(inlineBangCommand("cswap list")).toBeNull();
    expect(inlineBangCommand("!")).toBeNull();
    expect(inlineBangCommand("a != b")).toBeNull();
  });
});

describe("runReport", () => {
  test("names the command, output and exit code", () => {
    expect(runReport("cswap list", "1 you@example.com\n", 0)).toBe(
      "I ran this command:\n```\ncswap list\n```\nOutput:\n```\n1 you@example.com\n```\nExit code 0."
    );
  });

  test("keeps the end of long output, and says when it was stopped", () => {
    const report = runReport("x", "a".repeat(10) + "END", null, 5);
    expect(report).toContain("…aaEND");
    expect(report.endsWith("It was stopped.")).toBe(true);
  });
});
