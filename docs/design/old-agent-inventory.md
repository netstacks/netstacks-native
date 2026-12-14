# Old NetStacks Terminal: AI agent system inventory (commit f3d2a9f)

Repo: ~/netstacks-terminal. Paths below are relative to it. `A/` = `agent/src/`, `F/` = `frontend/src/`.
Two separate AI execution engines exist and must not be confused:
1. Background agent tasks: a Rust ReAct loop in the sidecar (`A/tasks/`).
2. Interactive chat: the tool loop runs in the React frontend (`F/hooks/useAIAgent.ts`), and the sidecar only proxies the LLM call (`A/ai/chat.rs`).

---------------------------------------------------------------------
## 1. Agent loop (A/tasks/)

Files: mod.rs, executor.rs (799 lines), react.rs (1106), registry.rs (82), store.rs (447), progress.rs (107), permit.rs (64), models.rs (281), approvals.rs (324), permissions.rs (378).

**Lifecycle** (`executor.rs`)
- `POST /tasks` creates a `pending` row. `spawn_task_with_policy` (executor.rs:94) spawns a Tokio task and returns at once (NS-API-8 fix). The concurrency slot is acquired inside the spawned task (`acquire_slot`, executor.rs:400), so queued tasks can be cancelled without running.
- Status machine (models.rs:7-70): pending -> running -> completed | failed | cancelled. Terminal states are final (`can_transition_to`, models.rs:48).
- Concurrency cap: `TaskRegistry::new(3)` (main.rs:496), a semaphore. Only 3 agents run at once; the rest queue as `pending`. Not user-configurable. The cap is reported to the UI over WS (ws.rs:2395).
- Per-task registry (registry.rs): `CancellationToken` and `JoinHandle` per task id. `register` is gated by a oneshot so a fast task cannot unregister before it registers (NS-AGENT-13, executor.rs:139-147).
- Each task builds its own `ToolRegistry` at start (executor.rs:208-250). It is rebuilt per run and not shared.

**ReAct loop** (`react.rs`)
- `execute_react_loop_with_agent` (react.rs:315) loads config, then `run_react_loop` (react.rs:418). Conversation is a local `Vec<AgentMessage>` seeded with only the user prompt (react.rs:445). No prior memory, no cross-task context.
- Max steps: `DEFAULT_MAX_ITERATIONS = 15` (react.rs:74). Override per agent definition (`max_iterations`) or in global setting `ai.agent_config` (react.rs:181-226). Hitting the limit without a clean `end_turn` fails the task with `MaxIterationsReached` (react.rs:806). Finishing on the last iteration is still success.
- Token/temperature defaults: `max_tokens` 0 = provider default; temperature 0.7 (react.rs:78-81). New agent definitions default to max_tokens 4096 (models.rs:3041).
- Provider call is NON-streaming: `ai_provider.agent_chat(...)` (react.rs:484). Tokens are not streamed to the UI. What is streamed is steps (see below). The provider is wrapped in `SanitizingProvider` so credentials are scrubbed before the LLM sees them (react.rs:376-380).
- Loop rules: tool calls in one model turn run SEQUENTIALLY in a `for block in response.content` (react.rs:500+). No parallel tool execution inside one task. Loop ends on `stop_reason == end_turn` and no tool_use (react.rs:782).
- Per tool_use pipeline (react.rs:522-770), in order:
  1. `validate_tool_use` (output validator, EXEC-009).
  2. `permissions::resolve` returns Allow, Ask or Deny (read per call, so mid-task settings changes apply).
  3. If Ask: park on a human approval (`approval_service.request`), releasing the concurrency permit while parked (react.rs:551-571).
  4. Rejection, validator block and deny are returned to the model as plain-text tool results.
  5. Otherwise record a `command` step, execute under `until_cancelled`, then record `tool_result` or `error`.
- System prompt: `DEFAULT_SYSTEM_PROMPT` (react.rs:84, terse plan-execute-analyze network-automation persona) or the agent definition's prompt. `DEFAULT_AGENT_OPERATING_GUIDE` (react.rs:103) is appended to every agent. It tells the agent to use `ask_user` for questions, `delegate_to_agent` for sub-jobs and `save_document` for deliverables. It is editable via setting `ai.agent_operating_guide` (react.rs:397).
- Failure policy per task (models.rs:106-153): `stop` (fail the task on first tool failure), `continue` (default, hand the failure to the model), `retry` (re-run the call up to `retry_count`, max 5 = `MAX_TOOL_RETRIES`). Parking tools get one attempt only. Set by `failure_policy` in `POST /tasks`.
- `show_thinking` setting (`ai.showThinking`) records extended-reasoning blocks as `thinking` steps (react.rs:760).

**Streaming/progress** (progress.rs, react.rs:30-60)
- `ProgressBroadcaster` is a tokio broadcast channel (capacity 100, main.rs:497). The WS `/ws/tasks` sends an `init` snapshot (last 50 tasks, running_count, max_concurrent) then `task_progress` events (ws.rs:2385-2400). Slow receivers drop events.
- "Glass box" transcript (Feature A): each step is persisted to `task_messages` with kind `thought | command | tool_result | error | status` (schema.sql:666) and broadcast as `step` on the event. The exact command or arguments are recorded BEFORE execution (react.rs:612). `GET /tasks/:id/messages?since_seq=N` backfills after a WS lag (main.rs:1598).
- Progress percentage is fake: `iteration/max * 80 + 10` (react.rs:467).

