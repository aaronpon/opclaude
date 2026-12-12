// Starts the real app under tauri-driver (WebKitWebDriver) in a virtual
// screen, and helpers to call its backend and watch its events from inside
// the app's own webview.
import { spawn } from "node:child_process";
import { remote } from "webdriverio";

const sleep = (ms) => new Promise((r) => setTimeout(r, ms));

export async function launchApp({ app, env, port = 4444 }) {
  // xvfb-run gives the app a screen; tauri-driver starts the app itself
  const driver = spawn("xvfb-run", ["-a", "tauri-driver", "--port", String(port), "--native-port", String(port + 1)], {
    env: { ...env, PATH: `${env.PATH}:${process.env.HOME}/.cargo/bin` },
    stdio: ["ignore", "pipe", "pipe"],
    detached: true,
  });
  let log = "";
  driver.stdout.on("data", (d) => (log += d));
  driver.stderr.on("data", (d) => (log += d));
  for (let i = 0; i < 50; i++) {
    try {
      await fetch(`http://127.0.0.1:${port}/status`);
      break;
    } catch {
      await sleep(200);
    }
  }
  const browser = await remote({
    hostname: "127.0.0.1",
    port,
    logLevel: "error",
    capabilities: { "wdio:enforceWebDriverClassic": true, "tauri:options": { application: app } },
  });
  await browser.waitUntil(() => browser.execute(() => !!window.__TAURI_INTERNALS__ && document.body.innerText.length > 20), {
    timeout: 30_000,
  });
  // Keep the page's console, for the notes on a failed case
  await browser.execute(() => {
    window.__e2eLog = [];
    for (const level of ["log", "warn", "error"]) {
      const original = console[level];
      console[level] = (...args) => {
        const text = args.map((a) => (typeof a === "string" ? a : (() => { try { return JSON.stringify(a); } catch { return String(a); } })())).join(" ");
        window.__e2eLog.push(`${Math.round(performance.now())} ${level} ${text.slice(0, 300)}`);
        if (window.__e2eLog.length > 2000) window.__e2eLog.splice(0, 500);
        original(...args);
      };
    }
  });
  const ui = new AppUi(browser);
  await ui.watch(["claude-output", "claude-complete", "claude-error", "telegram-chat"]);
  return {
    browser,
    ui,
    log: () => log,
    async close() {
      await browser.deleteSession().catch(() => {});
      try {
        process.kill(-driver.pid, "SIGTERM");
      } catch {}
      await sleep(500);
    },
  };
}

export class AppUi {
  constructor(browser) {
    this.browser = browser;
  }

  /** Calls a backend command the way the app's own frontend does. */
  async invoke(cmd, args = {}) {
    const r = await this.browser.executeAsync(
      (cmd, args, done) =>
        window.__TAURI_INTERNALS__.invoke(cmd, args).then(
          (ok) => done({ ok }),
          (err) => done({ err: String(err) }),
        ),
      cmd,
      args,
    );
    if ("err" in r) throw new Error(`${cmd}: ${r.err}`);
    return r.ok;
  }

  /** Records every payload of these app events. */
  async watch(events) {
    await this.browser.execute((events) => {
      window.__e2e = window.__e2e ?? [];
      for (const event of events) {
        const handler = window.__TAURI_INTERNALS__.transformCallback((e) => window.__e2e.push({ event: e.event, payload: e.payload, at: Date.now() }));
        window.__TAURI_INTERNALS__.invoke("plugin:event|listen", { event, target: { kind: "Any" }, handler });
      }
    }, events);
  }

  async events(since = 0) {
    return (await this.browser.execute(() => window.__e2e ?? [])).filter((e) => e.at >= since);
  }

  /** The parsed stream-json lines the app emitted since `since`. */
  async outputLines(since = 0) {
    return (await this.events(since))
      .filter((e) => e.event === "claude-output")
      .map((e) => {
        try {
          return JSON.parse(e.payload);
        } catch {
          return null;
        }
      })
      .filter(Boolean);
  }

  async text() {
    return this.browser.execute(() => document.body.innerText);
  }

  async waitForText(needle, timeout = 60_000) {
    await this.browser.waitUntil(async () => (await this.text()).includes(needle), {
      timeout,
      timeoutMsg: `"${needle}" did not appear`,
    });
  }

  /** Clicks the first visible element whose own text is `label`. */
  async clickText(label, selector = "button, a, [role=button], [role=tab], div, span, p") {
    const ok = await this.browser.execute(
      (label, selector) => {
        const all = [...document.querySelectorAll(selector)].filter(
          (el) => el.offsetParent !== null && el.textContent.trim() === label,
        );
        // The innermost match is the one the user sees
        const el = all.find((e) => ![...e.querySelectorAll("*")].some((c) => all.includes(c))) ?? all[0];
        if (!el) return false;
        (el.closest("button, a, [role=button], [role=tab]") ?? el).click();
        return true;
      },
      label,
      selector,
    );
    if (!ok) throw new Error(`nothing to click labelled "${label}"`);
  }
}

export { sleep };
