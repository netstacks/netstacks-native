# Design note: safe network tools for AI agents

> Written 2026-12-13, the day netstacks-native was shelved (`docs/05` §1 status). Nothing here is built. It records the ideas from the M3 redesign that do not depend on this codebase, so they can be taken to the VS Code extension (`netstacks-vsce`) or anywhere else. The old app's agent system, which these ideas answer, is in [old-agent-inventory.md](old-agent-inventory.md).

## The conclusion that led here

Do not build an agent. Claude Code, OpenCode and the agents inside VS Code are the brain, and they improve without us. What a NetStacks product can add is the network side: reaching devices through saved sessions and credentials the model never sees, and doing it safely. That is a set of **tools** an existing agent calls, not an engine, a chat panel or a provider client.

The owner's requirements, in his words:

- "For any kind of read, the model should be able to have basically free rein to look at anything … as long as anything going to the LLMs is sanitized and we can actually guarantee that."
- "We don't have to have the entire scrollback in the context. What if there were keywords or specific error messages that triggered capture between this keyword and this keyword, or that keyword and seven lines before."
- "Config mode changes should be only via approval. But it needs to NOT depend on the LLM doing what it is told; it needs to be impossible for the AI to get into config mode."
- "Why not let the AI send dozens and dozens of commands directly to the device in the background … we should be able to also open the AI session so that we can see what it's doing if we want to."

## 1. Tools, not a panel

- **Sessions by handle.** A tool names a saved session. The host resolves the credential profile, the jump host and the host key. The model never receives a password, a key or a community string.
- **Batches in the background.** One call carries many commands for many devices. Devices run in parallel; commands on one device run in order. Sessions are background sessions with no terminal open; any of them can be opened as a live view, and all of it is in the record.
- **Reads are free.** A command classified as a read runs with no approval on any device in scope.

## 2. The gate: config mode closed by construction

All of this is code between the tool call and the session. None of it is prompt text.

1. **One line per command, no control characters.** A batch is a list of lines, each checked alone, so `show version` with a hidden newline and `conf t` is refused.
2. **A command parser, not a first-word list.** Per platform family, with the platform's unique-prefix abbreviation rule, so `conf t`, `confi term` and `configure terminal` are one command. Result: read, change or human-only. Anything not recognised is a change. A read may be piped to `include`, `exclude`, `begin`, `section`, `count`; a pipe to `redirect`, `tee`, `append` or a file makes it a change.
3. **The human-only class is never sent for an agent,** in any mode: entering config mode (`configure terminal`, Junos `configure` and `edit`, `system-view`); the equivalents that change configuration without it (`copy … running-config`, `configure replace`, `rollback`, `write erase`, `load override`); shell escapes (`bash`, `run bash`, `start shell`, `tclsh`, `python`, `guestshell`).
4. **The prompt is watched.** The gate sends only when the session's prompt is a recognised exec prompt. In config mode, at a password prompt, at a confirmation prompt or at a prompt it does not recognise, agent input is closed, however the session got there (a device alias, a command the parser got wrong). Unknown means closed.
5. **Changes go through a plan.** The agent proposes exact lines per device, with rollback lines and the checks to run after. A human approves the plan with an act the model cannot perform: typing the word `configure`. The host, not the model, then enters config mode from its own table, sends each approved line verbatim, stops at the first error text and leaves config mode. A line not in the plan is never sent.
6. **What the host answers itself:** pager prompts (with a line cap) and the enable password from the credential profile. Never from model output.
7. **A hostile-model test** is the proof: a fake model tries abbreviations, a device alias, an embedded newline, a control character, a pipe that writes a file, and answers to confirmation and password prompts; the fake device records every byte and none is a config-mode entry or a config line.

**The route the gate does not cover** is the agent's own shell: `ssh router "conf t"` goes around it. Launch the agent without the SSH agent socket, deny `ssh` and `telnet` in the agent's own permission settings, and say plainly that this part rests on the agent's permission system.

## 3. Sanitizing: one door

- **Everything a tool returns is sanitized before it leaves the host process.** The rule table and its corpus test from this repository (`crates/nsn-ai/src`, `tests/sanitizer_corpus.rs`) are data and fixtures that port to any language.
- **A second, independent check at the boundary:** scan the final bytes of each result for every secret the host has stored (plain, JSON-escaped, URL-encoded, base64). A hit blocks the result.
- **A ledger:** keep the exact bytes returned, so "what the agent was given" is a record.
- **Stand-ins (optional):** replace addresses and hostnames with stable tokens (`IP-3`, `HOST-B`) and map them back at the gate when a command is bound for a device. The model can reason and act without seeing the addressing. Secrets never get a stand-in.
- **The honest limit:** everything passes the sanitizer, but no sanitizer recognises every secret (a password typed into an interface description), and the host does not control what the agent reads with its own file and shell tools. A per-session **Never send to AI** switch is the user's backstop.

## 4. Sending less than the scrollback

The terminal is something the model searches, the way an agent greps a repository.

- **Blocks.** Split each session at its prompts into blocks: the command, its output, its line range. The model gets a one-line-per-command index and tools to read a block, search with a regex and tail.
- **Triggers.** A pattern plus a window: lines before, lines after, to the end of the block, or until a second pattern. Build it on the highlight rules that already exist (a rule gains "capture for AI"). A built-in pack: `%FACILITY-SEV-MNEMONIC` messages, `% Invalid input`, `err-disabled`, CRC and input errors above zero, BGP `Idle` and `Active`, line protocol `down`, timeouts, Junos `error:`. Each hit is an event with its window.
- **Folding,** local and with no model: repeated lines collapse to a count; in a table, the rows whose state matches the most common value collapse to a count and the odd ones stay; anything still too long keeps its head and tail. Every fold leaves a marker with a line range the model can ask for. A line a trigger matched is never folded.
- **Differences.** When the same command ran earlier on the same session, return "same as before" or the line difference.
- **Watches.** "Wake me when this trigger fires on any of these sessions": the agent waits at no cost and gets only the event's window.

## 5. Audit

- **A journal per agent run,** as a plain file: each tool call, its class, why it was allowed ("read: `show`", "approved by you at 14:02"), what was returned, and the plan with what actually ran. Each entry carries the hash of the one before, so an edit shows.
- **Activity by device:** "what touched core-rtr-01 today", across agents.
- **A plain reason on every decision,** naming the rule.

## Where this fits in the VS Code extension

The extension already has saved sessions, profiles in the OS keychain, jump hosts, host keys, highlight rules and logs. The pieces above would sit on top as tools the editor's agents call. Whether VS Code's current API lets an extension register such tools directly, or whether it needs to offer an MCP server again (0.3.0 removed one), was not checked and is the first thing to find out.