**Cancellation** (executor.rs:293-400, react.rs:283)
- `cancel_task` and `cancel_keep_record` (`POST /tasks/:id/cancel`). `cancel_subtree` walks `children_of` and cancels every descendant (executor.rs:351). A pending task is marked cancelled directly.
- The provider call, every tool call and the permit re-acquire are all `until_cancelled`, so Stop does not wait out a slow LLM or tool (react.rs:283-292, tests react.rs:1014-1058). Caveat: a cancelled `execute_ssh_command` drops the future, but whether the remote command stops is not guaranteed.

**Persistence** (store.rs, schema.sql:647-700)
- Tables: `agent_tasks` (prompt, status, progress_pct, result_json, error_message, timestamps, `agent_definition_id`, `parent_task_id`, `root_task_id`, `depth`, `spawned_by_agent_definition_id`, `delegation_label`), `task_messages`, `task_interactions` (approval/question audit, `response_json`), `agent_definitions`.
- Restart behaviour: stale `pending` interactions are marked `expired` (`expire_orphaned_interactions`, store.rs:438, called at main.rs:491). I found NO recovery of tasks left `running` or `pending` after a crash and no resume. They stay in that status. The in-memory ReAct conversation is not persisted (only the step transcript).

**Background / scheduled tasks**
- Standalone: only on-demand tasks (`POST /tasks`, `POST /agent-definitions/:id/run`, main.rs:1474). There is NO scheduler, cron or trigger code in the sidecar (grep for cron/scheduler/scheduled_task in A/ finds nothing relevant).
- Scheduled tasks exist only in Enterprise, served by the Controller: `F/api/scheduledTasks.ts` (cron_expression, timezone, enabled, last/next run) and `F/components/ScheduledTasksPanel.tsx`, shown behind a Tasks/Schedules segmented control in `AgentsPanel` (AgentsPanel.tsx:712-735). Enterprise one-off tasks are faked as schedules that never fire (`F/api/tasks.ts:42-60`, "0 0 1 1 *").
- Chat can hand work to a background task via `spawn_agent_task` (see section 4) and `PromoteToTaskDialog`.

**Agent definitions** (A/models.rs:3008-3057, A/providers `get_agent_definition`)
- Fields: id, name, description, system_prompt, provider, model, temperature, max_iterations (default 15), max_tokens (default 4096), enabled. CRUD at `/agent-definitions`, run at `/agent-definitions/:id/run` (api.rs ~8662; rejects disabled definitions with 409, a Feature A safety fix).
- A definition overrides provider/model/temperature/iterations/prompt. It does NOT restrict the tool set. Every agent gets the same registry, filtered only by global Auto Pilot settings. There is no per-agent tool allow-list, no per-agent permission mode, no per-agent device scope.
- UI: `AgentDefinitionForm.tsx`, listed in `AgentsPanel.tsx`.

---------------------------------------------------------------------
## 2. Tools (A/tasks/tools/)

Trait `Tool` (tools/mod.rs): `name`, `description`, `input_schema`, `execute(input, task_id) -> ToolOutput{success,output,error}`, `parks()` (true for tools that block on something external). Registry: tools/registry.rs. Canonical-name helpers: tools/catalog.rs (23 lines, `is_ssh_command` = "execute_ssh_command", `is_file_write`, `is_patch`).

Registered per task (executor.rs:209-250):
always = execute_ssh_command, query_devices, send_email, mop_plan, mop_execution, mop_analysis, ask_user, save_document, list_specialists, delegate_to_agent;
only if `ai.terminal_mode` = true = write_file, edit_file, patch_file;
plus enabled MCP tools. Then `retain(!permissions.disables(name))` drops anything the user disabled for Auto Pilot.

**execute_ssh_command** (ssh_command.rs)
- Inputs: `session_id` (required), `command` XOR `commands[]` (max 10), `stop_on_error`.
- Reach: looks up the saved session -> credential profile -> vault credential (`get_session`, `get_profile`, `get_profile_credential`, ssh_command.rs:73-100), builds `SshConfig` and calls `ssh::execute_command_on_session` (ssh_command.rs:203). That opens a NEW SSH connection per command, using an exec channel with NO PTY (ssh/mod.rs:1245-1291). The "connect once" comment is not true. 30 s timeout per command, 200 ms pause between batch commands, output cut to 8000 bytes (ssh_command.rs:218). No paging, no interactive prompts, no persistent shell state (cannot hold `enable` or config mode between commands).
- `SshConfig` (ssh/mod.rs:73) has no jump-host field, so devices behind a jump host are not reachable through this tool. Host keys: approvals is None, so unknown keys are silently TOFU-accepted and changed keys refused (ssh/mod.rs:218-250).
- Safety: `CommandFilter` (filter.rs) unless AI Config Mode is active; blocked commands come back as `blocked: true` entries, not errors (ssh_command.rs:171-196). Plus the resolver and output validator (below).

