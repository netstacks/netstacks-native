# 10. M1.5 work packet: first-class terminal UI

> **Status, 2026-11-30.** M1's code is complete on `main` (`docs/09`).
>
> The owner found the UI "not bad, but missing so much" for a first-class terminal. The old app's interaction layer had never been inventoried, so `docs/00` §16 now does that. This packet builds the M1.5 rows of §16, with the owner's decisions recorded in §16, "Owner decisions".
>
> Rules carried over from `docs/09`:
> - One branch per task.
> - Each task is verified against the four gates, then fast-forwarded into `main` and pushed. There are no pull requests.
> - The owner checks the macOS UI on their Mac with `./terminal-dev.sh`.

## Stop line

**Stop after M1.5-T8, once the owner has checked it on their Mac.** Do not start M2 (`docs/05` §1) from this packet.

**Status, 2026-12-01: ready for the owner's check.** T1 to T8 are built. Every M1.5 row of `docs/00` §16 reads `M1.5-done` or names the milestone it moved to and why (the palette's use history kept between runs moved to M2). The gallery (`examples/skin_gallery.rs`) has a scene for every M1.5 surface on the three skins, dark and light; `docs/06` §10, **M1.5-T8 polish**, lists what the screenshots led to and what to look at on the Mac. M1.5 is closed when the owner has run `./terminal-dev.sh --pull` and checked it.

## Ground rules

Everything in `docs/09` "Ground rules" applies, plus:

- **Old app as reference.** For every row, cite and follow its old-app behaviour (`docs/00` §16 Source column; `~/netstacks-terminal/frontend/src`, read-only). Where we deliberately differ, record why in §16.
- **One component system** (`CLAUDE.md`, `docs/06` §10). Context menus, the command palette, the settings window and the snippets popover are shared widgets or are built from them. No feature draws its own menu.
- **One action model.** Every command is one `ChromeAction`, with label, shortcut per skin, enabled state and visibility. It feeds the native menu bar, the drawn menus, every context menu and the command palette, so they can never disagree.
- **Visibility rule.** Context menu items appear only when they work. When an item is temporarily not applicable, it is shown disabled rather than hidden, as menus normally do, so the menu does not jump around. Items for features that do not exist yet are not shown.

## Order

```
T1 menu model + shared context menu
  ├─▶ T2 command palette          ┐
  ├─▶ T3 terminal area            ├─ parallel (T3 touches views/terminal, T6 a new module)
  └─▶ T6 snippets                 ┘
T4 tabs and panes (after T3)
T5 sidebar and session tree (after T4)
T7 settings window (after T3; it exposes T3's options)
T8 polish, gallery and the owner's check
```

## M1.5-T1. Action model and shared context menu

- **Action model.** Extend `ChromeAction` and its table so each action carries its label, chords per skin, an enabled predicate and a visibility predicate. Native menus, drawn menus and context menus are built from it.
- **The `ContextMenu` widget.** It opens at the pointer or under its anchor. Items: separators, disabled items, checked items, submenus, and shortcuts shown right-aligned. It is clamped to the window. Keys: arrows; Right or Enter opens a submenu; Left or Esc goes back; Enter activates; type-ahead selects by first letter. A click outside closes it. Accessibility uses the menu and menuitem roles. Every skin styles it from tokens.
- **Native popup on macOS.** If GPUI at the pin supports native popup menus, use them there; otherwise use the drawn menu everywhere and record that in `docs/02`.
- **Global fallback menu.** Right-click on any surface without its own menu gets Cut, Copy, Paste and Select All, each enabled per focus.
- **Menu bar.** Add Edit > Cut and Edit > Select All. Add View > Redraw Terminal, Zoom In, Zoom Out and Actual Size (handled in T3). Add Window > New Window, Close All Tabs (menu only, no chord: owner decision), Close Tabs to the Right, Reopen Closed Tab and Go to Last Tab (handled in T4).

## M1.5-T2. Command palette

`⇧⌘P` on macOS and `Ctrl+Shift+P` elsewhere, also reachable from a header button and the status bar. Record it in `docs/06` §4, replacing the palette's `⌘K`. On macOS `⌘K` becomes Clear scrollback (T3), as in Terminal.app and iTerm.

- A modal list built from the shared components. It searches every visible, enabled action, grouped File, Edit, View, Session, Window and Navigation, with its shortcut shown. It also searches saved sessions (Enter connects) and recent connections.
- Ranking is fuzzy and favours prefixes and recently used items.
- Keys: Down or Tab moves to the next row, Up or Shift+Tab to the previous; Enter runs; Esc closes.
- The empty state shows recent items.
- It never shows an action that would not work.

