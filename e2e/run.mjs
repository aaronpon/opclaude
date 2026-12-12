// End-to-end test of opclaude: the real app (debug build) in a virtual
// screen, driven through WebDriver, running the real `claude` and `codex`
// CLIs. Their APIs, Telegram and cswap are stand-ins (standins.mjs,
// bin/cswap), since a test can't use real accounts or make one run out.
//
//   cd e2e && npm install && node run.mjs
//
// Needs: xvfb-run, WebKitWebDriver (webkit2gtk-driver), tauri-driver
// (cargo install tauri-driver), claude and codex on PATH, and the app built
// with `bun run build && cargo build --features custom-protocol` in src-tauri.
import fs from "node:fs";
import path from "node:path";
import { startStandins } from "./standins.mjs";
import { makeEnv, KEYS, readJson } from "./lib/env.mjs";
import { launchApp, sleep } from "./lib/app.mjs";

const APP = path.resolve(process.env.OPCLAUDE_APP ?? new URL("../src-tauri/target/debug/opcode", import.meta.url).pathname);
const ROOT = process.env.E2E_ROOT ?? `/var/tmp/opclaude-e2e-${process.pid}`;
const ARTIFACTS = new URL("./artifacts", import.meta.url).pathname;
fs.rmSync(ARTIFACTS, { recursive: true, force: true });
fs.mkdirSync(ARTIFACTS, { recursive: true });

const results = [];
let current = null;
async function test(name, fn, { app } = {}) {
  if (process.env.E2E_ONLY && !new RegExp(process.env.E2E_ONLY).test(name)) return;
  const started = Date.now();
  process.stdout.write(`… ${name}\n`);
  try {
    const note = await fn();
    results.push({ name, ok: true, note: note ?? "", ms: Date.now() - started });
    process.stdout.write(`✓ ${name}${note ? ` (${note})` : ""}\n`);
  } catch (e) {
    results.push({ name, ok: false, note: e.message.split("\n")[0], ms: Date.now() - started });
    process.stdout.write(`✗ ${name}: ${e.message}\n`);
    const a = app ?? current;
    if (a) {
      const file = path.join(ARTIFACTS, name.replace(/[^\w]+/g, "-") + ".png");
      await a.browser.saveScreenshot(file).catch(() => {});
      fs.writeFileSync(file.replace(/\.png$/, ".txt"), await a.ui.text().catch(() => ""));
      const events = await a.ui.events(started - 30_000).catch(() => []);
      const logs = await a.browser.execute(() => window.__e2eLog ?? []).catch(() => []);
      fs.writeFileSync(file.replace(/\.png$/, ".console.txt"), logs.join("\n"));
      fs.writeFileSync(
        file.replace(/\.png$/, ".events.txt"),
        events
          .map((e) => `${e.at - started}ms ${e.event} ${typeof e.payload === "string" ? e.payload : JSON.stringify(e.payload)}`)
          .join("\n"),
      );
    }
  }
}
const assert = (cond, message) => {
  if (!cond) throw new Error(message);
};
const count = (text, needle) => text.split(needle).length - 1;
/** The screen text after the last time `marker` shows. Long chats drop their
 *  first messages from the page, so counting replies can go down. */
const afterLast = (text, marker) => {
  const at = text.lastIndexOf(marker);
  return at < 0 ? "" : text.slice(at + marker.length);
};

const standins = await startStandins(0);
const base = standins.base;
const keys = (k) => fetch(`${base}/control/keys`, { method: "POST", body: JSON.stringify(k) });
const requests = async () => (await fetch(`${base}/control/requests`)).json();
const tgSend = (text) => fetch(`${base}/control/telegram/send`, { method: "POST", body: JSON.stringify({ text }) });
const tgSent = async () => (await fetch(`${base}/control/telegram/sent`)).json();
async function tgWait(pred, what, timeout = 90_000) {
  const end = Date.now() + timeout;
  while (Date.now() < end) {
    const sent = await tgSent();
    const hit = sent.find(pred);
    if (hit) return { hit, sent };
    await sleep(500);
  }
  throw new Error(`Telegram never got ${what}; it got: ${JSON.stringify((await tgSent()).map((m) => m.text))}`);
}

