//! The decisions of opcode's Telegram bridge, kept free of I/O so they can be
//! tested: which Telegram message goes to Claude and when, what is sent back,
//! and what happens when the Claude process stops or an account runs out.
//!
//! `telegram_bridge.rs` feeds it [`Event`]s (Telegram updates, turn results,
//! process exits) and carries out the [`Action`]s it returns.
//!
//! Rules:
//! - One Telegram message is with Claude at a time; later ones wait in a queue,
//!   and so does any message that arrives while a turn typed in opcode runs.
//! - When a turn for a Telegram message ends, its final text goes back to the
//!   chat it came from.
//! - If the Claude process stops before answering (it was restarted, replaced
//!   or crashed), the message is delivered again once, which resumes the
//!   session. A turn that fails on a usage limit switches to the best account
//!   with cswap and is delivered again once.
//! - Only allowlisted users in private chats are heard; others get no answer.

use std::collections::VecDeque;

/// Deliveries per message: the first, plus one retry.
pub const MAX_ATTEMPTS: u32 = 2;

/// Telegram's limit for one message.
pub const MAX_MESSAGE_CHARS: usize = 4096;

#[derive(Clone, Debug, PartialEq)]
pub struct Incoming {
    pub update_id: i64,
    pub chat_id: i64,
    pub user_id: i64,
    pub user: String,
    /// `None` for a message without text (a photo, a sticker, …).
    pub text: Option<String>,
    pub private: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    /// A Telegram update; `allowed` says whether its sender is on the allowlist.
    Update { msg: Incoming, allowed: bool },
    /// A prompt typed in opcode started a turn in the connected chat.
    LocalTurnStarted,
    /// The connected chat's turn ended.
    TurnDone { success: bool, text: String, usage_limit: bool },
    /// The connected chat's Claude process exited.
    ProcessExited,
    /// A message could not be handed to Claude.
    DeliveryFailed { error: String },
    /// The account switch asked for by [`Action::AutoSwitch`] finished.
    SwitchDone { ok: bool, summary: String },
    /// Sent every few seconds while the bridge runs.
    Tick,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    /// Hand this prompt to the connected chat, resuming its session if its
    /// process is not running.
    Deliver { chat_id: i64, user: String, prompt: String },
    Send { chat_id: i64, text: String },
    Typing { chat_id: i64 },
    Status { chat_id: i64 },
    Accounts { chat_id: i64 },
    /// `/switch`: `None` switches to the best account.
    Switch { chat_id: i64, target: Option<String> },
    /// Switch to the best account after a usage limit, then report
    /// [`Event::SwitchDone`].
    AutoSwitch,
    /// Stop the turn in progress.
    Interrupt,
}

#[derive(Clone, Debug, PartialEq)]
struct Pending {
    chat_id: i64,
    user: String,
    text: String,
    attempts: u32,
}

#[derive(Default)]
pub struct BridgeCore {
    last_update_id: Option<i64>,
    queue: VecDeque<Pending>,
    in_flight: Option<Pending>,
    local_busy: bool,
    waiting_switch: bool,
    /// A stopped turn's result is still to come; it is dropped, not sent.
    stopping: bool,
    has_binding: bool,
    /// The connected chat runs Codex, not Claude Code (for the wording of
    /// replies).
    codex: bool,
}

pub const HELP: &str = "Messages you send here go to the opcode chat you last used, and Claude's answer comes back here.\n\n\
/status – connected chat and account\n\
/accounts – Claude accounts and their usage\n\
/switch – switch to the account with the most usage left\n\
/switch N – switch to account N\n\
/stop – stop Claude's current answer";

pub const NO_CHAT: &str =
    "No opclaude chat is connected yet. Open a chat in opclaude and send a prompt there first.";

/// The prompt Claude receives for a Telegram message. opcode's chat shows it
/// as a Telegram bubble (see `src/lib/telegram.ts`).
pub fn telegram_prompt(user: &str, text: &str) -> String {
    let user = user.replace(['"', '<', '>'], "");
    format!(
        "<telegram user=\"{}\">\n{}\n</telegram>\nSent from Telegram; your final message is sent back there as plain text.",
        user, text
    )
}

