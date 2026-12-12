# opclaude

A desktop app for [Claude Code](https://docs.claude.com/en/docs/claude-code/overview) that looks and feels like the Claude app. It's built for people who run several chats at once and switch between Claude accounts with [claude-swap](https://github.com/realiti4/claude-swap).

> [!NOTE]
> opclaude is an unofficial, independent project. It is not made by, endorsed by or affiliated with Anthropic. Claude is a trademark of Anthropic, PBC. opclaude is a fork of [opcode](https://github.com/winfunc/opcode) by Asterisk.

![A chat in opclaude](docs/screenshots/chat.png)

## Download

Get the latest build from **[Releases](https://github.com/aaronpon/opclaude/releases/latest)**:

| System | File |
|---|---|
| Windows 10/11 | `opclaude_<version>_x64-setup.exe` (installer) or `opclaude_<version>_x64_portable.exe` |
| macOS (Apple Silicon) | `opclaude_<version>_aarch64.dmg` |
| macOS (Intel) | `opclaude_<version>_x64.dmg` |
| Linux | `.AppImage`, `.deb` or `.rpm` |

The release workflow builds the macOS and Linux files. If a release doesn't have them yet, [build from source](#build-from-source).

The builds aren't code-signed. On Windows, SmartScreen asks you to confirm: choose **More info → Run anyway**. On macOS, open the app the first time with **right-click → Open**.

### What you need

- **Claude Code** (`claude`) or **Codex** (`codex`), installed and logged in. opclaude finds whichever is installed.
- **claude-swap** (optional), for the account features: `uv tool install claude-swap`, then `cswap add` for each account. See [its README](https://github.com/realiti4/claude-swap#installation).

## What it does

- **Claude-app layout.** Your open chats are listed in a sidebar, each chat sits in one centred column, and the prompt box is a single line. The model, effort and permission mode are under the prompt box.
- **Claude Code or Codex.** opclaude detects which agent CLIs are installed (on your PATH or in the usual install folders), checks their version and whether they're signed in, and starts new chats with Claude Code, or with Codex when Claude Code isn't ready. Pick one yourself under **Settings → General → Coding agent**, or set `OPCLAUDE_AGENT=claude` or `OPCLAUDE_AGENT=codex`. A chat you go back to keeps the agent it started with. Codex chats run `codex exec --json` for each prompt; the account, usage, Telegram and Remote Control features are for Claude Code chats.
- **Several chats at once.** Each chat runs its own Claude Code process. A spinner in the sidebar shows which chats are working.
- **See what Claude is doing.** One line names the current step ("Running the tests…", "Editing weather.py…"). A terminal icon shows shells and terminals Claude left running in the background. Tool calls and thinking stay hidden unless you turn them on in Settings.
- **Accounts and usage (claude-swap).** The status bar shows the active account's 5-hour and 7-day usage. opclaude can run `cswap auto`, which moves to another account before the current one runs out.
- **Continue after usage limits.** When a reply stops on a usage limit, opclaude switches to an account with room and carries on. If no account has room, it waits for the limit to reset and continues then. You can always choose **Continue now** or **Cancel**.
- **Remote Control.** Each open chat's project gets a `claude remote-control` session, so you can pick it up from your phone.
- **Telegram.** You can message a Telegram bot to talk to your current chat. The bot also understands `/status`, `/accounts`, `/switch` and `/stop`.
- **Run suggested commands.** Shell code blocks in Claude's replies, and the `! command` lines Claude asks you to type, get a **Run** button. The command runs in the chat's folder without opening a terminal. Its output appears under the block, and you can type input for it, stop it, or add the result to your prompt. A second button opens it in a real terminal window, for programs that need one.
- **Links open in your browser.** Clicking a link never takes over the app window.
- **Inherited from opcode.** Projects and session history, agents, MCP servers, CLAUDE.md editing, a usage dashboard and checkpoints.

![Claude working on a task](docs/screenshots/working.png)

![Running a suggested command](docs/screenshots/run.png)

![Settings](docs/screenshots/settings.png)

opclaude sends no analytics.

## Build from source

You need [Bun](https://bun.sh), [Rust](https://rustup.rs) (stable) and the [Tauri prerequisites](https://tauri.app/start/prerequisites/) for your system.

```sh
bun install
bun run tauri build        # installers end up in src-tauri/target/release/bundle/
bun test src tests         # frontend tests
```

For development, run `bun run tauri dev`.

## Releasing

Pushing a tag such as `v0.1.0` runs [.github/workflows/release.yml](.github/workflows/release.yml). It builds Windows, macOS and Linux and attaches them to a draft release.

## License

[AGPL-3.0](LICENSE), like opcode. opclaude's changes are © 2026 aaronpon, and opcode is © 2025 Asterisk.
