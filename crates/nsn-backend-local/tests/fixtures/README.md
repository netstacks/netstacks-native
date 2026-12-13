# Old NetStacks Terminal fixture database

`old-netstacks.db` imitates the SQLite `netstacks.db` of the old NetStacks
Terminal app (source commit `f3d2a9f9d305c2862a3dcc19878c2fb6ca359888`). All
data is invented. Every secret plaintext starts with `OLDSECRET-`.

- Master password: `old-master-password-2026`
- Global salt A: 32 x `0xA5`. Salt B: 32 x `0x5A` (used by one blob only).
- Blob layout: `salt[32] || nonce[12] || ciphertext || tag`, made with
  `netstacks-credential-vault` v0.1.0. Nonces are random, so regenerating
  changes the bytes but not the content.
- The file is a single database: journal_mode=DELETE, VACUUMed, no -wal/-shm.

## Regenerate

From `spikes/old-vault-fixture/`:

    CARGO_TARGET_DIR=$HOME/.cache/nsn-targets/old-vault-fixture cargo run --release -j3 -- ../../crates/nsn-backend-local/tests/fixtures/old-netstacks.db

(`nix-shell --option substituters https://cache.nixos.org --run '...'` if
plain cargo lacks a toolchain.) The generator runs `schema.sql` (verbatim copy
of the old `agent/src/db/schema.sql`), adds the `sessions.protocol` and
`sessions.legacy_ssh` migration columns, inserts the rows below, then
decrypts `vault_config.verification_data` as a self-check and prints `ok`.

## Contents

Ids are `<letter>0000000-0000-4000-8000-<12 digit n>`: f folders, p profiles,
j jump hosts, s sessions, t tunnels, n snippets, m mapped keys, h highlight rules.

- vault_config 1: verification_data = `COCKPIT_VAULT_OK` (salt A)
- folders: f1 Lab (root); f2 Core (in f1); f3 Edge (root, sort 1); f4 Maps (scope `topology`, importers must ignore)
- credential_profiles:
  - p1 Lab Admin: admin, password, port 22, theme dracula, font Fira Code 13, scrollback 5000, reconnect delay 7, cisco-ios, auto_commands `["terminal length 0"]`, jump host j1
  - p2 Key Profile: ops, key `/home/casey/.ssh/id_lab_missing`, port 2200
  - p3 Key On Disk: ops2, key `KEYPATH_PLACEHOLDER` (tests rewrite it), port 22
  - p4 Console Server: console, password, port 22
- profile_credentials (salt A):
  - p1: password `OLDSECRET-pw-lab-admin`, snmp `OLDSECRET-snmp-ro`, `OLDSECRET-snmp-rw`
  - p2: key_passphrase `OLDSECRET-passphrase-ops`
  - p3: key_passphrase `OLDSECRET-passphrase-ops2`
  - p4: password `OLDSECRET-pw-console`
- jump_hosts: j1 Bastion, bastion.lab.example:2222, profile p4
- sessions:
  - s1 core-rtr1 (folder f2, 10.0.0.1, profile p1, jump host j1, three port forwards, console ts.lab.example:7001 telnet via p4, legacy_ssh 1)
  - s2 edge-sw1 (folder f3, 10.0.1.1, key auth, profile p2, jump session s1, theme `unknown-theme-xyz`)
  - s3 legacy-telnet (no folder, old-sw.lab.example:23, telnet, profile p1)
  - s4 no-profile-box (folder f1, 10.0.2.2, no profile)
- credentials (per session, salt A): s1 password `OLDSECRET-pw-session-override`; s3 key_passphrase `OLDSECRET-passphrase-session`
- tunnels: t1 db-tunnel (db.lab.example, profile p1, jump host j1, local 15432 to 10.9.0.5:5432)
- snippets: n1 show ver (global); n2 show ip int (session s1)
- mapped_keys: m1 Ctrl+Shift+1 `uptime`; m2 Ctrl+Shift+2 secret, command_encrypted = `OLDSECRET-mapped-secret-command`
- highlight_rules: h1 Errors (global); h2 Core only (session s1, disabled)
- api_keys: `ai.anthropic` = `OLDSECRET-apikey-anthropic` (salt A); `integration.slack` = `OLDSECRET-apikey-slack-saltB` (salt B)
- cert_auth_state 1: private key `OLDSECRET-cert-private-key` (salt A), ca_id `fixture-ca`
- settings: `keybindings`, `ai.terminal_mode` = `chat`, `workspace-defaults` = `{}`
- Present but never imported: connection_history c...01 (s1), recordings r...01 (s1, `/home/casey/recordings/x.cast`), clips k...01 (`OLDSECRET-clip-text-not-imported`, never decrypted)
- All other tables are empty.