/// Splits a reply into Telegram-sized parts, preferring line breaks.
pub fn split_message(text: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut rest = text;
    while rest.chars().count() > MAX_MESSAGE_CHARS {
        let limit = rest
            .char_indices()
            .nth(MAX_MESSAGE_CHARS)
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let cut = rest[..limit].rfind('\n').filter(|&i| i > limit / 2).unwrap_or(limit);
        parts.push(rest[..cut].to_string());
        rest = rest[cut..].trim_start_matches('\n');
    }
    if !rest.is_empty() || parts.is_empty() {
        parts.push(rest.to_string());
    }
    parts
}

impl BridgeCore {
    pub fn new(has_binding: bool) -> Self {
        Self { has_binding, ..Self::default() }
    }

    pub fn set_binding(&mut self, has_binding: bool) {
        self.has_binding = has_binding;
    }

    /// Whether the connected chat runs Codex.
    pub fn set_codex(&mut self, codex: bool) {
        self.codex = codex;
    }

    /// Whether a Telegram message is with Claude now.
    pub fn working(&self) -> bool {
        self.in_flight.is_some()
    }

    pub fn queued(&self) -> usize {
        self.queue.len()
    }

    pub fn handle(&mut self, event: Event) -> Vec<Action> {
        let mut actions = Vec::new();
        match event {
            Event::Update { msg, allowed } => self.on_update(msg, allowed, &mut actions),
            Event::LocalTurnStarted => self.local_busy = true,
            Event::TurnDone { success, text, usage_limit } => {
                self.on_turn_done(success, text, usage_limit, &mut actions)
            }
            Event::ProcessExited => self.on_process_exited(&mut actions),
            Event::DeliveryFailed { error } => {
                if let Some(p) = self.in_flight.take() {
                    actions.push(Action::Send {
                        chat_id: p.chat_id,
                        text: format!("Could not reach Claude: {}", error),
                    });
                }
            }
            Event::SwitchDone { ok, summary } => self.on_switch_done(ok, summary, &mut actions),
            Event::Tick => {
                if let Some(p) = &self.in_flight {
                    if !self.waiting_switch {
                        actions.push(Action::Typing { chat_id: p.chat_id });
                    }
                }
            }
        }
        self.pump(&mut actions);
        actions
    }

    fn on_update(&mut self, msg: Incoming, allowed: bool, actions: &mut Vec<Action>) {
        if self.last_update_id.map_or(false, |last| msg.update_id <= last) {
            return;
        }
        self.last_update_id = Some(msg.update_id);
        if !allowed || !msg.private {
            return;
        }
        let chat_id = msg.chat_id;
        let Some(text) = msg.text.map(|t| t.trim().to_string()).filter(|t| !t.is_empty()) else {
            actions.push(Action::Send {
                chat_id,
                text: "Only text messages reach Claude for now.".to_string(),
            });
            return;
        };

        if let Some(command) = text.strip_prefix('/') {
            let mut words = command.split_whitespace();
            // Telegram may append the bot's name: /status@my_bot
            let name = words.next().unwrap_or("").split('@').next().unwrap_or("");
            let arg = words.next().map(str::to_string);
            match name {
                "start" | "help" => {
                    actions.push(Action::Send { chat_id, text: HELP.to_string() });
                    return;
                }
                "status" => {
                    actions.push(Action::Status { chat_id });
                    return;
                }
                "accounts" => {
                    actions.push(Action::Accounts { chat_id });
                    return;
                }
                "switch" => {
                    actions.push(Action::Switch { chat_id, target: arg });
                    return;
                }
                "stop" => {
                    if self.in_flight.take().is_some() {
                        // While switching accounts no turn is running to stop.
                        self.stopping = !self.waiting_switch;
                        self.waiting_switch = false;
                        actions.push(Action::Interrupt);
                        actions.push(Action::Send { chat_id, text: "Stopped.".to_string() });
                    } else {
                        actions.push(Action::Send {
                            chat_id,
                            text: "Claude is not working on a Telegram message.".to_string(),
                        });
                    }
                    return;
                }
                // Anything else goes to Claude as written.
                _ => {}
            }
        }

        if !self.has_binding {
            actions.push(Action::Send { chat_id, text: NO_CHAT.to_string() });
            return;
        }
        self.queue.push_back(Pending { chat_id, user: msg.user, text, attempts: 0 });
    }

