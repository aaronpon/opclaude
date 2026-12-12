# End-to-end tests

`run.mjs` drives the real opclaude app (the debug build) through WebDriver,
with the real `claude` and `codex` command-line tools. Nothing leaves the
machine: the services behind them are stand-ins served by `standins.mjs`.

| Real | Stand-in |
| --- | --- |
| opclaude app, `claude`, `codex` | Claude API, Codex (Responses) API, Telegram Bot API, `cswap` |

The stand-ins can make any account hit its usage limit (HTTP 429) or have
its sign-in expire (HTTP 401), so the account-switching paths run the same
way they would against the real services. `bin/cswap` keeps a small account
list; switching writes the active account's key where Claude Code's
`apiKeyHelper` reads it.

## What it covers

- Agent detection: both agents, only Codex, only Claude Code, and
  `OPCLAUDE_AGENT=codex`, each with a chat that runs the chosen agent.
- A Claude Code turn; switching accounts by hand.
- Auto-switch when a usage limit is hit or a sign-in expires, in the window
  and from Telegram.
- Codex: picking it in Settings, a turn, a tool call, Telegram, a usage limit
  (waits for Codex's reset, no Claude account switch) and an expired sign-in.
- History: both chats listed, and each reopened and continued with its agent.

## Running it

Linux only (WebKitGTK's WebDriver). Once:

```sh
sudo apt install webkit2gtk-driver xvfb
cargo install tauri-driver
cd e2e && npm install
```

Then build the app and run:

```sh
bun run build && (cd src-tauri && cargo build --features custom-protocol)
cd e2e && node run.mjs
```

`claude` and `codex` must be installed. Each run uses its own home folder
under `/var/tmp`, so your own sign-ins and settings are never touched.
`E2E_SKIP_DETECTION=1` skips the detection cases, which each start the app
again. Screenshots, screen text and events of failed cases go to
`e2e/artifacts/`.