**query_devices** (device_query.rs)
- Inputs: `vendor`, `site`, `role`, `name` (all optional). Raw SQL on the `sessions` table: `cli_flavor LIKE` for vendor, and `site`/`role` are just substring matches on the session NAME ("heuristic", device_query.rs:57-66). Returns up to 50 `{session_id,name,host,cli_flavor}`. Read-only. Returns saved sessions, not live state or inventory.

**send_email** (send_email.rs)
- Inputs: `to`, `subject`, `body` (plain text). Uses the SMTP config table and a password row in `api_keys` (send_email.rs:~80-110).
- Safety (EXEC-016): 30 emails/hour process-wide counter, 64 KiB body, 1 KiB subject, CR/LF rejected in subject, `to` must contain `@`. No recipient allow-list ("left for the caller"). The SMTP password is read from `api_keys.encrypted_data` and passed straight to `EmailService::new`; I did not verify it is decrypted first.

**mop_plan / mop_execution / mop_analysis** (mop.rs, 1478 lines)
- `mop_plan` actions: create, list, get, add_steps, edit_step, remove_steps, set_variables, export, import. Writes the `changes` table (`mop_steps` JSON). Step types pre_check/change/post_check/rollback. `{{var}}` placeholders. Validation is only step type and non-blank command (mop.rs:97-119).
- `mop_execution` (get_status / list) and `mop_analysis` (get_step_results / get_device_results) are READ-ONLY. The description says "Use the MOP workspace UI to actually run steps." The agent can author plans but cannot execute them.

**save_document** (save_document.rs)
- Inputs: `name`, `content`, `content_type` (markdown default), `category` (outputs default; falls back to the user setting for AI-agent default category/folder). INSERT into `documents` (save_document.rs:141). Category and content type validated against whitelists. Appears in the app's Documents.

**write_file / edit_file / patch_file** (write_file.rs, edit_file.rs, patch_file.rs, write_helpers.rs)
- Only registered when `ai.terminal_mode` is true, and the resolver also denies them when it is false. Remote files over the SSH session via the same exec path (`execute_ssh_for_session`, write_helpers.rs:353).
- write_file: `session_id, filepath, content`. Content is base64-encoded; writes to a temp file then `mv` (atomic). edit_file: reads with `cat`, requires `old_text` to appear exactly once, max 1 MB (`MAX_EDIT_FILE_SIZE`), writes back atomically. patch_file: `sed -i` with a single `s<sep>PAT<sep>REPL<sep>FLAGS` only; `e`, `w`, `r`, `;`, newlines and single quotes rejected (`build_sed_command`, EXEC-005).
- `validate_filepath` (write_helpers.rs:~100): absolute path, no `..`, no shell metacharacters, deny-list prefixes (/etc/passwd, /etc/shadow, /etc/sudoers, /etc/ssh/, cron dirs, systemd, /root, /boot, /proc, /sys, /mnt/flash/startup-config, juniper config, logs) and substrings (.ssh/authorized_keys, .bashrc ...). The file's own comment says remote writes "should also require an explicit per-call user confirmation" (that is the resolver's Ask in Auto mode).

**delegate_to_agent / list_specialists** (subagent.rs) -- the "subagent" tool
- `list_specialists` returns enabled agent definitions (id, name, description). `delegate_to_agent {prompt, agent_id?, label?, timeout_seconds?}` creates a child task row (`create_subagent_task`) and spawns it via the same executor, then BLOCKS polling the child every 750 ms until terminal or timeout (default 300 s) (subagent.rs:~250-290). It `parks()` so the parent releases its concurrency slot while waiting.
- Guardrails (subagent.rs:28-31): `MAX_DEPTH 3`, `MAX_CHILDREN_PER_TASK 5`, `MAX_DESCENDANTS_PER_ROOT 25`. Refusals are returned as `{delegated:false, reason}`. Cancelling the parent cancels the subtree.
- Because the loop runs tool calls one at a time and delegate blocks, delegation is sequential unless the model somehow spawns a child that outlives its timeout. There is no fan-out/join primitive, no shared blackboard, and children get only the prompt string (no parent conversation, no shared context). The 3-slot cap also limits real parallelism.

**ask_user** (ask_user.rs)
- Inputs: `question`, optional `choices[]`. Parks (releases permit) on an `InteractionKind::Question` and returns the typed answer to the model. 600 s timeout then "answered:false". Never gated by permissions and cannot be disabled (`permissions.rs:98`). Uses a fresh never-cancelled token internally; cancellation still ends it via the loop's `until_cancelled`.

**output_validator** (output_validator.rs)
- Not a tool: a pre-dispatch gate `validate_tool_use` (output_validator.rs:45) for write_file/edit_file (path policy), patch_file (path + sed rules), send_email (recipient, CR/LF, size). Everything else is `_ => Allow` (line 136). Device commands are deliberately not checked here; the permission resolver handles them. History: before the `catalog.rs` fix, the validator matched the wrong SSH tool name and every SSH call fell through (catalog.rs header).