    fn on_turn_done(&mut self, success: bool, text: String, usage_limit: bool, actions: &mut Vec<Action>) {
        self.local_busy = false;
        if self.stopping {
            self.stopping = false;
            return;
        }
        let Some(p) = self.in_flight.take() else { return };
        if usage_limit && p.attempts < MAX_ATTEMPTS {
            let lower = text.to_lowercase();
            let why = if lower.contains("authenticate") || lower.contains("/login") || lower.contains("api key") {
                "This account's sign-in has expired."
            } else {
                "This account hit its usage limit."
            };
            actions.push(Action::Send {
                chat_id: p.chat_id,
                text: format!("{} Switching accounts and trying again…", why),
            });
            actions.push(Action::AutoSwitch);
            self.waiting_switch = true;
            self.in_flight = Some(p);
            return;
        }
        let text = text.trim();
        let (short, long) = if self.codex { ("Codex", "Codex") } else { ("Claude", "Claude Code") };
        let reply = match (success, text.is_empty()) {
            (true, false) => text.to_string(),
            (true, true) => format!("{} finished without a text reply.", short),
            (false, false) => format!("{} stopped with an error:\n{}", long, text),
            (false, true) => format!("{} stopped with an error.", long),
        };
        actions.push(Action::Send { chat_id: p.chat_id, text: reply });
    }

    fn on_process_exited(&mut self, actions: &mut Vec<Action>) {
        self.local_busy = false;
        self.stopping = false;
        if self.waiting_switch {
            return;
        }
        let Some(p) = self.in_flight.take() else { return };
        if p.attempts < MAX_ATTEMPTS {
            self.deliver(p, actions);
        } else {
            actions.push(Action::Send {
                chat_id: p.chat_id,
                text: format!(
                    "{} stopped before answering. Send the message again to retry.",
                    if self.codex { "Codex" } else { "Claude" }
                ),
            });
        }
    }

    fn on_switch_done(&mut self, ok: bool, summary: String, actions: &mut Vec<Action>) {
        if !self.waiting_switch {
            return;
        }
        self.waiting_switch = false;
        let Some(p) = self.in_flight.take() else { return };
        if ok {
            actions.push(Action::Send { chat_id: p.chat_id, text: summary });
            self.deliver(p, actions);
        } else {
            actions.push(Action::Send {
                chat_id: p.chat_id,
                text: format!("Could not switch accounts: {}", summary),
            });
        }
    }

    fn deliver(&mut self, mut p: Pending, actions: &mut Vec<Action>) {
        p.attempts += 1;
        actions.push(Action::Deliver {
            chat_id: p.chat_id,
            user: p.user.clone(),
            prompt: telegram_prompt(&p.user, &p.text),
        });
        actions.push(Action::Typing { chat_id: p.chat_id });
        self.in_flight = Some(p);
    }

    /// Hands the next queued message to Claude once nothing else is running.
    fn pump(&mut self, actions: &mut Vec<Action>) {
        if self.in_flight.is_some() || self.local_busy || self.waiting_switch || self.stopping {
            return;
        }
        if let Some(p) = self.queue.pop_front() {
            self.deliver(p, actions);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHAT: i64 = 1634489210;

    fn msg(update_id: i64, text: &str) -> Event {
        Event::Update {
            msg: Incoming {
                update_id,
                chat_id: CHAT,
                user_id: CHAT,
                user: "tester".to_string(),
                text: Some(text.to_string()),
                private: true,
            },
            allowed: true,
        }
    }

    fn done(text: &str) -> Event {
        Event::TurnDone { success: true, text: text.to_string(), usage_limit: false }
    }

    fn delivered(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Deliver { prompt, .. } => Some(prompt.clone()),
                _ => None,
            })
            .collect()
    }

