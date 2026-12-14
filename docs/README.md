# Design documents

| Document | What it decides |
|---|---|
| [00 Feature inventory](00-feature-inventory.md) | Every feature of netstacks-terminal 0.3.7 mapped to keep, change or drop, standalone and enterprise |
| [01 Architecture](01-architecture.md) | Crates, the `Backend` trait, data flow, threading, errors, state, process model, packaging and updates |
| [02 Toolkit decision](02-toolkit-decision.md) | GPUI, with measured spikes against egui and Slint, the criteria each fails without platform code, and the M0 VoiceOver gate |
| [03 Security](03-security.md) | Vault scheme and migration, secrets in memory and logs, the AI sanitizer, host keys, controller trust |
| [04 Enterprise client](04-enterprise-client.md) | API usage per feature against `/api/v1`, the T-02 authentication design, brokered sessions, the controller gaps |
| [05 Plan](05-plan.md) | Milestones M0 to M6, budgets, the v2 list of everything deferred by the no-platform-code rule |
| [06 UI](06-ui.md) | Shared tokens (light and dark), the three platform skins, modal and popover patterns |
| [07 ADR and decision proposals](07-adr-proposals.md) | ADR-0015 draft and the decision, work-item, risk and open-question rows for the controller's register |
| [08 M0 packet](08-m0-packet.md) | The M0 foundation tasks T1 to T8 and their reviews (complete) |
| [09 M1 packet](09-m1-packet.md) | The M1 Connect tasks, their order, dependency decisions and stop line (complete) |
| [10 M1.5 packet](10-m1_5-packet.md) | First-class terminal UI from the old app's interaction inventory (`docs/00` §16), and the settings framework (complete) |
| [11 M2 packet](11-m2-packet.md) | The M2 Parity tasks, their waves, dependency decisions, open questions for the owner and stop line |
| [12 M3 packet](12-m3-packet.md) | The M3 Assistant and topology tasks, dependency decisions (SNMP client, layout, draw.io export), open questions for the owner and stop line (approved 2026-12-13; shelved part-way the same day, see its status) |

Spikes and their measurements live in `../spikes/` (`README.md` there explains how to run them on a laptop).