**bash_filter** (bash_filter.rs)
- Deny-list filter (`BashCommandFilter`, `is_allowed` line 215, `with_extra_denied` line 210) for local shell commands: newline injection, rm/rmdir/shred, mkfs/fdisk/parted/dd, shutdown/reboot/halt/init, kill/killall/pkill, sudo/su/doas, user/group mgmt, chmod/chown/chgrp, mount/umount, iptables/nft/firewall-cmd, systemctl mutating verbs, crontab -r/-e, plus user extras from setting `ai.bash.deniedCommands`. Pipes and redirects ARE allowed. It anchors on the line start (`^\s*rm`), so `ls; rm x`, `cd /; rm x`, `xargs rm`, `find -delete`, `python -c` and `curl | sh` are not caught by these patterns.
- IMPORTANT: it is NOT wired into background tasks. The only user is `POST /ai/bash-execute` (api.rs:4437-4560), used by the CHAT tool `run_bash`. Agent tasks have no shell tool at all.

**catalog** (catalog.rs): name predicates only, see above.

**MCP client support** (A/integrations/mcp/)
- `client.rs` (319 lines) uses the `rmcp` crate. Transports: stdio (spawns `config.command` + `args`, client.rs:115) and streamable-HTTP "sse" (client.rs:83-110). Manager API: connect, disconnect, is_connected, call_tool. REST: `/mcp/servers` CRUD, connect/disconnect/test/restart, `/mcp/tools/:id/enabled`, `/mcp/tools/:id/execute` (main.rs:1609-1625). Servers have a `server_type` label. Query strings in URLs are redacted from logs (NS-AGENT-15).
- `tool_wrapper.rs` adapts an MCP tool to the `Tool` trait, named `mcp_{server_id}_{tool}` sanitized to `[a-zA-Z0-9_-]` and capped at 128 chars, description prefixed `[MCP:type - name]`.
- Tasks: `load_enabled_mcp_tools` (executor.rs:574) joins `mcp_tools`/`mcp_servers` where both are enabled and registers them (executor.rs:246).
- Permissions: resolver treats unknown tools as Write (`_ => Effect::Write`, permissions.rs:~200), so MCP tools need approval in Auto and Ask and run freely in Go Nuts. Disabled-tool matching uses `settings_tool_name`, which does not know MCP names.
- Chat also supports MCP (`mcp:<server>:<tool>` names, `F/hooks/useAIAgent.ts:76,530-560`; per-tool enable toggles feed `enabledMcpTools`, `aiPermissions.ts:52,174`). Only MCP *client* exists; no MCP server.

---------------------------------------------------------------------
## 3. Permissions and approvals

**Where the rules live**
- Frontend resolver: `F/lib/aiPermissions.ts` (252 lines), `resolveToolPermission`. Used by chat, floating chat and inline popup (`processToolCalls`, useAIAgent.ts:3327).
- Backend port for tasks: `A/tasks/permissions.rs` `resolve()` (line ~140) and `PermissionContext::load` (line ~80). Its header says it is "the Rust port of the frontend resolver", so the logic is DUPLICATED in TS and Rust and the bash deny list is triplicated (TS `BUILTIN_BASH_DENY`, Rust bash_filter.rs, user setting).
- Mode names (`F/lib/aiModes.ts`): agent types `autopilot` ("Auto Pilot: all tools + bash, runs autonomously") and `overlord` ("all tools, asks before acting"). Per-type settings `ai.permissionMode.<type>`, `ai.disabledTools.<type>`, user-renamable via `ai.modes.<type>.name`.
- Background tasks always use the **Auto Pilot** type. The frontend mirrors `ai.permissionMode.autopilot` and `ai.disabledTools.autopilot` into the sidecar settings (`F/lib/aiSettingsMirror.ts`). So the task mode is whatever Auto Pilot is set to. Default when unset: Auto (permissions.rs:50).

**Modes** (aiModes.ts `PERMISSION_MODES`)
- Ask: every tool call needs approval (even reads).
- Auto: reads run; anything that changes state needs approval.
- Go Nuts (`yolo`): everything runs with no approval.

**Resolver order** (aiPermissions.ts `denyReason` then mode; permissions.rs `resolve`)
1. `ask_user` always allowed.
2. DENY in every mode, including Go Nuts: tool disabled in Settings -> AI Tools; MCP tool not enabled; structural topology edit without `ai.topology.allowStructuralEdits` (chat only); file-write tool without AI Terminal Mode (`ai.terminal_mode`); `run_bash` hitting the bash deny list (chat only); device command tools with a non-read-only command while Config Mode is off.
3. Mode: Yolo -> Allow; Ask -> Ask; Auto -> Ask if the call is a Write else Allow.
- Effect classification: SSH tool is Read when every command passes `CommandFilter`, else Write (only reachable with config mode); `query_devices`, `list_specialists`, `mop_execution`, `mop_analysis` and `mop_plan` list/get/export are Read; everything else (send_email, save_document, write tools, delegate_to_agent, ask-free MCP, mop_plan mutations) is Write (permissions.rs:~190-215). Frontend adds `http` effect for `call_api_resource` (GET/HEAD/OPTIONS read, else write).
- Notable: delegate_to_agent is a Write, so in Auto every delegation asks the user. In Go Nuts all of send_email, file writes (if terminal mode) and MCP run unattended. Read-only SSH is allowed in Go Nuts without any approval.