## M1.5-T3. Terminal area

- **Right-click menu.** Copy (enabled when there is a selection), Paste, Paste Raw, Select All, Find, Copy Link when over a link, Open Link, Clear Scrollback, Reset Terminal, Scroll to Top, Scroll to Bottom, Split Right and Split Down. A setting can make right-click paste directly, like PuTTY; the default is the menu.
- **Mouse selection and paste.** Copy-on-select, default off. Middle-click paste, default on, always through the paste-review rule. Word selection on double-click and line on triple-click, as today. Block selection with Alt-drag.
- **Links.** Detect URLs and OSC 8 links. Hovering a link underlines it and shows the URL in a tooltip. Opening needs ⌘-click or Ctrl-click (`docs/03` §7). The open goes through GPUI's `open_url`.
- **Zoom.** Zoom In, Zoom Out and Actual Size with `⌘=`, `⌘-` and `⌘0` (Ctrl elsewhere), plus `⌘`/Ctrl+wheel. Zoom applies to the focused tab's font size and re-sizes the PTY.
- **Commands.** Clear Scrollback (`⌘K` on macOS; Ctrl+Shift+K is Quick connect elsewhere, so use the menu and palette there), Reset Terminal (soft reset plus clear), Scroll to Top and Bottom, and Redraw.
- **Settings.** Cursor style (block, bar, underline) and blink. Bell: none, visual flash or system beep, defaulting to visual.

## M1.5-T4. Tabs and panes

- **Tab context menu.** Duplicate Tab (a new session to the same target), Split Right, Split Down, Close Tab, Close Other Tabs, Close Tabs to the Right, Close All Tabs and Reopen Closed Tab.
- **Reopen and navigation.** A closed-tab stack of at least 10, reopened with `⇧⌘T` or Ctrl+Shift+T (GNOME already uses Ctrl+Shift+T for New Tab, so it gets another chord; record which in `docs/06` §4). Go to Last Tab with `⌘9` or Ctrl+9. New Window.
- **Tab drag.** Drag to reorder within the strip. Drag onto the terminal area's edges to split (a drop indicator shows the target half) or to add to an existing split. Dragging out to a new window stays a menu action, a GPUI limitation already in `docs/02` §7.
- **Pane header.** Show a thin header with the pane title only when the tab is split. Its right-click menu: Move Up, Down, Left and Right; Remove from Split (it becomes its own tab); Add Tab to Split, with the other tabs in a submenu; Exit Split View; Close All and Exit. Drag the header to reorder panes.

## M1.5-T5. Sidebar and session tree

- **Search** above the tree filters sessions, folders and hosts as you type. The footer shows the result count.
- **Sections.** A **Favorites** section (a star on hover and from the menu; needs a schema migration with a `favorite` flag) and **Recent**, each row removable with an × on hover. Sort toggle (name or recent) and a refresh button.
- **Multi-select.** ⌘-click or Ctrl-click toggles a row and Shift-click selects a range. Then Connect Selected (`⇧⌘Enter`), Connect All (N) and Delete Selected (N), with a delete confirm listing them.
- **Rename and delete keys.** F2, or Enter on macOS, renames inline. Enter commits and Esc cancels. Delete or Backspace deletes, through the confirm.
- **Hover.** Reveals host:port, a Connect button and the star.
- **Context menus:**
  - Session: Connect, Connect in New Tab, Connect in Split, Disconnect when open, Edit, Duplicate, Add or Remove Favorite, Copy Host, Delete.
  - Folder: Connect All, New Session in Folder, New Subfolder, Rename, Expand All, Collapse All, Delete.
  - Recent: Connect, Save as Session, Remove.
  - Favorite: Connect, Remove from Favorites.
  - Credential profile: Edit, Duplicate, Delete.
  - Empty area: New Session, New Folder, Quick Connect, Expand or Collapse All.
- **Drag and drop.**
  - Sessions and folders reorder, move into a folder with auto-expand on hover, and move to root.
  - Multi-selections move together. Drops show insertion lines and the drag shows a preview.
  - Dragging a session onto the terminal area opens it, and onto an edge opens it in a split.
- **Width.** The sidebar has a resize handle, and its width is remembered.
- **Quick connect.** Shows the recent connections list and has **Connect & Save…**, which asks for a session name.

## M1.5-T6. Snippets (simple)