/** Sets the stand-in cswap's accounts: usage per account and the active one. */
function setAccounts(E, { active, pct }) {
  const state = readJson(E.cswapState);
  if (active) state.active = active;
  for (const a of state.accounts) if (pct?.[a.number] !== undefined) a.pct = pct[a.number];
  fs.writeFileSync(E.cswapState, JSON.stringify(state, null, 2));
  const key = state.accounts.find((a) => a.number === state.active).key;
  fs.writeFileSync(E.keyFile, key + "\n");
}
const cswapLog = (E) => (fs.existsSync(E.cswapState + ".log") ? fs.readFileSync(E.cswapState + ".log", "utf8") : "");

// ---- UI steps ---------------------------------------------------------------
async function openProject(ui) {
  await ui.clickText("Projects");
  await sleep(800);
  // The project's card shows its folder; a chat in the sidebar is also
  // labelled "app", so the card is picked by its path.
  const ok = await ui.browser.execute(() => {
    const visible = [...document.querySelectorAll("button")].filter((b) => b.offsetParent !== null);
    const card = visible.find((b) => b.textContent.includes("/work/app"));
    card?.click();
    // Projects keeps an open project's page: then it is already showing.
    return !!card || visible.some((b) => b.textContent.trim() === "New session");
  });
  assert(ok, "the project app is not listed under Projects");
  await sleep(800);
}
async function newChat(ui) {
  await openProject(ui);
  await ui.clickText("New session");
  // Every open chat keeps its prompt box; only the new chat's is visible.
  await ui.browser.waitUntil(async () => (await ui.browser.$$("textarea").filter((t) => t.isDisplayed())).length > 0, {
    timeout: 10_000,
    timeoutMsg: "the new chat's prompt box did not show",
  });
  await sleep(500);
}
async function send(ui, prompt) {
  const ta = await ui.browser.$$("textarea").filter((t) => t.isDisplayed());
  assert(ta.length, "no prompt box on screen");
  await ta[0].setValue(prompt);
  await ui.browser.keys("Enter");
}
/** Sends a prompt and waits until `reply` shows after it. */
// With `strict`, only the reply under the prompt counts: in a reopened chat
// the earlier turns can still be loading, and add copies of the reply.
async function turn(ui, prompt, reply, timeout = 90_000, strict = false) {
  const before = count(await ui.text(), reply);
  await send(ui, prompt);
  await ui.browser.waitUntil(async () => {
    const text = await ui.text();
    return afterLast(text, prompt).includes(reply) || (!strict && count(text, reply) > before);
  }, {
    timeout,
    timeoutMsg: `"${reply}" did not appear after "${prompt}"`,
  });
}
async function pickAgent(ui, label) {
  await ui.clickText("Settings");
  await ui.waitForText("Coding agent", 10_000);
  await sleep(500);
  const trigger = await ui.browser.$(
    '//label[normalize-space()="Coding agent"]/ancestor::div[contains(@class,"space-y-3")][1]//button[@role="combobox"]',
  );
  await trigger.click();
  const option = await ui.browser.$(`//*[@role="option"][normalize-space()="${label}"]`);
  await option.waitForDisplayed({ timeout: 5_000 });
  await sleep(300);
  try {
    await option.click();
  } catch {
    // The list can still be moving into place: pick by typing instead.
    await ui.browser.keys([...label]);
    await sleep(300);
    await ui.browser.keys("Enter");
  }
  await sleep(800);
}

// ---- Detection: each PATH in an app of its own -------------------------------
for (const [agents, override, expect] of process.env.E2E_SKIP_DETECTION ? [] : [
  ["both", null, "claude"],
  ["codex", null, "codex"],
  ["claude", null, "claude"],
  ["both", "codex", "codex"],
]) {
  const label = override ? `both on PATH, OPCLAUDE_AGENT=${override}` : `${agents === "both" ? "both agents" : `only ${agents}`} on PATH`;
  const E = makeEnv(`${ROOT}-detect-${agents}-${override ?? "auto"}`, base, { agents });
  if (override) E.env.OPCLAUDE_AGENT = override;
  let app;
  try {
    app = await launchApp({ app: APP, env: E.env, port: 4460 });
  } catch (e) {
    results.push({ name: `Detection: ${label}`, ok: false, note: `app did not start: ${e.message}` });
    continue;
  }
  current = app;
  const name = expect === "claude" ? "Claude Code" : "Codex";
  await test(`Detection: ${label} → ${name}`, async () => {
    const r = await app.ui.invoke("detect_coding_agents", { refresh: true });
    assert(r.selected === expect, `selected ${r.selected}, expected ${expect}`);
    for (const a of r.agents) {
      const should = agents === "both" || agents === a.id;
      assert(a.installed === should, `${a.id} installed=${a.installed}`);
      if (should) assert(a.usable && a.signedIn === true, `${a.id} usable=${a.usable} signedIn=${a.signedIn}`);
    }
    if (override) assert(r.envOverride === override, `envOverride ${r.envOverride}`);
    await app.ui.clickText("Settings");
    await app.ui.waitForText(`New chats use ${name} (${override ? `set by OPCLAUDE_AGENT=${override}` : "detected"}).`, 10_000);
    return r.agents.map((a) => `${a.id} ${a.installed ? a.version : "missing"}`).join(", ");
  });
  if (agents !== "both" || override) {
    await test(`Detection: ${label}: a new chat runs ${name}`, async () => {
      await app.ui.invoke("create_project", { path: E.work });
      await newChat(app.ui);
      await turn(app.ui, "say hello", expect === "codex" ? "Hello from stand-in Codex." : "Hello from stand-in Claude");
    });
  }
  await app.close();
  current = null;
}