**Config Mode** (A/ai/config_mode.rs, 82 lines; EXEC-002)
- Server-side flag. `POST /ai/config-mode/enable` needs the master password; lasts `CONFIG_MODE_TTL_SECS = 300`, lazily expired (config_mode.rs:1-50). Routes main.rs:1860-1862. A single process-wide handle is shared by the API, chat and tasks, so enabling it for chat also lifts the read-only filter for ALL running background agents. The old design let the request body say `allow_config_changes`; that was removed as an XSS risk.
- With it on, `CommandFilter` is skipped and config commands become Writes (Ask in Auto/Ask, run in Go Nuts).
- `A/ai/safety.rs` (21 lines): 8 hard-coded prompt rules ("never destructive without human approval", verify after change, sanitize credentials, follow change management). These are PROMPT text only; enforcement is the code filters.

**Read-only filter** (tools/filter.rs, 307 lines)
- `CommandFilter::is_allowed` (filter.rs:204). Allow-list of first token: show, display, get, list, ping, traceroute, trace. Plus ~25 block regexes (EXEC-006): shell metacharacters `; & | \` $( > <`, newlines, vendor shell escapes (start shell, bash, cli, shell), `do <verb>`, configure, write, copy, reload, request system, factory-reset, format, boot system, archive/install, `no ...`, delete/erase, clear, `set`, commit, rollback, load/replace, hw-module reset, edit/top/exit. NOTE: `|` is blocked, so `show run | include x` is rejected for the agent (the chat prompt even suggests `| include`).
- Same filter guards `/ai/ssh-execute` (api.rs:4229-4260), `/ai/command-check` (the chat `run_command` PTY path), and the frontend copy `F/lib/readOnlyFilter.ts`.

**Approval service** (A/tasks/approvals.rs)
- `TaskApprovalService`: in-memory map of oneshot senders plus durable `task_interactions` rows. `request`/`request_full` park the task. Kinds: `Approval` and `Question` (Plan/Checkpoint are in the DB CHECK constraint but not implemented, approvals.rs:48-52). 600 s timeout (`APPROVAL_TIMEOUT`). FAIL-CLOSED: cancel, timeout or dropped receiver all become `Reject`. `resolve()` enforces that a Question answer can never satisfy an Approval.
- Concurrency permit is released while parked (permit.rs `PermitGuard::release/reacquire`) so waiting agents do not starve the 3-slot pool.
- API: `GET /tasks/:id/pending-approvals`, `GET /task-approvals` (list), `POST /task-interactions/:id/resolve` with typed body (approve / reject{reason} / answer / answer_structured) (main.rs:1648-1664, api.rs:14781-14850). Old `approve`/`reject` endpoints also exist.
- Approval is per single tool call; there is no "always allow this command", no per-device approval, no batch approval for tasks.

**Chat approvals** (frontend): `waitForApproval` (useAIAgent.ts:3295) sets `pendingCommands` and `agentState = 'waiting_approval'`. The user clicks Approve or Reject; reject skips the whole turn's remaining calls (NS-AI-13). Enterprise Controller can additionally return HTTP 202 (Ask) mid-turn, shown with the same card (useAIAgent.ts:3371-3380).

---------------------------------------------------------------------
## 4. Chat-integrated tools (A/ai/chat.rs, F/lib/agentTools.ts, F/hooks/useAIAgent.ts)

**How chat works**
- `POST /ai/agent-chat` (non-stream, chat.rs:1232) and the SSE variant (`agent_chat_stream_handler`, chat.rs:1391) take messages and tool JSON from the frontend, call the provider and return text/tool_use. The sidecar executes NO tools for chat. The frontend runs the loop: `while (!stopRequestedRef.current)` (useAIAgent.ts:3742), executes each tool via `executeTool`, appends results, and repeats until `end_turn` or no tool_use. There is NO max-iteration cap in the chat loop, only Stop. Conversation is trimmed to `ai.maxConversationMessages` (default 20, line 3748). Tool results are cut to 30,000 chars (line 521). Chat streams tokens, content deltas and thinking deltas (useAIAgent.ts:3987-4037); background tasks do not.
- Chat system prompt `AGENT_SYSTEM_PROMPT` (chat.rs:927-1031): "ACTIVELY USE tools", read-only only, paging-disable rules per vendor, topology-enrichment priority (NetBox/LibreNMS/Crawler first, SSH last). Also frontend `aiModes.ts` identity/addenda, AI Engineer Profile (A/ai/profile.rs) and live context.
- Tool definitions: `AGENT_TOOLS` + `TOOL_REGISTRY` in agentTools.ts (2112 lines). `getAvailableTools` filters by mode (standalone/enterprise), disabled tools, terminal mode, MCP toggles.

