# 03. Security

> Status: draft 2026-11-29. Covers the vault, secrets in memory and logs, the AI sanitizer and host keys. Enterprise authentication is in `docs/04-enterprise-client.md` §3.

## 1. Threat model in one paragraph

The laptop is the user's. The attacker is another process running as the same user after the vault is locked, a thief with the disk, a device whose output is hostile (escape sequences, prompts), a model provider that must not see credentials, and a network peer impersonating a device or a controller. We do not defend an unlocked vault against same-user code; we do make sure nothing secret is at rest unencrypted, nothing secret is written to logs or clipboard history, and no command runs on a device unless the user pressed Enter.

## 2. The vault

### 2.1 Primitives

Same baseline as the controller (spec 04 §1): Argon2id, XChaCha20-Poly1305, HKDF-SHA256, 32-byte keys, OS CSPRNG. Crates: `argon2` 0.6, `chacha20poly1305` 0.11, `hkdf`, `sha2`, `zeroize`, `secrecy`.

### 2.2 Key hierarchy

```
master password ──Argon2id(m=128 MiB, t=3, p=1, salt 16 B)──▶ KEK_pw
"remember on this device" ─▶ random 32 B device key in the OS keychain ─▶ KEK_dev
                                             │
vault data key VDK (random 32 B) ◀── unwrapped by KEK_pw or KEK_dev (XChaCha, AAD "vdk-wrap/v1")
                                             │
per-record key = HKDF-SHA256(VDK, info = len(kind) || kind || len(record_id) || record_id)  ─▶ XChaCha20-Poly1305 per value
```

- `KEK_pw` is derived from the master password with stored parameters. Parameters are stored with the envelope so they can be raised later; unlock re-wraps when they differ (spec 04 §1 does the same for password hashes).
- `VDK` never leaves the process and is zeroized on lock. Changing the master password re-wraps the VDK only; records are not rewritten. Rotating the VDK (settings → "Re-encrypt vault") rewrites every record in one transaction.
- `KEK_dev` exists only when the user turns on **Remember on this device**. It is 32 random bytes stored in the OS keychain through the `keyring-core` store crates (macOS Keychain, Windows Credential Manager, Linux Secret Service). The keychain holds a key, never the password, so a same-user read of the keychain item yields nothing useful without the vault file, and the vault file yields nothing without the keychain. Biometric gating of that item is v2 (needs platform code).
- Per-record keys bind the ciphertext to its record: AAD is `len(kind) || kind || len(record_id) || record_id || revision`. Moving a blob to another row fails authentication.

### 2.3 Envelope

Stored in `store.db`, table `vault_records(id, kind, revision, envelope BLOB)` and one row of `vault_meta`:

```
vault_meta.envelope (CBOR, versioned):
  { v: 1, kdf: {alg: "argon2id", m_kib, t, p, salt}, wraps: [ {by: "password", nonce, ct}, {by: "device", keychain_id, nonce, ct} ], check: {nonce, ct} }
vault_records.envelope (binary):
  u8 version=1 | u8 alg=1 (xchacha20poly1305) | [u8;24] nonce | ciphertext || tag
```

`check` is the constant `netstacks-native vault v1` encrypted under the VDK (AAD `vault-check/v1`); a wrong password fails before any record is touched: the first failure signal is the authentication tag of the password wrap, and `check` then confirms the unwrapped VDK. Both wraps use AAD `vdk-wrap/v1`. The record AAD is `len(kind) || kind || len(record_id) || record_id || revision` and the HKDF info is `len(kind) || kind || len(record_id) || record_id`. Lengths are 4 big-endian bytes and the revision is 8, so the encoding is unambiguous for any kind or id. Nonces are 24 random bytes. Record kinds: `credential-profile`, `session-override`, `ssh-key` (imported private keys, OpenSSH format, passphrase stripped on import or kept encrypted as the user chooses), `api-key`, `mapped-key`, `controller-profile-secret` (nothing today; reserved for a remembered controller password if the owner ever wants it; default is never).