// ---- One app with both agents and Telegram on (the default) ------------------
const E = makeEnv(ROOT, base, { agents: "both" });
const app = await launchApp({ app: APP, env: E.env, port: 4470 });
current = app;
const ui = app.ui;
await ui.invoke("create_project", { path: E.work });
const claudeReply = (n) => `Hello from stand-in Claude (account ${n === 1 ? KEYS.claude1 : KEYS.claude2}).`;
let codexThread = null;

await test("Claude Code: a chat turn in the window", async () => {
  await newChat(ui);
  await turn(ui, "say hello claude", claudeReply(1));
});

await test("Account switching: switch to account 2 by hand, next turn uses it", async () => {
  const r = await ui.invoke("cswap_switch_to", { account: 2 });
  assert(JSON.stringify(r).includes("account 2"), `switch said ${JSON.stringify(r)}`);
  await turn(ui, "who answers now", claudeReply(2));
  await ui.invoke("cswap_switch_to", { account: 1 });
  await turn(ui, "and now", claudeReply(1));
  return "account 2 answered, then account 1 again";
});

await test("Auto-switch: usage limit in a window chat switches account and continues", async () => {
  setAccounts(E, { active: 1, pct: { 1: 100, 2: 5 } });
  await keys({ [KEYS.claude1]: "limited", [KEYS.claude2]: "ok" });
  const logBefore = cswapLog(E).length;
  const reqBefore = (await requests()).length;
  await send(ui, "keep working");
  // The notice can be on screen for only a moment when the switch is quick.
  let noticed = false;
  await ui.browser.waitUntil(
    async () => {
      const text = await ui.text();
      noticed ||= text.includes("Usage limit reached.");
      const after = (await requests()).slice(reqBefore);
      return after.some((r) => r.key === KEYS.claude2 && r.mode === "ok" && /continue\s*$/.test(r.prompt)) &&
        afterLast(text, "keep working").includes(claudeReply(2));
    },
    { timeout: 90_000, interval: 300, timeoutMsg: "no answer from account 2 after the limit" },
  );
  const after = (await requests()).slice(reqBefore);
  assert(after.some((r) => r.key === KEYS.claude1 && r.mode === "limited"), "account 1 was never asked");
  const log = cswapLog(E).slice(logBefore);
  assert(log.includes("switch --strategy best"), `cswap was not asked to switch: ${log}`);
  assert(readJson(E.cswapState).active === 2, "account 2 is not active");
  return `429 on account 1, switched to 2, "continue" answered by account 2${noticed ? ", notice shown" : ""}`;
});

await test("Auto-switch: expired sign-in in a window chat switches account and continues", async () => {
  setAccounts(E, { active: 2, pct: { 1: 20, 2: 5 } });
  await keys({ [KEYS.claude1]: "ok", [KEYS.claude2]: "expired" });
  const reqBefore = (await requests()).length;
  await send(ui, "more work");
  await ui.waitForText("Sign-in expired.", 90_000);
  await ui.browser.waitUntil(
    async () => (await requests()).slice(reqBefore).some((r) => r.key === KEYS.claude1 && /continue\s*$/.test(r.prompt)),
    { timeout: 90_000, timeoutMsg: "account 1 was never sent \"continue\"" },
  );
  await ui.browser.waitUntil(async () => afterLast(await ui.text(), "more work").includes(claudeReply(1)), {
    timeout: 90_000,
    timeoutMsg: "no answer from account 1 after the expired sign-in",
  });
  assert(readJson(E.cswapState).active === 1, "account 1 is not active");
  await keys({ [KEYS.claude2]: "ok" });
  return "401 on account 2, switched to 1, sent continue";
});

