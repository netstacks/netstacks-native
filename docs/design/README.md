# Design concepts

These are the visual targets for the three skins (`docs/06` §4). Each one is
exported from the design-session canvas "NetStacks Native: platform design
concepts" (claude.ai artifact XFsEy1WpaWbN5jRT9pmq7G).

| File | Shows |
|---|---|
| `macos-concept.html`, `macos-concept.png` | macOS workspace: floating sidebar with traffic lights, a content header row, the Assistant popover and a status capsule |
| `windows-concept.html` | Windows 11 in enterprise mode: title-bar tabs, navigation list, device table and console |
| `gnome-concept.html` | GNOME: header bar, view switcher, and the unknown host key dialog |
| `macos-first-run-m1.png` | What M1 looked like on the owner's Mac before M1-T8b, kept for comparison |
| `macos-after-t8b.png`, `macos-ssh-after-t8b.png` | The owner's Mac after M1-T8b, the input to M1-T8c |

The `.html` files hold the exact sizes, radii, spacing and colours. Each is a
design-canvas page and renders only inside the canvas.

**v1 materials.** The macOS concept draws glass: translucent blurred panels
over coloured blobs. v1 does not need glass (owner, 2026-11-30). Use the same
layout, sizes and radii with flat surfaces from the tokens:
- the sidebar in `bg.panel.tint`;
- capsules and icon buttons in a flat `bg.panel` fill with a 1 px `border`;
- the popover in `bg.panel` with `elevation.popover`;
- the content and the default terminal in `bg.content`, the concept's `#131417`;
- the window itself opaque `bg.app`, so no gutter shows the desktop.

Blur returns only with a later glass pass, and only where `docs/06` §9 allows it.