### 2.4 Lifecycle

- **Create:** 12 characters minimum (same as the controller), checked case-insensitively against the embedded common-password list the controller uses (same SecLists derivation), no composition rules. The list is `crates/nsn-vault/data/common-passwords.txt`, copied unchanged from the controller repository file `server/crates/netstacks-auth/data/common-passwords.txt` (`netstacks_auth::password::COMMON_PASSWORDS`): SecLists `xato-net-10-million-passwords-1000000.txt` at revision `e6b76a2dcacb52442672399a549f44947548b30d` (MIT, licence beside it), entries of 12 or more characters only, lowercased, deduplicated, control-character lines dropped; 46,146 entries, SHA-256 `463363d6be260dec0b2bb9cbad7a808811cfadc55436afb245312f3c336528a1`. Length counts characters, not bytes.
- **Unlock:** password, or the device key when remembered. Five consecutive wrong passwords start a 60 s cooldown; each further wrong password after it doubles the cooldown, up to 15 minutes. The count lives in memory, resets on a correct password, and attempts during a cooldown are refused without running Argon2. Argon2 runs on the blocking pool; the UI shows progress.
- **Lock:** on idle (default 15 min, configurable), on OS sleep where the toolkit reports it, on explicit lock, and on sign-out of the last controller profile when the user chose that. Lock zeroizes the VDK and every cached `Secret`.
- **Wipe:** typed confirmation, deletes `vault_meta` and all records and the keychain item. As built (M2-T14, `VaultService::wipe`, Settings > Security > Wipe Vault…): a danger alert asks for the text "wipe vault", then the vault is wiped and locked. If only the keychain item cannot be removed the vault data is still gone and the error is `vault.keychain.cleanup`. Profiles keep their metadata with their secrets cleared. A secret mapped key keeps its chord and description and reads "Command cleared by Wipe Vault" (`MappedKey::cleared`); firing it types nothing, and saving it with `KeepSecret` is refused until a command is typed again.
- **Workspace state holds no secrets.** The palette history (`app_state` key `palette.history`) stores command and session ids only, never typed text. A saved layout (`window_layouts`, id prefix `layout-`) holds targets only, with no secret and no terminal content.
- **Linux without a Secret Service:** "Remember on this device" is unavailable and says why; everything else works.

### 2.5 Backups and seeds

Two exports, as today: a full backup (`VACUUM INTO`, envelopes stay encrypted, the keychain key is not included, so a restore needs the master password) and a shareable seed (every `vault_records` row and `vault_meta` removed, host keys kept, settings kept). Import stages the file and swaps it at next start after a timestamped backup.

As built (M2-T15, `nsn-store` `transfer.rs`, `DataFiles`, Settings > General > Data): **Export Backup…** is `VACUUM INTO` a file created 0600 first, so the envelopes stay encrypted and the keychain key is not in it; restoring needs the master password. **Export Seed…** is a backup, then in the copy `vault_records`, `vault_meta`, the clipboard history (`clips`), the recordings' index rows and the `sessions.recents` setting are deleted (references to the vault clear through `ON DELETE SET NULL`) and the copy is vacuumed again so freed pages hold nothing; host keys and settings are kept, and recording and log files are not part of either file. **Import Database…** opens the file read-only, refuses a newer `user_version`, a non-database, a missing table or a failed `quick_check`, and stages `store.db.incoming`; the swap at the next start re-checks it, backs the current database up to `store.db.bak-<YYYYmmdd-HHMMSS>`, removes `-wal` and `-shm` and renames it into place. **Factory Reset…** (typed "factory reset") stages an empty database; its backup is the swap's. Session exports (JSON 2.0 and CSV) hold no secret: a credential profile and a jump host are given by name. The canary test scans the exported backup and seed with the data directory and asserts the seed holds no vault row.