await test("Telegram: a message reaches the Claude chat and the answer comes back", async () => {
  setAccounts(E, { active: 1, pct: { 1: 20, 2: 5 } });
  await keys({ [KEYS.claude1]: "ok" });
  const n = (await tgSent()).length;
  await tgSend("hello from telegram");
  await tgWait((m, i) => i >= n && m.text === claudeReply(1), "Claude's answer");
});

await test("Telegram: usage limit switches account and retries", async () => {
  setAccounts(E, { active: 1, pct: { 1: 100, 2: 5 } });
  await keys({ [KEYS.claude1]: "limited", [KEYS.claude2]: "ok" });
  const n = (await tgSent()).length;
  await tgSend("telegram work");
  await tgWait((m, i) => i >= n && m.text.startsWith("This account hit its usage limit."), "the usage-limit notice");
  const { sent } = await tgWait((m, i) => i >= n && m.text === claudeReply(2), "account 2's answer");
  return sent.slice(n).map((m) => m.text.split("\n")[0]).join(" / ");
});

await test("Telegram: expired sign-in switches account and retries", async () => {
  setAccounts(E, { active: 2, pct: { 1: 20, 2: 5 } });
  await keys({ [KEYS.claude1]: "ok", [KEYS.claude2]: "expired" });
  const n = (await tgSent()).length;
  await tgSend("telegram again");
  await tgWait((m, i) => i >= n && m.text.startsWith("This account's sign-in has expired."), "the expired notice");
  const { sent } = await tgWait((m, i) => i >= n && m.text === claudeReply(1), "account 1's answer");
  await keys({ [KEYS.claude2]: "ok" });
  return sent.slice(n).map((m) => m.text.split("\n")[0]).join(" / ");
});

await test("Codex: pick Codex in Settings and run a chat turn", async () => {
  await pickAgent(ui, "Codex");
  await ui.waitForText("New chats use Codex (chosen).", 10_000);
  // Tool calls are hidden unless this is on.
  await ui.browser.execute(() => {
    const box = document.getElementById("show-tool-calls");
    if (box && !box.checked) box.click();
  });
  assert(await ui.browser.execute(() => document.getElementById("show-tool-calls")?.checked), "could not turn on Show tool calls");
  const since = Date.now();
  await newChat(ui);
  await turn(ui, "say hello codex", "Hello from stand-in Codex.");
  const init = (await ui.outputLines(since)).find((m) => m.type === "system" && m.subtype === "init" && m.agent === "codex");
  assert(init, "no Codex init line");
  codexThread = init.session_id;
  return `thread ${codexThread.slice(0, 8)}`;
});

await test("Codex: a tool call shows as a Bash command", async () => {
  const since = Date.now();
  await turn(ui, "list the files", "Done: I listed the files.");
  const tool = (await ui.outputLines(since)).flatMap((m) => m.message?.content ?? []).find((b) => b.type === "tool_use");
  assert(tool?.name === "Bash" && tool.input.command === "ls", `tool use was ${JSON.stringify(tool)}`);
  const result = (await ui.outputLines(since)).flatMap((m) => m.message?.content ?? []).find((b) => b.type === "tool_result");
  assert(result?.tool_use_id === tool.id && String(result.content).includes("a.txt"), `tool result was ${JSON.stringify(result)}`);
  // The chat draws the call as a collapsed "Bash ls" row.
  await ui.browser.waitUntil(async () => /Bash\s+ls/.test(afterLast(await ui.text(), "list the files")), {
    timeout: 10_000,
    timeoutMsg: "the Bash call is not shown in the chat",
  });
});

await test("Telegram: a message reaches the Codex chat", async () => {
  const n = (await tgSent()).length;
  await tgSend("hello codex from telegram");
  await tgWait((m, i) => i >= n && m.text === "Hello from stand-in Codex.", "Codex's answer");
  await tgSend("/status");
  await tgWait((m, i) => i >= n && m.text.includes("Agent: Codex"), "/status naming Codex");
});