    fn sent(actions: &[Action]) -> Vec<String> {
        actions
            .iter()
            .filter_map(|a| match a {
                Action::Send { text, .. } => Some(text.clone()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn a_message_is_delivered_and_the_answer_sent_back() {
        let mut core = BridgeCore::new(true);
        let actions = core.handle(msg(1, "hi"));
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "hi")]);
        assert!(actions.contains(&Action::Typing { chat_id: CHAT }));
        assert!(core.working());

        let actions = core.handle(done("Hello!"));
        assert_eq!(sent(&actions), vec!["Hello!"]);
        assert!(!core.working());
    }

    #[test]
    fn messages_wait_their_turn() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "first"));
        let actions = core.handle(msg(2, "second"));
        assert!(delivered(&actions).is_empty());
        assert_eq!(core.queued(), 1);

        let actions = core.handle(done("one"));
        assert_eq!(sent(&actions), vec!["one"]);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "second")]);
        assert_eq!(core.queued(), 0);
    }

    #[test]
    fn a_message_waits_for_a_turn_typed_in_opcode() {
        let mut core = BridgeCore::new(true);
        core.handle(Event::LocalTurnStarted);
        let actions = core.handle(msg(1, "hi"));
        assert!(delivered(&actions).is_empty());

        // The local turn's result is not sent to Telegram.
        let actions = core.handle(done("local answer"));
        assert!(sent(&actions).is_empty());
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "hi")]);
    }

    #[test]
    fn a_restarted_process_gets_the_message_again_once() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));

        // The process stops before answering: deliver again (resumes the session).
        let actions = core.handle(Event::ProcessExited);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "hi")]);
        assert!(sent(&actions).is_empty());

        // It stops again: give up and say so.
        let actions = core.handle(Event::ProcessExited);
        assert!(delivered(&actions).is_empty());
        assert_eq!(sent(&actions), vec!["Claude stopped before answering. Send the message again to retry."]);
        assert!(!core.working());
    }

    #[test]
    fn after_a_restart_the_answer_still_comes_back() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        core.handle(Event::ProcessExited);
        let actions = core.handle(done("answer after resume"));
        assert_eq!(sent(&actions), vec!["answer after resume"]);
    }

    #[test]
    fn a_process_exit_between_turns_changes_nothing() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        core.handle(done("ok"));
        let actions = core.handle(Event::ProcessExited);
        assert!(actions.is_empty());

        // The next message is delivered as usual (the driver resumes the session).
        let actions = core.handle(msg(2, "again"));
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "again")]);
    }

    #[test]
    fn a_process_exit_ends_a_local_turn() {
        let mut core = BridgeCore::new(true);
        core.handle(Event::LocalTurnStarted);
        core.handle(msg(1, "hi"));
        // The local turn's process was cancelled: the queued message goes now.
        let actions = core.handle(Event::ProcessExited);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "hi")]);
    }

    #[test]
    fn a_usage_limit_switches_account_and_retries() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        let actions = core.handle(Event::TurnDone {
            success: false,
            text: "You've hit your usage limit".to_string(),
            usage_limit: true,
        });
        assert!(actions.contains(&Action::AutoSwitch));
        assert!(delivered(&actions).is_empty());

        // Nothing else is delivered while the switch runs.
        let actions = core.handle(msg(2, "queued"));
        assert!(delivered(&actions).is_empty());
        assert!(core.handle(Event::Tick).is_empty());

        let actions = core.handle(Event::SwitchDone { ok: true, summary: "Switched to account 2.".to_string() });
        assert_eq!(sent(&actions), vec!["Switched to account 2."]);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "hi")]);

        let actions = core.handle(done("answer"));
        assert_eq!(sent(&actions), vec!["answer"]);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "queued")]);
    }

    #[test]
    fn a_codex_chats_errors_name_codex() {
        let mut core = BridgeCore::new(true);
        core.set_codex(true);
        core.handle(msg(1, "hi"));
        let actions = core.handle(Event::TurnDone { success: false, text: "You’ve hit your usage limit.".to_string(), usage_limit: false });
        assert_eq!(sent(&actions), vec!["Codex stopped with an error:\nYou’ve hit your usage limit."]);
        assert!(!actions.contains(&Action::AutoSwitch));

        // A Codex process that ends twice without answering is named too.
        core.handle(msg(2, "again"));
        core.handle(Event::ProcessExited);
        let actions = core.handle(Event::ProcessExited);
        assert_eq!(sent(&actions), vec!["Codex stopped before answering. Send the message again to retry."]);
    }

    #[test]
    fn an_expired_sign_in_switches_account_too() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        let actions = core.handle(Event::TurnDone {
            success: false,
            text: "Failed to authenticate. API Error: 401 OAuth token has expired.".to_string(),
            usage_limit: true,
        });
        assert!(actions.contains(&Action::AutoSwitch));
        assert_eq!(sent(&actions), vec!["This account's sign-in has expired. Switching accounts and trying again…"]);
    }

    #[test]
    fn a_second_usage_limit_is_reported_not_retried() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        let limit = Event::TurnDone { success: false, text: "limit".to_string(), usage_limit: true };
        core.handle(limit.clone());
        core.handle(Event::SwitchDone { ok: true, summary: "Switched.".to_string() });
        let actions = core.handle(limit);
        assert!(!actions.contains(&Action::AutoSwitch));
        assert_eq!(sent(&actions), vec!["Claude Code stopped with an error:\nlimit"]);
    }

    #[test]
    fn a_failed_switch_is_reported() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        core.handle(Event::TurnDone { success: false, text: "limit".to_string(), usage_limit: true });
        let actions = core.handle(Event::SwitchDone { ok: false, summary: "every account is used up".to_string() });
        assert_eq!(sent(&actions), vec!["Could not switch accounts: every account is used up"]);
        assert!(!core.working());
    }

    #[test]
    fn the_process_exiting_during_a_switch_waits_for_the_switch() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        core.handle(Event::TurnDone { success: false, text: "limit".to_string(), usage_limit: true });
        assert!(core.handle(Event::ProcessExited).is_empty());
        let actions = core.handle(Event::SwitchDone { ok: true, summary: "Switched.".to_string() });
        assert_eq!(delivered(&actions).len(), 1);
    }

    #[test]
    fn strangers_and_groups_are_ignored() {
        let mut core = BridgeCore::new(true);
        let stranger = Event::Update {
            msg: Incoming {
                update_id: 1,
                chat_id: 5,
                user_id: 5,
                user: "stranger".to_string(),
                text: Some("hi".to_string()),
                private: true,
            },
            allowed: false,
        };
        assert!(core.handle(stranger).is_empty());

        let group = Event::Update {
            msg: Incoming {
                update_id: 2,
                chat_id: -100,
                user_id: CHAT,
                user: "tester".to_string(),
                text: Some("hi".to_string()),
                private: false,
            },
            allowed: true,
        };
        assert!(core.handle(group).is_empty());
    }

    #[test]
    fn repeated_updates_are_handled_once() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(7, "hi"));
        core.handle(done("ok"));
        assert!(core.handle(msg(7, "hi")).is_empty());
        assert!(core.handle(msg(6, "older")).is_empty());
    }

    #[test]
    fn without_a_connected_chat_the_user_is_told() {
        let mut core = BridgeCore::new(false);
        let actions = core.handle(msg(1, "hi"));
        assert_eq!(sent(&actions), vec![NO_CHAT]);
        assert!(delivered(&actions).is_empty());

        core.set_binding(true);
        let actions = core.handle(msg(2, "hi"));
        assert_eq!(delivered(&actions).len(), 1);
    }

    #[test]
    fn commands_are_answered_by_opcode() {
        let mut core = BridgeCore::new(true);
        assert_eq!(core.handle(msg(1, "/status")), vec![Action::Status { chat_id: CHAT }]);
        assert_eq!(core.handle(msg(2, "/accounts@my_bot")), vec![Action::Accounts { chat_id: CHAT }]);
        assert_eq!(
            core.handle(msg(3, "/switch 2")),
            vec![Action::Switch { chat_id: CHAT, target: Some("2".to_string()) }]
        );
        assert_eq!(core.handle(msg(4, "/switch")), vec![Action::Switch { chat_id: CHAT, target: None }]);
        assert_eq!(sent(&core.handle(msg(5, "/help"))), vec![HELP]);
        // An unknown command is a prompt for Claude.
        assert_eq!(delivered(&core.handle(msg(6, "/compact please"))).len(), 1);
    }

    #[test]
    fn commands_work_while_claude_is_busy() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "long task"));
        assert_eq!(core.handle(msg(2, "/status")), vec![Action::Status { chat_id: CHAT }]);
    }

    #[test]
    fn stop_interrupts_the_current_message() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "long task"));
        core.handle(msg(2, "next"));
        let actions = core.handle(msg(3, "/stop"));
        assert!(actions.contains(&Action::Interrupt));
        assert_eq!(sent(&actions), vec!["Stopped."]);
        assert!(delivered(&actions).is_empty());

        // The stopped turn's result is dropped; then the queued message goes.
        let actions = core.handle(Event::TurnDone {
            success: false,
            text: "interrupted".to_string(),
            usage_limit: false,
        });
        assert!(sent(&actions).is_empty());
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "next")]);

        let actions = core.handle(done("next answer"));
        assert_eq!(sent(&actions), vec!["next answer"]);
        assert_eq!(sent(&core.handle(msg(4, "/stop"))), vec!["Claude is not working on a Telegram message."]);
    }

    #[test]
    fn stop_then_process_exit_moves_on() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "long task"));
        core.handle(msg(2, "next"));
        core.handle(msg(3, "/stop"));
        let actions = core.handle(Event::ProcessExited);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "next")]);
    }

    #[test]
    fn stop_during_a_switch_cancels_the_retry() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "hi"));
        core.handle(Event::TurnDone { success: false, text: "limit".to_string(), usage_limit: true });
        core.handle(msg(2, "/stop"));
        let actions = core.handle(Event::SwitchDone { ok: true, summary: "Switched.".to_string() });
        assert!(actions.is_empty());
    }

    #[test]
    fn non_text_messages_are_explained() {
        let mut core = BridgeCore::new(true);
        let photo = Event::Update {
            msg: Incoming {
                update_id: 1,
                chat_id: CHAT,
                user_id: CHAT,
                user: "tester".to_string(),
                text: None,
                private: true,
            },
            allowed: true,
        };
        assert_eq!(sent(&core.handle(photo)), vec!["Only text messages reach Claude for now."]);
    }

    #[test]
    fn a_failed_delivery_is_reported_and_the_queue_moves_on() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "first"));
        core.handle(msg(2, "second"));
        let actions = core.handle(Event::DeliveryFailed { error: "project folder is gone".to_string() });
        assert_eq!(sent(&actions), vec!["Could not reach Claude: project folder is gone"]);
        assert_eq!(delivered(&actions), vec![telegram_prompt("tester", "second")]);
    }

    #[test]
    fn errors_and_empty_answers_are_worded() {
        let mut core = BridgeCore::new(true);
        core.handle(msg(1, "a"));
        assert_eq!(sent(&core.handle(done("  "))), vec!["Claude finished without a text reply."]);
        core.handle(msg(2, "b"));
        let actions = core.handle(Event::TurnDone { success: false, text: String::new(), usage_limit: false });
        assert_eq!(sent(&actions), vec!["Claude Code stopped with an error."]);
    }

    #[test]
    fn typing_is_shown_while_claude_works() {
        let mut core = BridgeCore::new(true);
        assert!(core.handle(Event::Tick).is_empty());
        core.handle(msg(1, "hi"));
        assert_eq!(core.handle(Event::Tick), vec![Action::Typing { chat_id: CHAT }]);
    }

    #[test]
    fn prompts_carry_the_sender_safely() {
        let prompt = telegram_prompt("a\"b<c>", "hello");
        assert!(prompt.starts_with("<telegram user=\"abc\">\nhello\n</telegram>"));
    }

    #[test]
    fn long_replies_are_split() {
        assert_eq!(split_message("short"), vec!["short"]);
        assert_eq!(split_message(""), vec![""]);

        let line = "x".repeat(3000);
        let text = format!("{}\n{}", line, line);
        let parts = split_message(&text);
        assert_eq!(parts, vec![line.clone(), line]);

        let unbroken = "é".repeat(MAX_MESSAGE_CHARS * 2 + 10);
        let parts = split_message(&unbroken);
        assert_eq!(parts.len(), 3);
        assert!(parts.iter().all(|p| p.chars().count() <= MAX_MESSAGE_CHARS));
        assert_eq!(parts.concat(), unbroken);
    }
}
