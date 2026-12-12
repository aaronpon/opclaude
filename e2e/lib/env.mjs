// A throwaway home for one run of the app: Claude Code, Codex, cswap and the
// Telegram plugin's files all point at the stand-ins, so nothing of the real
// user's is read or changed.
import fs from "node:fs";
import path from "node:path";
import { execFileSync } from "node:child_process";

const which = (bin) => execFileSync("sh", ["-c", `command -v ${bin}`]).toString().trim();

export const KEYS = { claude1: "claude-account-1", claude2: "claude-account-2", codex: "codex-account" };
export const TELEGRAM_TOKEN = "777:stand-in-token";
export const TELEGRAM_USER = 4242;

/**
 * Makes the home. `agents` picks which agent CLIs the app's PATH holds
 * ("both", "codex" or "claude"), for the detection cases.
 */
export function makeEnv(root, base, { agents = "both" } = {}) {
  fs.rmSync(root, { recursive: true, force: true });
  const home = path.join(root, "home");
  const work = path.join(root, "work", "app");
  const claudeDir = path.join(home, ".claude");
  const codexHome = path.join(home, ".codex");
  const tgDir = path.join(claudeDir, "channels", "telegram");
  for (const d of [work, claudeDir, codexHome, tgDir, path.join(home, ".local", "share")]) fs.mkdirSync(d, { recursive: true });
  fs.writeFileSync(path.join(work, "a.txt"), "hello\n");

  // Claude Code reads its key through apiKeyHelper, which the cswap stand-in
  // rewrites on a switch, as a real switch changes the login Claude Code uses.
  const keyFile = path.join(root, "active-claude-key");
  fs.writeFileSync(keyFile, KEYS.claude1 + "\n");
  fs.writeFileSync(path.join(claudeDir, "settings.json"), JSON.stringify({ apiKeyHelper: `cat ${keyFile}` }, null, 2));
  fs.writeFileSync(path.join(home, ".claude.json"), JSON.stringify({ hasCompletedOnboarding: true }, null, 2));

  fs.writeFileSync(
    path.join(codexHome, "config.toml"),
    [
      'model = "gpt-5.5"',
      'model_provider = "standin"',
      "",
      "[model_providers.standin]",
      'name = "stand-in"',
      `base_url = "${base}/codex/v1"`,
      'wire_api = "responses"',
      'env_key = "OPENAI_API_KEY"',
      "request_max_retries = 1",
      "stream_max_retries = 1",
      "",
    ].join("\n"),
  );

  fs.writeFileSync(path.join(tgDir, ".env"), `TELEGRAM_BOT_TOKEN=${TELEGRAM_TOKEN}\n`);
  fs.writeFileSync(path.join(tgDir, "access.json"), JSON.stringify({ allowFrom: [String(TELEGRAM_USER)] }));

  const cswapState = path.join(root, "cswap.json");
  fs.writeFileSync(
    cswapState,
    JSON.stringify(
      {
        active: 1,
        accounts: [
          { number: 1, email: "first@example.com", key: KEYS.claude1, pct: 20 },
          { number: 2, email: "second@example.com", key: KEYS.claude2, pct: 5 },
        ],
      },
      null,
      2,
    ),
  );

  // Only the chosen agents on PATH: each in a folder of its own, with node
  const agentDir = path.join(root, "agents");
  fs.mkdirSync(agentDir, { recursive: true });
  fs.symlinkSync(which("node"), path.join(agentDir, "node"));
  if (agents !== "codex") fs.symlinkSync(fs.realpathSync(which("claude")), path.join(agentDir, "claude"));
  if (agents !== "claude") fs.symlinkSync(fs.realpathSync(which("codex")), path.join(agentDir, "codex"));

  const standinBin = path.join(path.dirname(new URL(import.meta.url).pathname), "..", "bin");
  const env = {
    PATH: [path.resolve(standinBin), agentDir, "/usr/local/bin", "/usr/bin", "/bin"].join(":"),
    HOME: home,
    LANG: "C.UTF-8",
    TZ: "UTC",
    XDG_DATA_HOME: path.join(home, ".local", "share"),
    XDG_CONFIG_HOME: path.join(home, ".config"),
    NO_PROXY: "127.0.0.1,localhost",
    no_proxy: "127.0.0.1,localhost",
    ANTHROPIC_BASE_URL: `${base}/anthropic`,
    CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC: "1",
    // Claude Code refuses --dangerously-skip-permissions as root outside a sandbox
    IS_SANDBOX: "1",
    // One retry instead of ten, so a 401 fails in seconds, not minutes
    CLAUDE_CODE_MAX_RETRIES: "1",
    // A switched account's key is read on the next request
    CLAUDE_CODE_API_KEY_HELPER_TTL_MS: "1",
    CODEX_HOME: codexHome,
    OPENAI_API_KEY: KEYS.codex,
    TELEGRAM_API_BASE: `${base}/telegram`,
    CSWAP_STANDIN_STATE: cswapState,
    CSWAP_STANDIN_KEYFILE: keyFile,
  };
  return { root, home, work, claudeDir, codexHome, keyFile, cswapState, env };
}

export const readJson = (p) => JSON.parse(fs.readFileSync(p, "utf8"));