### 2.6 Migration from the old vault

The old format (verified from `netstacks-credential-vault` 0.1.0): no file, blobs in `netstacks.db`; each blob is `salt[32] || nonce[12] || AES-256-GCM(ciphertext || tag[16])`, key = Argon2id(default params: m=19456 KiB, t=2, p=1, 32-byte output) over the raw password bytes with that blob's salt; no AAD; one global salt in practice; `vault_config.verification_data` decrypts to `COCKPIT_VAULT_OK`. Secret tables: `credentials(session_id, encrypted_data)` and `profile_credentials(profile_id, encrypted_data)` holding JSON `{password, key_passphrase, snmp_communities}`, `api_keys(key_type, encrypted_data)` raw strings, `mapped_keys.command_encrypted`, `cert_auth_state.private_key_encrypted`.

The importer (first run, or Settings → Import from NetStacks Terminal) reads the old database read-only from its known locations (`NETSTACKS_DB_PATH`, else `db_path` in `<data_local>/netstacks/config.json`, else `<data_local>/netstacks/netstacks.db`; `com.netstacks.terminal` holds only the webview's runtime files and is never read), asks for the old master password, verifies against `vault_config`, decrypts each blob with `aes-gcm` 0.11 and `argon2` 0.6 (the old parameters are stated explicitly, not defaults), and writes the records into the new vault under the new key hierarchy. Sessions, folders, profiles, jump hosts, tunnels, highlight rules, snippets, custom terminal themes and settings are copied from the old tables. The old database is left untouched; the user deletes it. Key files referenced by path are imported into `ssh-key` records when the file exists, else the path reference is kept. `~/.ssh/known_hosts` entries the old app wrote (`host:port key` lines) can be imported into the host-key store; the file is never written.

As built (M2-T17): `OldVault` (`nsn-vault`, `old_format.rs`) verifies the password against `vault_config.verification_data` and decrypts with Argon2id v0x13 (m=19456, t=2, p=1, 32 bytes, stated explicitly) and AES-256-GCM, caching one key per salt; the password and every plaintext are `Secret` or `Zeroizing`. The old database and its `-wal` and `-shm` are copied into a 0700 folder `netstacks-import-*` in the data directory and opened read-only; the folder is removed when the read ends, and the originals are never opened for writing (a test compares their hash). Decrypted values go straight into new vault records and are never returned: `{profile}:password`, `{profile}:key` (the key file's bytes, kind `ssh-key`), `{profile}:key-passphrase`, `{profile}:snmp-communities` (a JSON array), `{session}:override` and `{session}:override-passphrase`, `mapped-key:{id}`, and the old `key_type` (`ai.anthropic`) for API keys. A wrong old password is refused before anything is written, a locked or missing vault stops the import with the vault modal, and a second run skips rows whose old id exists. Warnings name the profile or session and never carry a value.
## 3. Secrets in memory and logs

- Every secret is a `Secret<T>` (`secrecy`) with `Zeroize`. `Debug` and `Display` print `[REDACTED]`. Serialization of a `Secret` is a compile error except through the vault's encryptor.
- Secrets never cross to the UI thread except user input travelling runtime-ward. Password fields hold `Secret<String>` and clear on close.
- The sanitizer's credentials-only mode scrubs clipboard history and session logs before storage, as the old app did for clips. Recording files are written as asciicast and hold **output only**, scrubbed by the same credentials-only scrubber. Typed input is never recorded, because the client cannot reliably tell a remote echo-off prompt from an ordinary one (owner decision, 2026-12-01). Commands still appear when the device echoes them.
- **Credentials-only scrubber (built in M1-T7).** `nsn_ai::scrub_credentials` is the first slice of the sanitizer: rules 1 to 15 of §4.3 (rule 16 and the optional rules are `nsn_ai::Sanitizer`, §4.3). Clipboard history calls it before anything reaches the store; the tab title kept as a clip's provenance is scrubbed too. The rule table is versioned (`nsn_ai::RULESET_VERSION`), compiled once, and a rule that does not compile fails a unit test. The corpus test (`crates/nsn-ai/tests/corpus.rs`) holds at least two forms per rule across IOS, IOS XR, NX-OS, EOS, Junos and PAN-OS. The patterns descend from the NetStacks Terminal agent's mandatory table (`agent/src/ai/sanitizer.rs`); the controller repository has no sanitizer to reuse. Extensions beyond the old table, each with a corpus form: an optional type digit and the EOS `sha512` word on `enable secret`, `privilege` and `role` words between `username` and `secret`, two-digit hash types, the AES key length in SNMPv3 `priv aes 128 KEY`, IOS XR `key-string password KEY`, an unterminated PEM block (redacted to the end of the text), and Junos values with or without quotes.
- **Logging (built in M1-T7).** `nsn-log` writes `tracing` events at `INFO` to a daily-rotating file `logs/netstacks.<date>.log` in the data directory (14 files kept) through a background writer, started by `main` before anything else. The mechanism that keeps a secret out of a field name is compile-time:
  - Only `nsn-log` depends on `tracing` (a test checks every manifest), so the only way to log is its macros `info!`, `warn!`, `debug!`, `error!` and `span!`.
  - Those macros take `name = value`, `name = %value` or `name = ?value` fields and a message literal, and turn every field name into a `LogField`. `LogField::new` is a `const fn` that panics for a name containing `password`, `secret`, `token`, `key`, `passphrase`, `cookie` or `authorization` in any case; the macros evaluate it in a `const` item, so a forbidden name fails the build (`error[E0080]`). The `compile_fail` doc-tests in `nsn-log` prove it.
  - Spans carry ids only: `ssh_session` has the session id and the endpoint, `local_shell` the session id. Messages are literals; no format string over user data.
  - What the check cannot see is a secret *value* put under an innocent name. The canary below covers that; code review covers the rest.
  Controller tokens and cookies live only inside the HTTP client's memory.
- No telemetry.
- Canary test (same idea as spec 04 §11): unique markers injected into a password, a key passphrase, an API key and device output must not appear in logs, clips, recordings, the vault file in plaintext, or the on-disk SQLite pages (checked by scanning the files after a run). `crates/nsn-backend-local/tests/canary.rs` does this for M1: markers for the SSH password (stored in the vault and typed at a prompt), a wrong password, an encrypted key's passphrase, the vault master password and a device-printed `snmp-server community` secret; four sessions through `LocalBackend` against the in-process `russh` server; the device line copied into clipboard history; then every byte of `store.db`, `-wal`, `-shm` and the log files, the vault rows and the clips rows scanned for each marker as UTF-8, UTF-16LE and hex, before and after the database closes. Controls keep the scan honest: the vault must still decrypt to the password, the log must show the sessions, and a scanner self-test plants each encoding. API keys and recordings are not exercised yet (no code path exists); M2 adds them to the canary when they land. M2-T12: Broadcast Command resolves each target's password inside the runtime (`SessionSecrets`), never prompts, trusts host keys only from the trust store and stores nothing; `Rig::broadcast_a_command` in the canary covers it. M2-T13: a secret mapped key's command is a `mapped-key` vault record (`mapped-key:<id>`, §2.3) and its `mapped_keys` row holds no command; the canary saves one with a marker command (`Rig::keep_a_mapped_key`), reads it back through Reveal, and counts seven vault records where it counted six. A secret mapped command is resolved from the vault in the session task's forwarder (`TermInput::MappedKey`, `docs/01` §3), so it never reaches the UI thread; Guard checks the resulting bytes in the backend like typed input. A key that cannot be resolved (a locked vault, a deleted key) types nothing.

## 4. The AI assistant and its sanitizer

### 4.1 Boundary

The assistant **proposes**. Its output is text and, when it suggests a command, a typed `Proposal { command, read_only: bool, rationale }` rendered as a chip in the popover. Choosing a chip places the command in the terminal's input line; nothing is sent until the user presses Enter in the terminal. There is no tool-use path that executes anything: no shell, no file writes, no email, no subagents, no scheduled runs. The old app's "never execute destructive commands" rule was a prompt sentence; here it is the absence of an execution path.

### 4.2 What the model sees

Context is assembled by `nsn-ai::context` from: the last N visible lines of the focused terminal (user-set, default 200), the engineer profile and knowledge pack, and the conversation. Every string passes through the sanitizer before it leaves the process, including the user's own message and any structured field. The popover shows the sanitizer status: rules on, counts of redactions in the last request, and a **Preview what the assistant sees** action that shows the exact sanitized payload.

### 4.3 Rules

Mandatory, always on, order preserved from the old implementation (all case-insensitive; `${1}[REDACTED]` keeps the prefix):

1. `(enable\s+(?:secret|password)\s+(?:\d\s+)?)\S+` (extended: the type digit is optional, which the old rule missed)
2. `(password\s+[07]\s+)\S+`
3. `(username\s+\S+\s+(?:secret|password)\s+(?:\d\s+)?)\S+` (new)
4. `(snmp-server\s+community\s+)\S+`
5. `((?:auth|priv)\s+(?:md5|sha|sha-?\d*|des|aes|aes128|aes192|aes256)\s+)\S+`
6. `((?:tacacs|radius)(?:-server)?\s+.*?key\s+(?:\d\s+)?)\S+`
7. `(key-string\s+(?:\d\s+)?)\S+` (new: IOS key chains)
8. `((?:ip\s+ospf|isis|neighbor\s+\S+)\s+(?:authentication-key|message-digest-key\s+\d+\s+md5|password)\s+(?:\d\s+)?)\S+` (new: routing protocol keys)
9. Juniper `(secret\s+")(\$9\$[^"]+)`, `(encrypted-password\s+")([^"]+)`, `(authentication-key\s+")([^"]+)` (new)
10. Arista `(secret\s+(?:sha512|0|5|7)\s+)\S+`
11. Palo Alto `<password>…</password>`, `<key>…</key>`
12. PEM private key and certificate blocks → `[PRIVATE-KEY-REDACTED]`, `[CERTIFICATE-REDACTED]`
13. `((?:api[_-]?key|api[_-]?token|bearer|access[_-]?token|auth[_-]?token)\s*[=:]\s*)['"]?[A-Za-z0-9_\-/.]{20,}['"]?`
14. `AKIA[0-9A-Z]{16}` → `[AWS-KEY-REDACTED]`; `(aws_secret_access_key\s*[=:]\s*)\S+`
15. `((?:password|passwd|pass|pwd)\s*[=:]\s*)\S+`; `((?:secret|shared[_-]?key|pre[_-]?shared[_-]?key)\s*[=:]\s*)\S+`
16. **Known-secret match (new):** every secret the vault has resolved for the open sessions (passwords, communities, passphrases) is matched byte-for-byte and replaced, the way the controller's SSH adapter refuses opened secrets in requests (D-069). This catches a password echoed by a misconfigured device regardless of pattern.

Optional, off by default, per user: IPv4 and IPv6 addresses, MAC addresses, hostnames (including prompt hostnames and the open sessions' names), usernames, custom patterns. The **allowlist** applies only to optional rules; the old behaviour, where an allowlist entry could defeat a mandatory rule, is removed.

A rule that fails to compile is a unit-test failure, not a runtime log line. The rule set is a versioned table in `nsn-ai`, and the popover shows its version.

**Built (M1-T7, finished in M3-T1).** `nsn_ai::scrub_credentials` is rules 1 to 15; `nsn_ai::Sanitizer` is the whole of §4.3. `RULESET_VERSION` is 2.
- **Rules 1 to 15** gained sub-forms in M3-T1, each with corpus forms: `2b` (a line `password cisco` with no type, only a line that is the word and one value), `8b` (`ntp authentication-key N md5 KEY`), `8c` (`crypto isakmp key KEY`), `9d` (Junos `pre-shared-key ascii-text "KEY"`). The assignment forms of 13, 14b and 15 now allow only spaces and tabs around `=` or `:`, so the `Password:` prompt no longer redacts the first word of the next line.
- **Rule 16** is `KnownSecrets`: a shared handle the runtime registers secrets in per owner (a session id), releases when the session closes (`release`) and empties when the vault locks (`clear`). Secrets under 4 bytes are not registered (they would redact ordinary words). Matching is byte for byte and also finds the secret split by a line wrap (`\r\n`, `\n` or `\r`, or the same written as escapes inside a JSON string), followed by a CR, and JSON-escaped (quotes, backslashes, control characters, `\/`, `\uXXXX`). Every stored byte and every precomputed spelling is `Zeroizing`; `Debug` prints a count. It runs before rules 1 to 15 and once more as a final sweep.
- **Optional rules** (`OptionalRules`, all off by default): IPv4 (netmasks, wildcard masks and pieces of a longer dotted number are not addresses), IPv6 (a candidate must parse as an address, so `12:30:45` and `std::fmt` are left alone), MAC (colon, dash and Cisco dotted, one placeholder for one address in any notation), host names (dotted names, prompt names including IOS XR `RP/0/RP0/CPU0:` prompts and `user@host`, `hostname` and `host-name` lines, the open sessions' names, and every name learned from a line or prompt, wherever else it stands alone), user names (`username` lines and Junos `login user` and `user NAME {`). Each replaces with a placeholder numbered per kind in order of first appearance, stable inside one `RequestSanitizer` and gone with it (`[IP-1]`, `[HOST-2]`); the map is never stored.
- **Custom patterns and the allowlist.** A custom pattern compiles with a 256 KiB size limit, a 1 MiB DFA limit, a nest limit of 50 and a length limit of 1024; it must not match the empty text. `Sanitizer::new` fails closed, returning one `CustomPatternError` per refused pattern, and `check_custom_pattern` validates one pattern for the settings page; nothing panics. The allowlist (a match containing an entry, case-insensitive, is kept) is consulted only by the optional rules and custom patterns. A match that overlaps a mandatory marker (`[REDACTED]`, `[PRIVATE-KEY-REDACTED]`, `[CERTIFICATE-REDACTED]`, `[AWS-KEY-REDACTED]`) is left alone, so no optional rule or custom pattern alters text a mandatory rule replaced.
- **`Sanitized<T>`** has a private constructor (`compile_fail` doc-tests prove it). `RequestSanitizer::text` and `::json` (every string value and key) are the only ways to make one; provider clients (M3-T2) accept nothing else. `RequestStatus { rules_version, redactions }` is the popover's status; M3-T3 maps it to `nsn_core::SanitizerStatus`.
- **Tests.** `crates/nsn-ai/tests/corpus.rs` (rules 1 to 15), `tests/sanitizer_corpus.rs` (rule 16 in the echoed, wrapped and JSON forms, a multi-line PEM, two forms per optional rule across IOS, IOS XR, NX-OS, EOS, Junos and PAN-OS, a whole configuration per family, and a near-miss list that must come back unchanged) and `tests/properties.rs` (sanitizing twice changes nothing more; no output holds a registered secret in any matched spelling; optional rules and a hostile custom pattern never change the markers a mandatory rule left). The merge gate is zero misses and zero false redactions on the near-miss list.
- **Known limits.** A line that is only the word `password` and one other word is read as rule 2b. `username` followed by an English stop word is not a user name. A custom pattern match that would swallow a marker is skipped, not applied around it.

### 4.4 Read-only classification

A proposed command is labelled read-only when its first token is one of `show`, `display`, `get`, `list`, `ping`, `traceroute`, `trace`, `monitor` and none of the deny patterns match (configuration modes, `write`, `copy`, `reload`, `clear`, `no`, `delete`, `set`, `commit`, `rollback`, pipes to shells, redirections, newlines). Anything else is labelled **changes device state**, with an orange chip. The label is advice; Enter is still the user's.

## 5. Host keys

### 5.1 Store

Table `host_keys(endpoint_host, endpoint_port, key_type, public_key, fingerprint_sha256, first_seen, last_seen, source)`. Several keys per endpoint, as OpenSSH allows and as the controller keeps up to 64 per endpoint. `source` is `first-use`, `pinned`, `imported`, or `controller`. Lookups are by `(host, port)` with the host as typed, lower-cased; an IP literal and a name are different endpoints. The user's `~/.ssh/known_hosts` is never written; import is one-way and keeps the hashed entries out (they cannot be matched without the salt per host, and the old app never wrote hashed lines).

### 5.2 Decision

`HostKeyStore::decide(endpoint, presented)` returns `Known` when the key type and bytes match a stored record, `Prompt(Unknown)` when the endpoint has no key of that type, and `Prompt(Changed{old, new})` when it has a different key of the same type. The handshake blocks on the answer for up to 120 s. Per-session **trust first use** is not a setting; every unknown key prompts (the controller's `trustHostKeysOnFirstUse` org setting is the controller's business for its own connections). Broadcast Command (M2-T12) never reaches the prompt path: an unknown or changed key is an error for that target, and nothing is stored.

### 5.3 The modal

- Title **Unknown host key** or **Host key changed**. Body: endpoint, key type, SHA256 fingerprint and randomart. Buttons: **Cancel** (focused) and **Trust and connect**. No default button: Enter activates only the focused button, so an Enter typed into the terminal a moment too late cancels. Escape cancels. Focus is trapped; the window behind is inert and dimmed.
- **Host key changed** is red, shows old and new fingerprints side by side, and its trust button is enabled only after the user types the first four characters of the new fingerprint, counted after the `SHA256:` label (the label is the same for every key and would prove nothing). The match is exact and case-sensitive. Enter in the typed field never confirms. There is no "always accept" and no bypass flag anywhere in the code.
- **Password, passphrase and keyboard-interactive prompts (M1-T5).** One modal per prompt, so a keyboard-interactive round with several prompts shows one modal after another. The field is masked unless the server set `echo`; the text leaves the field only as a `Secret<String>` on the prompt's channel and the field is overwritten when the modal closes, however it closes. Secret fields never mark a modal dirty, so Escape cancels at once. Cancel sends no answer and abandons the connection: the tab drops its input channel, which ends the session task (a dropped answer channel alone cannot, because the prompt event stays buffered in the broadcast channel).
- Jump chains prompt per hop, in order, each in its own modal.

### 5.4 Enterprise

For brokered sessions the controller verifies host keys against its org store (spec 02 §5); the client shows the controller's decision and, when the controller reports `host-key.unknown`, offers **Pin on controller** through `POST /api/v1/host-keys` only to users with `discovery.write`. The client's own store is used for personal sessions only.

## 6. Controller trust

A controller profile stores the URL and, when the certificate is not chain-valid, the user's explicit pin of its SHA-256 fingerprint after a modal that shows subject, SANs, validity and fingerprint. A changed pinned certificate refuses to connect with a red error and a **Review certificate** action; there is no "continue anyway". `http://` is refused, not upgraded silently. Details of session and token handling are in `docs/04` §3.

## 7. Device output as input

The terminal model is the only interpreter of device bytes. OSC 52 (clipboard write) is off unless the session enables it. Links, both OSC 8 hyperlinks and `http(s)` URLs recognised in the text, open only on an explicit modifier-click (`⌘` on macOS, `Ctrl` elsewhere) and show the URL first: hovering underlines the link and a tooltip names its target, so the text a program printed is never what you click blind. Only `http`, `https` and `mailto` targets are handed to the system (`nsn_term::is_openable`); a `file:` link or an application's own scheme is shown but never opened, because device output chose the text. Opening goes through GPUI's `open_url`, and Open Link in the context menu is the same path. A program that tracks the mouse keeps its clicks, so a click over it is never a link. Title changes (OSC 0/2) are shown in the tab but never used as a file name. A paste containing any line break (two or more lines, or one line ending in a newline, which a device would execute) opens the paste-hygiene modal (Paste review: trim trailing spaces, remove the final line break; `docs/06` §10). Bracketed paste is on where the device supports it. The Guard predicate inspects only the line about to be sent, never executes anything itself, and (M2-T2) never opens a second login to ask the device anything: its facts come only from output of `show` commands the user ran in the session. The line is read from the device's own echo (the keystrokes only when it did not echo within a second), a held line stays on the device until the user answers (Cancel wipes it with Ctrl-U, Send anyway sends the withheld Enter), an unanswered hold is a Cancel after 60 s, and a trace logs the verb, the verdict and the reason, with the line only after the verb table and the credential scrubber have redacted it. Guard runs for every saved SSH session when the user turned it on; its predicate needs facts from the session's own IOS output and passes while they are unknown, so on another kind of device it never holds. A direct connection is not guarded.

**Identifiers in device output** (M2-T4). The terminal finds IP addresses, MACs, prefixes, AS numbers, hostnames, VLANs and interface names under the pointer, and the card looks them up. A token is a strict form (no spaces, quotes or control characters, whatever the device printed), so what a menu item types at the prompt, `ping 10.1.1.1`, cannot carry a second command; it is typed **without Return** and goes through the paste path, so the user runs it. What leaves the machine is the token's normalised value, to a resolver or a service, and only when its source is on: DNS asks this computer's configured servers, which see the name or address (a switch of its own; hover enrichment as a whole is on by default, as in the old app). **Team Cymru's AS lookup is opt-in and off by default** (owner, 2026-12-01): it sends the address to a third party, so until it is switched on the card shows the OUI vendor, the address type, reverse DNS and local subnet facts only, and the AS items are not in the menu. An address that is not on the public Internet (private, loopback, link-local, shared, documentation, multicast, reserved, unique-local) is never sent to Team Cymru even when the source is on. The **Crawler and NetBox integrations** leave nothing until their base URLs are configured in Settings → Enrichment (owner, 2026-12-11): once configured, the token's value is sent only to those services — infrastructure the operator names themselves — and the NetBox API token is stored with the other settings on this computer and sent as an `Authorization: Token` header, over HTTPS whenever the configured address is. Nothing from any lookup is logged, and the card never takes the keyboard from a terminal that is being typed in.

## 8. Verification list

- Vault: wrong password fails at `check`; AAD mismatch fails; nonce uniqueness over 10⁶ writes; lock zeroizes (heap scan in a debug harness); device-key path requires both the keychain item and the file; importer round-trips a fixture old database with every secret table populated. M2-done (T17): `crates/nsn-backend-local/tests/netstacks_import.rs` decrypts every secret of `tests/fixtures/old-netstacks.db` back from the new vault, and `tests/canary_import.rs` scans the data directory for the old secrets after an import.
- Logs and clips: canary test in §3.
- Sanitizer: a corpus of device configurations per family (IOS, IOS XR, Junos, EOS, PAN-OS) with every secret form marked; zero misses on the corpus is a merge gate; known-secret match proven with an echoed password.
- Host keys: Enter on a freshly opened modal cancels; changed key cannot be trusted without the typed prefix; `known_hosts` file hash is unchanged after a full import and a session. M2-done (T16): the import test checks the file's hash and mtime before and after.
- Assistant: no code path from a model response to the connection input other than the user's Enter (an architecture test asserts the `Assistant` trait has no access to `TerminalHandle::input`).
