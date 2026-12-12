// Stand-in servers for the end-to-end test: the Anthropic Messages API that
// Claude Code calls, the OpenAI Responses API that Codex calls, and the
// Telegram Bot API that opcode's bridge polls. Each "account" is an API key;
// the test sets per key whether it answers, is out of usage, or has an
// expired sign-in, so a real `claude` and a real `codex` see the responses a
// real service gives in those cases.
//
//   /anthropic/v1/messages   Claude Code (ANTHROPIC_BASE_URL=<base>/anthropic)
//   /codex/v1/responses      Codex (a model provider with base_url <base>/codex/v1)
//   /telegram/bot<token>/... the Bot API (TELEGRAM_API_BASE=<base>/telegram)
//   /control/...             the test's own controls
import http from "node:http";

export function startStandins(port = 0) {
  const state = {
    // key -> "ok" | "limited" | "expired"
    keys: {},
    resetAt: Math.floor(Date.now() / 1000) + 3 * 3600,
    requests: [],
    telegram: { updates: [], nextUpdate: 1, sent: [], waiters: [] },
  };

  const readBody = (req) =>
    new Promise((resolve) => {
      let data = "";
      req.on("data", (c) => (data += c));
      req.on("end", () => {
        try {
          resolve(data ? JSON.parse(data) : {});
        } catch {
          resolve({});
        }
      });
    });

  const json = (res, status, body, headers = {}) => {
    res.writeHead(status, { "content-type": "application/json", ...headers });
    res.end(JSON.stringify(body));
  };

  const lastUserText = (messages) => {
    for (let i = (messages ?? []).length - 1; i >= 0; i--) {
      const m = messages[i];
      if (m.role !== "user") continue;
      const c = typeof m.content === "string" ? [{ type: "text", text: m.content }] : m.content ?? [];
      const t = c.filter((b) => b.type === "text").map((b) => b.text).join("\n");
      if (t) return t;
    }
    return "";
  };

  // --- Anthropic -----------------------------------------------------------
  function anthropic(req, res, body) {
    const key = req.headers["x-api-key"] ?? String(req.headers["authorization"] ?? "").replace(/^Bearer /, "");
    const mode = state.keys[key] ?? "ok";
    const prompt = lastUserText(body.messages);
    state.requests.push({ api: "anthropic", key, mode, prompt: prompt.slice(-200), stream: !!body.stream });
    if (mode === "expired") {
      return json(res, 401, {
        type: "error",
        error: { type: "authentication_error", message: "OAuth token has expired. Please obtain a new token or refresh your existing token." },
      });
    }
    if (mode === "limited") {
      const reset = String(state.resetAt);
      return json(
        res,
        429,
        { type: "error", error: { type: "rate_limit_error", message: "This request would exceed your account's rate limit. Please try again later." } },
        {
          "anthropic-ratelimit-unified-status": "rejected",
          "anthropic-ratelimit-unified-reset": reset,
          "anthropic-ratelimit-unified-representative-claim": "five_hour",
          "anthropic-ratelimit-unified-5h-status": "rejected",
          "anthropic-ratelimit-unified-5h-reset": reset,
          "anthropic-ratelimit-unified-5h-utilization": "1.0",
          "anthropic-ratelimit-unified-7d-status": "allowed",
          "anthropic-ratelimit-unified-7d-utilization": "0.4",
          "retry-after": "10800",
        },
      );
    }
    const text = `Hello from stand-in Claude (account ${key}).`;
    const usage = { input_tokens: 12, output_tokens: 8, cache_creation_input_tokens: 0, cache_read_input_tokens: 0 };
    const message = {
      id: `msg_${state.requests.length}`,
      type: "message",
      role: "assistant",
      model: body.model ?? "claude-stand-in",
      content: [{ type: "text", text }],
      stop_reason: "end_turn",
      stop_sequence: null,
      usage,
    };
    if (!body.stream) return json(res, 200, message);
    res.writeHead(200, {
      "content-type": "text/event-stream",
      "anthropic-ratelimit-unified-status": "allowed",
      "anthropic-ratelimit-unified-reset": String(state.resetAt),
    });
    const ev = (type, data) => res.write(`event: ${type}\ndata: ${JSON.stringify({ type, ...data })}\n\n`);
    ev("message_start", { message: { ...message, content: [], stop_reason: null, usage: { ...usage, output_tokens: 1 } } });
    ev("content_block_start", { index: 0, content_block: { type: "text", text: "" } });
    ev("content_block_delta", { index: 0, delta: { type: "text_delta", text } });
    ev("content_block_stop", { index: 0 });
    ev("message_delta", { delta: { stop_reason: "end_turn", stop_sequence: null }, usage: { output_tokens: 8 } });
    ev("message_stop", {});
    res.end();
  }

  // --- Codex (Responses API) -------------------------------------------------
  let responseN = 0;
  function codex(req, res, body) {
    const key = String(req.headers["authorization"] ?? "").replace(/^Bearer /, "");
    const mode = state.keys[key] ?? "ok";
    const inputs = body.input ?? [];
    const lastText = JSON.stringify(inputs.slice(-1));
    state.requests.push({ api: "codex", key, mode, prompt: lastText.slice(-200) });
    if (mode === "expired") {
      return json(res, 401, { error: { message: "Your authentication token has expired. Please sign in again.", type: "invalid_request_error", code: "token_expired" } });
    }
    if (mode === "limited") {
      return json(res, 429, {
        error: { type: "usage_limit_reached", message: "The usage limit has been reached", plan_type: "plus", resets_at: state.resetAt },
      });
    }
    // Only this turn counts: a resumed thread carries earlier turns' tool output.
    const lastUser = inputs.map((i) => i.role === "user").lastIndexOf(true);
    const hasToolOutput = inputs.slice(lastUser + 1).some((i) => i.type === "function_call_output");
    const tools = (body.tools ?? []).filter((t) => t.type === "function").map((t) => t.name);
    responseN += 1;
    const rid = `resp_${responseN}`;
    res.writeHead(200, { "content-type": "text/event-stream" });
    const ev = (data) => res.write(`event: ${data.type}\ndata: ${JSON.stringify(data)}\n\n`);
    ev({ type: "response.created", response: { id: rid } });
    let item;
    if (!hasToolOutput && tools.includes("exec_command") && lastText.includes("list the files")) {
      item = { type: "function_call", id: "fc_1", call_id: `call_${responseN}`, name: "exec_command", arguments: JSON.stringify({ cmd: "ls" }) };
    } else {
      const text = hasToolOutput ? "Done: I listed the files." : "Hello from stand-in Codex.";
      item = { type: "message", id: `msg_${responseN}`, role: "assistant", status: "completed", content: [{ type: "output_text", text, annotations: [] }] };
    }
    ev({ type: "response.output_item.added", output_index: 0, item });
    ev({ type: "response.output_item.done", output_index: 0, item });
    ev({
      type: "response.completed",
      response: { id: rid, usage: { input_tokens: 100, input_tokens_details: { cached_tokens: 0 }, output_tokens: 10, output_tokens_details: { reasoning_tokens: 0 }, total_tokens: 110 } },
    });
    res.end();
  }

  // --- Telegram Bot API ------------------------------------------------------
  function telegram(res, method, body) {
    const tg = state.telegram;
    switch (method) {
      case "getMe":
        return json(res, 200, { ok: true, result: { id: 777, is_bot: true, first_name: "E2E", username: "opclaude_e2e_bot" } });
      case "getUpdates": {
        const offset = body.offset ?? 0;
        tg.updates = tg.updates.filter((u) => u.update_id >= offset);
        if (tg.updates.length) return json(res, 200, { ok: true, result: tg.updates });
        // Long poll, kept short so the test moves quickly
        let answered = false;
        const answer = () => {
          if (answered) return;
          answered = true;
          clearTimeout(timer);
          json(res, 200, { ok: true, result: tg.updates.filter((u) => u.update_id >= offset) });
        };
        const timer = setTimeout(answer, 1500);
        tg.waiters.push(answer);
        return;
      }
      case "sendMessage":
        tg.sent.push({ chat_id: body.chat_id, text: body.text, at: Date.now() });
        return json(res, 200, { ok: true, result: { message_id: tg.sent.length } });
      case "sendChatAction":
        return json(res, 200, { ok: true, result: true });
      default:
        return json(res, 404, { ok: false, error_code: 404, description: "Not Found" });
    }
  }

  const server = http.createServer(async (req, res) => {
    const url = new URL(req.url, "http://x");
    const body = req.method === "POST" ? await readBody(req) : {};
    if (url.pathname.startsWith("/anthropic/v1/messages")) {
      if (url.pathname.endsWith("/count_tokens")) return json(res, 200, { input_tokens: 10 });
      return anthropic(req, res, body);
    }
    if (url.pathname.startsWith("/anthropic/")) return json(res, 404, { type: "error", error: { type: "not_found_error", message: "Not found" } });
    if (url.pathname === "/codex/v1/responses") return codex(req, res, body);
    if (url.pathname === "/codex/v1/models") return json(res, 200, { data: [{ id: "gpt-5.5", object: "model" }] });
    const tg = /^\/telegram\/bot[^/]+\/(\w+)$/.exec(url.pathname);
    if (tg) return telegram(res, tg[1], body);
    if (url.pathname === "/control/keys") {
      Object.assign(state.keys, body);
      return json(res, 200, state.keys);
    }
    if (url.pathname === "/control/requests") return json(res, 200, state.requests);
    if (url.pathname === "/control/telegram/send") {
      const t = state.telegram;
      t.updates.push({
        update_id: t.nextUpdate++,
        message: { message_id: t.nextUpdate, date: Math.floor(Date.now() / 1000), text: body.text, chat: { id: 4242, type: "private" }, from: { id: 4242, is_bot: false, first_name: "Tester", username: "tester" } },
      });
      t.waiters.splice(0).forEach((w) => w());
      return json(res, 200, { ok: true });
    }
    if (url.pathname === "/control/telegram/sent") return json(res, 200, state.telegram.sent);
    json(res, 404, { error: "unknown" });
  });

  return new Promise((resolve) => {
    server.listen(port, "127.0.0.1", () => resolve({ server, state, base: `http://127.0.0.1:${server.address().port}` }));
  });
}

if (import.meta.url === `file://${process.argv[1]}`) {
  const { base } = await startStandins(Number(process.argv[2] ?? 0));
  console.log(base);
}