- **Storage.** A new `snippets` table (migration) holds name, body, optional folder and an optional per-host filter. Snippets hold no secrets; say so in the dialog.
- **Snippets popover.** Opened from the header, the menu, the palette and `⇧⌘S` or Ctrl+Shift+S. It has a list and a search. Enter inserts the snippet at the prompt through the paste path, so multi-line snippets get paste review, and it **never sends Return by itself**. It also has New, Edit and Delete, through a shared dialog.
- **Elsewhere.** The terminal right-click menu gets a Snippets submenu.
- **Out of scope.** No variables or templating in v1 beyond plain text. Inline autocomplete and quick-calls are Dropped (owner).

## M1.5-T7. Settings framework and window

The old app has about 250 settings across 25 tabs (`docs/00` §16.15); 46 belong to dropped features. Settings must not be built piecemeal across milestones. So M1.5 builds the **framework** and **every section whose feature exists today**. Later milestones only add declarations.

- **One declaration per setting** (a registry in `nsn-core` or `nsn-ui`). Each declares its key, type (bool, int range, enum, string, font family, colour, chord, path), default, validation, section and group, label and help, search keywords, and whether it is per profile or global. Storage, live application, the window and search all read from it. A test checks that every key has exactly one declaration and that every declared setting is shown.
- **Storage.** The `settings` table through the backend, off the UI thread. Changes apply live through a settings-changed event, and an invalid stored value falls back to the default with a log line.
- **Window.** A separate native window built from the shared components, opened with `⌘,` or Ctrl+,. It follows each platform's own settings conventions (owner, 2026-11-30: "do not reinvent anything"):
  - **macOS**, like Xcode's settings: a toolbar of icon tabs, one per section; the window resizes to each page; each page is a centred form, with labels right-aligned and controls left-aligned in one column, and groups separated by spacing and dividers.
  - **Windows**, like Windows 11 Settings: a navigation list with icons on the left, then a page title and stacked setting cards. Each card has a title and description on the left and the control on the right.
  - **GNOME**, like a GNOME preferences window: a section sidebar or switcher, and boxed groups of rows. Each row has a title and subtitle on the left and the control on the right.
  - **Built only from the shared components:** Form, Button, Icon, switch, Picker, TextField and the list rows. A skin varies only the Form's row layout (right-aligned labels, card or boxed row), as a variant of the shared Form. There are no settings-only widgets, menus or buttons.
  - A search field across all settings shows matching rows with their section. Each setting has reset to default, and each section has Reset section.
- **Sections built in M1.5,** using the §16.15 rows marked for them:
  - General: theme (system, light, dark) and restore windows at start.
  - Terminal: font family, size and weight; default scrollback; cursor style and blink; bell; copy-on-select; middle-click paste; right-click behaviour.
  - Appearance: app theme and the 12 terminal colour themes, with preview and custom JSON import.
  - Keyboard: the shortcut table per skin, rebinding with a conflict warning, reset (`docs/06` §10).
  - Clipboard: history retention, count and age, and the scrub toggle state.
  - Credential profiles: the list, edit, duplicate and delete, reusing the T6 dialogs.
  - Trusted hosts: host keys with fingerprint and first seen, unpin, clear all with a typed confirm.
  - Snippets: manage.
  - Security: vault idle-lock timeout, Lock now, change master password, and Remember on this device.
- **Later sections,** declared with their features: jump hosts, tunnels, highlighting, enrichment, recordings, session logs, mapped keys and import (M2); AI and prompts (M3); enterprise and account (M5). Each later packet must list its §16.15 rows.
- **Shared multi-line text area.** Add a `TextArea` to the shared widgets: multi-line, scrolling, with selection, cut, copy, paste and select all, a monospace option and IME. Use it for the snippet body (M1.5-T6 shipped a single-line field) and for custom terminal theme JSON.

## M1.5-T8. Polish, gallery and the owner's check

- **Carried from T4:** Edit Session… in the tab context menu (`docs/00` §16.5 "Session Settings"), and a keyboard way to reorder tabs (Move Tab Left/Right actions with chords per skin).
- **Gallery.** Extend `examples/skin_gallery.rs` with scenes for the terminal context menu, tab menu, sidebar menu, command palette, snippets popover and settings window, on all three skins. Check each against the old app's equivalent for completeness and against `docs/design` for look.
- **Fixes.** Fix what the screenshots show, in the shared components.
- **Records.** Update `docs/00` §16 so every M1.5 row reads `M1.5-done`, or carries a reason it moved.
- **Owner's check.** The owner runs `./terminal-dev.sh --pull` and checks it.