**Chat-only tools (no background-task equivalent)**
- Live-terminal: `list_sessions`, `open_session`, `run_command` (types into an OPEN PTY tab, so keeps shell state and works through jump hosts, but needs a visible connected tab), `get_terminal_context`, `set_session_cli_flavor`, `recommend_config`.
- Console (default-disabled): `open_console`, `run_console_command`. These type into a visible OOB console tab and refuse to act at login prompts, ROMMON or config mode, and never enter credentials (CHANGELOG 167; useAIAgent.ts:226-245).
- `run_bash` (agentTools.ts:187; `/ai/bash-execute` runs `sh -c` locally in the user's HOME by default, 30 s default, max 300 s, up to 10 commands; filter-checked). Chat has a local shell. Tasks do not. The tool text says "or jumpbox in enterprise mode".
- `ai_ssh_execute` (exec-channel SSH via `/ai/ssh-execute`, batch up to 10 commands, `timeout_secs` up to 300, output paging via `get_ssh_output` for 5 minutes; approvals service wired so it can prompt for unknown host keys, api.rs:4299). Compare the task tool: same mechanism, no host-key prompts, no paging, 8000 byte truncation.
- Documents: `list_documents`, `read_document`, `search_documents`, `save_document` (the task version only has save). `search_netstacks_docs`, `read_netstacks_doc`.
- Session context and memory: `add_session_context`, `list_session_context`, `save_memory`, `recall_memories` (persistent facts across chats). Tasks have no memory.
- Change control: `analyze_change_diff`, `suggest_pre_checks`, `validate_change_result`.
- Lookups: `lookup_oui`, `lookup_dns`, `lookup_whois`, `lookup_asn`. Discovery: `discover_neighbors`, `add_neighbor_to_topology`, `update_topology_device`, plus topology edit tools from `lib/topologyAITools.ts` (structural edits gated by `ai.topology.allowStructuralEdits`).
- Integrations: NetBox (`netbox_get_neighbors`, `netbox_import_topology`), LibreNMS (6 tools), NetStacks-Crawler (5 tools), `list_integration_sources`, API Resources (`list_api_resources`, `call_api_resource`, `propose_api_resource`, `propose_integration`, `create_integration_source`, `onboard_devices`).
- MOP: `create_mop`, `list_mops`, `get_mop`, `export_mop`, `import_mop` (tasks have `mop_plan` instead).
- Navigation: `navigate_to_{backup,device,mop,topology,settings}`, `open_terminal_session`.
- Enterprise-only: `search_knowledge`, `graph_node`, `graph_neighbors`, `graph_impact`, `graph_path` (run on the Controller), and config-backup tools (`search_config_backups`, `get_device_config`, `investigate_config_change`; `collect_device_backup`). Config-backup tools were dead in standalone (NS-AI-36).
- Agent bridge: `list_agent_definitions` and `spawn_agent_task` (useAIAgent.ts:3048-3150). Spawns a background task (or `runAgentDefinition`), then polls `getTask` every 3 s (backoff to 30 s) for up to `timeout_seconds` (default 300) and returns the task result into the chat. Stop releases the chat but leaves the task running (audit FE-2, later fixed).

**Tasks only**: `query_devices`, `send_email`, `mop_execution`, `mop_analysis`, `ask_user`, `delegate_to_agent`, `list_specialists`, and `edit_file`/`patch_file`/`write_file` through the task tool (chat reaches the same via `/ai/write-file`, `/edit-file`, `/patch-file`, main.rs:1837-1839).

**Summary table**: chat = interactive, streaming, no iteration cap, frontend loop, wide tool set (~60 tools), local shell, live PTY, memory. Task = headless, non-streaming, 15 iterations, Rust loop, ~13 tools, no shell, new SSH connection per command, no memory, step transcript.

---------------------------------------------------------------------
## 5. UI: how the user saw and steered agents

- **AI side panel** `F/components/AISidePanel.tsx` (1895 lines; variants side panel and full `tab`). Chat transcript with streaming text, optional reasoning (`AIReasoningBlock.tsx`), tool activity (`AIActivityGroup.tsx` = one card per run of tool calls, open while running, folded after; `AIToolCallRow.tsx` = status icon, call, session, collapsible result; failures start open). Header shows the mode names (Auto Pilot / Overlord) and permission mode, provider/model picker, conversation history (`aiConversations` API, last conversation id in localStorage), quick actions, token tracker, `PromoteToTaskDialog` button. State chips from `STATE_LABELS` (AISidePanel.tsx:200: thinking, executing, waiting_approval, ...). Stop button.
- **AI chat tab** (`type: 'ai-chat'`, App.tsx:192, 2334): the same panel rendered in a main-window tab. Pop-out window `PopoutAIChat.tsx` (29 lines) renders the tab variant in a separate window, WITHOUT terminal callbacks (cannot reach open terminals).
- **Floating chat** `AIFloatingChat.tsx` (468 lines): small floating window attached to a terminal; gets terminal output context, session name/id, selected text, auto-sends a seed prompt ("Ask AI" help). **Inline popup** `AIInlinePopup.tsx` (480 lines): popup for a terminal selection. All use the shared `useAIAgent` hook and `AIApprovalCard`.
- **Approval card** `AIApprovalCard.tsx` (62 lines): "Approval Required (N)" header, per call the session name or tool, the command in a code block and the reason, buttons Approve / Approve All / Reject (platform-ordered). Same card for panel, floating chat and popup.
- **Interaction panel** `InteractionPanel.tsx` (+css): global, mounted once in `AppShell.tsx:26`. Polls `GET` pending interactions every 750 ms (backs off to 5 s idle, pauses when the window is hidden) and shows a QUEUE of background-agent parks: `approval` (Approve/Reject) and `question` (free-text answer or choice chips). Full panel only when the active tab type is `agent-run` or `ai-chat`; otherwise a smaller form (collapsible). Disabled in enterprise (Controller owns interactions). `F/api/taskApprovals.ts`.
- **Agents panel** `AgentsPanel.tsx` (971 lines): task list (status, progress, relative time, cancel, delete, rerun, context menu), agent-definition list with create/edit/delete (`AgentDefinitionForm.tsx`), a run-prompt box (`AITabInput`), a log viewer (`TaskLogViewer`, line 189) with the transcript, and Cancel Task. In Enterprise adds Tasks/Schedules tabs (`ScheduledTasksPanel.tsx`, 437 lines).
- **Agent run tab** `AgentRunTab.tsx` (409 lines, tab type `agent-run`): full view of one run: prompt, status, `AgentActivity` feed, final result, "Activity / Both / Workflow" toggle (line 70), open created documents (`onOpenArtifact`), "continue in chat" (`onContinueChat`), pop-out. Pure view: closing it does not stop the run.
- **AgentActivity** `AgentActivity.tsx` (201 lines): Xcode-style feed of transcript steps: Thinking, Command (exact command in a terminal row), Result, Error, with tool chip, line counts, live pulse, autoscroll; thinking steps only if `ai.showThinking`; "unavailable" notice in enterprise (Controller has no transcript route).
- **Several agents at once**: (a) `AgentsPanel` task list lists all tasks with live status from `useAgentTasks` (singleton WS `/ws/tasks`, REST polling every 5 s in enterprise; `hooks/useAgentTasks.ts:166-420`), including queued/running counts. (b) `AgentWorkflowGraph.tsx` (186 lines) + `SubagentNode.tsx` (169) + `lib/subagentGraph.ts`: pan/zoom canvas of a parent and its delegated children (tidy-tree layout from `parent_task_id`/`root_task_id`), nodes draggable/resizable/expandable, each embedding that child's live `AgentActivity`; double-click opens the child as a tab. (c) `InteractionPanel` queues approvals from all agents. There is NO combined multi-agent dashboard or cross-agent timeline apart from the list and the per-root graph.
- **Progress**: `AIProgressPanel.tsx` (193 lines, a collapsible log/progress bar for background topology enrichment, not agents), per-task `progress_pct` bar in the list, `PromoteToTaskDialog.tsx` (241 lines; promotes a chat into a task with "With Context", capped trailing messages and per-message output caps).
- **Settings**: `AISettingsTab.tsx` (2460 lines) holds provider keys/models, per-agent-type permission mode, AI Tools enable/disable per category (`TOOL_CATEGORIES`), bash deny list, MCP servers (`McpServersSection.tsx`), prompts, agent config (`ai.agent.model/temperature/maxTokens/maxIterations` mirrored to `ai.agent_config`), config mode controls. `AIEngineerSettingsTab.tsx` / `AIMemoryTab.tsx` for the engineer profile and memories.
- Enterprise extras: `ProfilingAgentsPanel.tsx` / `ProfilingAgentChat.tsx` (Controller "profiling agents": provider, model, cycle_model, proactive channels; configured in the Admin UI), `remoteAgent.ts` deploys a NetStacks agent to a remote host over an SSH tunnel (not an AI agent).

---------------------------------------------------------------------
## 6. Credentials and devices

- Background agents NEVER use open terminal sessions or the user's PTY. They address devices by saved session id (`session_id` from `query_devices` / `list_sessions`), and each command opens a fresh SSH connection from the sidecar process (exec channel, no PTY). Chat `run_command` is the opposite: it types into an already-open terminal tab (so it reuses the live login, jump host and shell state).
- Credential resolution (ssh_command.rs:73-100, ssh/mod.rs:108): `provider.get_session(id)` -> `get_profile(session.profile_id)` -> `get_profile_credential(profile_id)` from the encrypted vault -> `build_ssh_config_from_session` -> `SshConfig{host, port, username, auth: Password | KeyFile{path,passphrase}, legacy_ssh}`. Errors: missing password/key path. The credential never goes to the LLM from the tool path (the LLM only sees command output, scrubbed by `SanitizingProvider`).
- A locked vault used to surface as "No password found" (NS-AGENT-2, RC-4, fixed).
- No jump-host/bastion support in the task path (`SshConfig` has none; sessions carry `jump_host_id`/`jump_session_id`, models.rs:120-124, used by the terminal and discovery, not by `execute_command_on_session`). No SNMP, no telnet/serial/console in tasks. Console is chat-only and tab-bound.
- Vendor prompts, paging and CLI flavor are not handled in exec mode for tasks (no `terminal length 0`, no enable-mode). `cli_flavor` is only used as a device filter.
- Host keys: tasks use TOFU-accept for unknown keys, refuse changed keys, with no user prompt; chat `ai_ssh_execute` can prompt (approvals wired).
- Sanitizer (A/ai/sanitizer.rs, 924 lines): redacts passwords, SNMP communities, keys, etc. from everything sent to the provider (wrapping provider in tasks and in chat via `wrap_provider`, chat.rs:27). Bug history: group references `${1}` were not expanded (NS-AI-32, fixed).
- Enterprise: tasks run on the Controller, not the sidecar; credentials come from the Controller. `execute_ssh_command` on the Controller has its own CommandFilter (aiPermissions.ts:55-61 comment), and the Controller returns HTTP 202 for server-side approval.
- LLM provider keys: `load_ai_config_from_provider` (chat.rs:822): anthropic, openai, ollama, openrouter, litellm, custom; per-agent provider/model overrides.

---------------------------------------------------------------------
## 7. Known weaknesses (docs, bugs, audit, code comments, and my own reading)

**Documented and fixed (history shows the failure modes)**
- EXEC-002 config mode was a self-asserted request flag; now server-side, password-gated, 5 min TTL (config_mode.rs:1-12).
- EXEC-003 write tools could overwrite authorized_keys, sudoers and so on; path deny list added (write_helpers.rs:33-60).
- EXEC-005 sed `e/w/r` flags gave RCE; restricted to one `s///` (write_helpers.rs).
- EXEC-006 read-only filter bypasses via `;`, newline, vendor shell escapes, `do`, etc. (filter.rs:25-40).
- EXEC-009 LLM output validator; catalog.rs says every SSH call used to slip past it because the tool name did not match.
- EXEC-016 email flood and header injection; rate limit added. EXEC-017 per-call approval for tasks.
- NS-API-8 `POST /tasks` blocked on the semaphore (30 s timeout, duplicate tasks); NS-AGENT-13 register/unregister race; NS-API-10 `ai.terminal_mode` had no writer and two readers disagreed (tracker row 157: "still no Settings UI writer, add a toggle or delete the feature"), so the write tools were unreachable.
- NS-AI-5 closing a popup did not stop the agent (tool commands kept running); NS-AI-6 batch `run_command` crashed the loop; NS-AI-8 Stop left orphan `tool_use` (provider 400); NS-AI-13 send allowed during `waiting_approval`; NS-AI-31 providers dropped system messages (agents ran without instructions); NS-AI-33 onboarding hijacked normal chat; NS-AI-36 enterprise backup tools offered but unimplemented; NS-AI-37 tool results invisible in the panel; FE-2 `spawn_agent_task` poll ignored Stop; FE-12 module-level `toolNameMap` shared across hook instances.
- MCP: URL tokens logged (NS-AGENT-15), Auth None ignored on edit (NS-API-9). CHANGELOG 259-263 lists several chat-loop fixes.
- `docs/agent-orchestration-implementation-plan.md` status: sub-agents implemented, but "Pending: GUI test on Mac" and UI for the chat Assistant's children "deferred".
- `docs/autonomous-agents-implementation-plan.md` (2474 lines, Features A glass-box and B two-way interaction) is the design record; the code has Plan/Checkpoint interaction kinds and "autonomy dial" marked as FUTURE (approvals.rs:48-52, 99-101).

**Still true in the code (from reading it; not in a tracker)**
1. No max-iteration cap, budget or cost limit on the chat loop. Task cap is 15 steps and there is no token/cost/time budget per task.
2. Tasks have no persistent memory, no shared context between parent and child, and the ReAct history is lost on restart. Running tasks are not recovered after a crash.
3. Non-streaming provider calls in tasks, so the UI only shows steps once each model turn ends.
4. SSH tool: new connection per command, exec channel (no PTY, no enable mode, no paging, no session state), 8000 byte truncation (so large outputs are lost, with no paging tool as chat has), no jump host, no TOFU prompt, `|` blocked (so no `| include` filtering of long output). The batch comment claims one connection but it does not.
5. Read-only gate is regex/first-token based. Real devices differ in verbs; allow-list is only show/display/get/list/ping/traceroute/trace. Misses vendor-specific read commands (`admin display`, `monitor`, `request ... show`, `run show`, `/ip` style MikroTik) and Junos pipes. Config Mode is global and time-boxed, applying to all agents at once.
6. `bash_filter` is a leading-token deny list (see section 2); chat `run_bash` runs `sh -c` with full user privileges and pipes/redirects allowed, so exfiltration or damage via `cd; rm`, `find -delete`, `curl | sh`, `python -c` is possible in Go Nuts or after one Approve.
7. Permission resolver is duplicated in TS and Rust and can drift (permissions.rs header, aiPermissions.ts header). MCP tools and delegate_to_agent are blanket Writes; no per-tool or per-argument policy; no "remember this approval"; Go Nuts runs send_email, MCP and file writes with no approval.
8. Auto Pilot settings govern all background tasks; agent definitions cannot narrow tools, devices or permission mode. No device scoping (an agent can reach any saved session).
9. Concurrency fixed at 3, global semaphore, no priorities or per-agent limits; delegation is blocking and sequential; no fan-out/join; children inherit nothing but the prompt; timeouts (300 s) leave orphan running children.
10. `query_devices` "site"/"role" are name substring guesses. There is no inventory/tag model.
11. Approvals use 750 ms polling (InteractionPanel), not push; task WS has a 100-event buffer so lagging clients drop events; progress percentage is synthetic. Interaction approvals vanish on restart (expired).
12. Enterprise parity gaps: no transcript route, no cancel by WS, scheduling only via Controller, interaction panel disabled, "delete" only hides a task locally.
13. `mop_execution` cannot run a MOP; execution requires the UI. MOP step success was previously "SSH returned a prompt" (NS-MOP-2, fixed) and assertions did not run.
14. Prompt-injection surface: device output flows straight back to the model; defences are the validator, filters and approval, not output tagging. The SMTP tool has no recipient allow-list.
15. `ai.agent_config` model/provider are global, so a task using a different provider than chat needs the settings mirror to be set; settings drift is a recurring bug class (RC-8, NS-AI-1/2/3/34/35).