await test("Codex: usage limit waits for Codex's reset, no Claude account switch", async () => {
  await keys({ [KEYS.codex]: "limited" });
  const logBefore = cswapLog(E).length;
  await send(ui, "codex keep going");
  await ui.waitForText("Usage limit reached. Continuing at", 60_000);
  const t = await ui.text();
  assert(t.includes("You’ve hit your usage limit."), "Codex's message is not shown");
  assert(!cswapLog(E).slice(logBefore).includes("switch"), "cswap was asked to switch for a Codex chat");
  await ui.clickText("Cancel");
  await keys({ [KEYS.codex]: "ok" });
  return t.match(/Continuing at [^)]*\)/)?.[0] ?? "";
});

await test("Codex: usage limit from Telegram is reported, not retried on Claude accounts", async () => {
  await keys({ [KEYS.codex]: "limited" });
  const logBefore = cswapLog(E).length;
  const n = (await tgSent()).length;
  await tgSend("codex from telegram while limited");
  await tgWait((m, i) => i >= n && m.text.startsWith("Codex stopped with an error:") && m.text.includes("usage limit"), "Codex's limit error");
  assert(!cswapLog(E).slice(logBefore).includes("switch"), "cswap was asked to switch for a Codex chat");
  await keys({ [KEYS.codex]: "ok" });
});

await test("Codex: expired sign-in shows the error and switches nothing", async () => {
  await keys({ [KEYS.codex]: "expired" });
  const logBefore = cswapLog(E).length;
  await send(ui, "codex with an expired login");
  await ui.waitForText("401 Unauthorized", 60_000);
  await sleep(4000);
  assert(!cswapLog(E).slice(logBefore).includes("switch"), "cswap was asked to switch for a Codex chat");
  await keys({ [KEYS.codex]: "ok" });
});

await test("History: Codex and Claude chats are listed under the project", async () => {
  await openProject(ui);
  await ui.waitForText("say hello codex", 15_000);
  const t = await ui.text();
  assert(t.includes("say hello claude"), "the Claude chat is not listed");
  assert(t.includes("Codex"), "no Codex label");
  const sessions = await ui.invoke("get_project_sessions", { projectId: (await ui.invoke("list_projects")).find((p) => p.path === E.work).id });
  const codex = sessions.filter((s) => s.agent === "codex");
  assert(codex.some((s) => s.id === codexThread), "the Codex thread is not in the project's sessions");
  return `${sessions.length} chats, ${codex.length} Codex`;
});

await test("History: reopen the Codex chat and carry on in the same thread", async () => {
  await openProject(ui);
  await ui.clickText("say hello codex", "p");
  await ui.waitForText("Hello from stand-in Codex.", 15_000);
  const t = await ui.text();
  assert(t.includes("Done: I listed the files."), "the earlier turns are not in the reopened chat");
  const since = Date.now();
  await turn(ui, "one more", "Hello from stand-in Codex.", 90_000, true);
  const init = (await ui.outputLines(since)).find((m) => m.type === "system" && m.subtype === "init");
  assert(init?.session_id === codexThread, `resumed ${init?.session_id}, expected ${codexThread}`);
});

await test("History: reopen the Claude chat and carry on with Claude Code", async () => {
  await openProject(ui);
  await ui.clickText("say hello claude", "p");
  await ui.waitForText(claudeReply(1), 15_000);
  const since = Date.now();
  const before = (await requests()).filter((r) => r.api === "anthropic").length;
  await turn(ui, "back to claude", claudeReply(1), 90_000, true);
  // The chat's Claude Code process may still be running, so look at the
  // turn's result rather than for a new start-up line.
  const result = (await ui.outputLines(since)).find((m) => m.type === "result");
  assert(result && result.agent !== "codex" && result.session_id !== codexThread, "the reopened Claude chat did not run Claude Code");
  const sent = (await requests()).filter((r) => r.api === "anthropic").slice(before);
  assert(sent.some((r) => r.prompt.endsWith("back to claude")), "Claude's API was not sent the prompt");
});

await app.close();
standins.server.close();

const passed = results.filter((r) => r.ok).length;
console.log(`\n${passed}/${results.length} passed`);
for (const r of results) console.log(`${r.ok ? "PASS" : "FAIL"}  ${r.name}${r.note ? ` — ${r.note}` : ""}`);
fs.writeFileSync(path.join(ARTIFACTS, "results.json"), JSON.stringify(results, null, 2));
process.exit(passed === results.length ? 0 : 1);
