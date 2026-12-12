<div align="center">

<h1>
<picture>
  <source media="(prefers-color-scheme: dark)" srcset="logo_dark.svg">
  <source media="(prefers-color-scheme: light)" srcset="logo_light.svg">
  <img alt="Helix" height="128" src="logo_light.svg">
</picture>
</h1>

[![Build status](https://github.com/helix-editor/helix/actions/workflows/build.yml/badge.svg)](https://github.com/helix-editor/helix/actions)
[![GitHub Release](https://img.shields.io/github/v/release/helix-editor/helix)](https://github.com/helix-editor/helix/releases/latest)
[![Documentation](https://shields.io/badge/-documentation-452859)](https://docs.helix-editor.com/)
[![GitHub contributors](https://img.shields.io/github/contributors/helix-editor/helix)](https://github.com/helix-editor/helix/graphs/contributors)
[![Matrix Space](https://img.shields.io/matrix/helix-community:matrix.org)](https://matrix.to/#/#helix-community:matrix.org)

</div>

![Screenshot](./screenshot.png)

A [Kakoune](https://github.com/mawww/kakoune) / [Neovim](https://github.com/neovim/neovim) inspired editor, written in Rust.

The editing model is very heavily based on Kakoune; during development I found
myself agreeing with most of Kakoune's design decisions.

For more information, see the [website](https://helix-editor.com) or
[documentation](https://docs.helix-editor.com/).

All shortcuts/keymaps can be found [in the documentation on the website](https://docs.helix-editor.com/keymap.html).

[Troubleshooting](https://github.com/helix-editor/helix/wiki/Troubleshooting)

# Features

- Vim-like modal editing
- Multiple selections
- Built-in language server support
- Smart, incremental syntax highlighting and code editing via tree-sitter

Although it's primarily a terminal-based editor, I am interested in exploring
a custom renderer (similar to Emacs) using wgpu.

Note: Only certain languages have indentation definitions at the moment. Check
`runtime/queries/<lang>/` for `indents.scm`.

# Installation

[Installation documentation](https://docs.helix-editor.com/install.html).

[![Packaging status](https://repology.org/badge/vertical-allrepos/helix-editor.svg?exclude_unsupported=1)](https://repology.org/project/helix-editor/versions)

# Contributing

Contributing guidelines can be found [here](./docs/CONTRIBUTING.md).

# Getting help

Your question might already be answered on the [FAQ](https://github.com/helix-editor/helix/wiki/FAQ).

Discuss the project on the community [Matrix Space](https://matrix.to/#/#helix-community:matrix.org) (make sure to join `#helix-editor:matrix.org` if you're on a client that doesn't support Matrix Spaces yet).

# Credits

Thanks to [@jakenvac](https://github.com/jakenvac) for designing the logo!

## Primer-specific features and customization

Primer builds on Helix's selection-first editing model with a dashboard, floating command/search prompts, rounded Powerline-style statusline and buffer tabs, and configurable UI borders.

- [Primer appearance and visual settings](book/src/primer-appearance.md) — ready-to-use configuration, supported values, defaults, and theme color keys.
- [Configuration guide](book/src/configuration.md) — where to place settings and how to reload them.
- [Theme guide](book/src/themes.md) — how to customize component colors without editing Rust code.

The UI uses terminal characters for rounded corners (╭ ╮ ╰ ╯), not pixel-level window rounding. Powerline caps require a font containing the `` and `` glyphs.

### Optional features

Projects, Notes and Remote SSH are opt-in and default to disabled.

```toml
[editor.features]
projects = true
remote-ssh = true
notes = true
```

Disabled features should be absent from the dashboard, command palette and
which-key hints, and their key sequences should behave like unbound keys.
Configured mappings and saved data are retained when features are disabled.

### Remote SSH

Remote SSH currently uses dashboard shortcuts and typed commands; there are
no dedicated default or Enzyme editor-mode SSH keybindings.

| Dashboard key | Action |
| --- | --- |
| `u` | Connect to host |
| `i` | Connections |
| `y` | Change remote root |
| `w` | Disconnect |

Typed commands: `:ssh-connect` and `:ssh-connections`.

Password authentication uses Primer's masked dialogue. Tab toggles Remember
Password when an unlocked Linux Secret Service keyring is available. Primer
stores opted-in passwords after successful SSH authentication and attempts a
saved password once on subsequent authentication. No plaintext fallback or
additional credential-management executable is used. Without a compatible
keyring, manual authentication remains available.

In SSH Connections, Password saved indicates a stored credential; press `f`
to forget it after confirmation. Credentials are shared by destination, not
remote directory. Deleting the last saved connection attempts to remove its
credential; forgetting a password does not disconnect an active session.
Keyring errors are reported without invalidating successful authentication.

The Connections popup supports Enter to connect, `e` to edit and `d` to
delete a saved connection. Saving a connection is independent of connecting.

SSH uses strict host-key checking for authentication and mounting. For an
unknown host, Primer attempts to display OpenSSH's host confirmation with
the destination and SHA256 fingerprint. Cancel is the default; verify the
fingerprint independently before trusting the host or entering its exact
fingerprint. OpenSSH manages the known-hosts file. Primer does not
automatically accept or replace changed host keys.

If native verification is unavailable, initialize the connection with
OpenSSH in a terminal, verify its fingerprint, and reconnect in Primer.
Tailscale authentication offers browser launch, manual URL entry in another
browser, and copying the URL to the clipboard. Each successful action starts
an automatic retry; cancel stops waiting.

Native first-time host verification and both Tailscale authentication orders
still require live acceptance testing. The workspace tests and release build
have passed.

**Deferred:** During the application-wide UI and keybinding review, consider
dedicated editor-mode SSH bindings alongside the existing Enzyme grammar.
Do not assign them as part of the SSH feature PR. Any future mappings must
respect the Remote SSH feature toggle in both visibility and execution,
including cancellation of disabled nested key sequences.

### Primer buffer navigation

| Key | Action |
| --- | --- |
| `Shift-H` / `[b` / `Space b p` | Previous buffer |
| `Shift-L` / `]b` / `Space b n` | Next buffer |
| `Space b b` | Buffer picker |
| `Space b N` | New empty buffer |
| `Space b q` | Close current buffer (respects unsaved changes); show dashboard when the last buffer closes |

### Embedded terminal

Primer includes PTY-backed terminal buffers that share the editor's tabs, splits, and statusline.

| Key | Action |
| --- | --- |
| `Space t t` | Open a terminal buffer |
| `Space t h` | Open a terminal in a horizontal split |
| `Space t v` | Open a terminal in a vertical split |
| `Space t n` | Rename a terminal buffer |
| `Ctrl+Space` (Terminal Mode) | Switch to read-only Normal Mode |
| `Esc` (Terminal Mode) | Send Escape to the running application |
| `v` (Normal Mode) | Select terminal output |
| `y` (Select Mode) | Yank selected output |
| `i` (Normal Mode) | Return to Terminal Mode |

Terminal Normal/Select modes support basic output navigation and copying; they are not full editable documents. Interactive applications such as lazygit and lazydocker have been tested. `btop` currently has a known rendering issue in the embedded terminal.

### Project direction and scope

Primer aims to combine Emacs-inspired integrated project workflows with a
Neovim-like terminal environment while retaining Helix's selection-first
editing model. Developers should be able to manage files and directories,
edit code, navigate projects, perform Git operations, and work with local
and remote terminals without leaving the editor.

Prioritize functionality directly related to editing and managing files,
directories, and development projects. General-purpose desktop environment
features and unrelated applications such as music players are outside the
scope of native editor functionality. The embedded terminal and planned
configurable application launcher remain available for external tools.

### Planned: architecture cleanup and reusable UI components

After the intended feature implementations are complete, audit the existing
crate boundaries, file and directory organization, and feature implementations.
Prefer descriptive names, predictable placement, and clear responsibilities.
Separate structural changes from behavioral changes where practical.

- Identify repeated UI implementations and extract reusable components for
  dialogs, inputs, pickers, notifications, panels, status indicators, and
  other shared elements.
- Reuse existing rendering primitives where appropriate. Keep feature-specific
  application logic separate from shared presentation and interaction behavior.
- Migrate existing consumers incrementally, removing redundant implementations
  after verifying behavioral and visual parity.
- Add a developer-facing component gallery (widget playground) to preview and
  interact with shared components in isolation, including focus, selection,
  validation, and other relevant states across multiple themes.
- Test shared components and their consumers; measure any claimed performance
  improvements rather than assuming code reuse improves runtime performance.

The gallery is a deferred development aid, not a requirement for the current
project sessions implementation. Final module/crate boundaries and gallery
access mechanisms will be determined during the architectural audit.

### Planned: shared UI visual validation

During the application-wide UI standardization, test the shared components
with multiple themes rather than validating against a single development
palette. Include light and dark themes, high- and low-saturation palettes,
built-in themes, and several independently generated themes from the
wallpaper-based theming workflow.

- Check dashboards, pickers, prompts, confirmation dialogs, notifications,
  which-key, statusline and bufferline pills, panels, and terminal surfaces.
- Verify cohesive colors across components, readable foreground/background
  contrast, distinct selection and focus states, and recognizable semantic
  success, warning, error and informational colors.
- Prefer shared semantic theme scopes and consistent fallbacks over hardcoded
  colors. Test themes with missing optional scopes and inherited palettes.
- Check theme changes without restarting where supported, and ensure no
  component retains stale colors from a previous theme.
- Record the tested themes and any visual regressions in the UI consolidation
  PR before merging. Do not consider the visual unification complete based
  on a single theme.

### Planned: language-specific statusline pills

During shared UI consolidation, investigate distinct, theme-aware colors for
the language pill in the statusline. Allow per-language theme overrides and
retain a default fallback for languages without a specific color. Reuse the
shared pill renderer, preserve readable foreground contrast, and keep the
existing branch, project and mode indicators visually consistent. Exact color
assignments and configuration keys are not finalized.

### Planned: configurable terminal application launcher

Deferred until after the shared UI and architecture consolidation. Replace
application-specific integrations with user-defined terminal launchers.

- Define a display name, executable command and optional arguments in configuration.
- Allow a custom keybinding and optional dashboard entry for each launcher.
- Reuse the embedded terminal, project/remote working directory handling,
  dashboard components and notification system.
- Report missing executables and launch failures clearly; do not require
  applications to be installed for Primer itself to start.
- Respect the active local or remote environment when launching applications.

Illustrative configuration (proposed syntax, not implemented):

```toml
[[terminal.applications]]
name = "LazyGit"
command = "lazygit"
keybind = "space t g"
dashboard = true

[[terminal.applications]]
name = "LazyDocker"
command = "lazydocker"
keybind = "space t d"
dashboard = false
```

LazyGit and LazyDocker are examples, not built-in integrations. The final
configuration schema and keybinding conflict handling will be decided during
implementation.

### Planned: project workspace sessions

Implementation is underway in `feature/project-sessions`. The first milestone
is the persistent snapshot model and storage, followed by editor capture and
restore, then safe workspace transitions and terminal lifecycle integration.
Session storage must not contain unsaved document contents or credentials.
Missing or invalid snapshots must not destroy the current workspace.
A project is a registered directory; its workspace is the current editing
environment, and a saved session is an optional persistent snapshot.

- Isolate project buffers and restore document order, active buffer, cursor
  and scroll positions, splits, and terminal names and working directories.
- Use stable local paths or remote host/path identities, not temporary mounts.
- Support multiple named workspaces per project, each with a stable identity
  independent of its display name. A project has at most one optional default
  workspace, which restores automatically when the project opens; without a
  default, a clean workspace opens on the dashboard. A default designation can
  be removed without deleting the workspace, and a clean workspace can always
  be opened explicitly.
- The workspace picker (Space p w) is scoped to the active project and opens,
  renames, deletes, and manages the default of saved workspaces. Workspaces
  switch without switching projects.
- When leaving a changed named workspace, offer updating it, saving it as a new
  workspace, discarding the layout changes, or cancelling. When leaving a
  changed unnamed workspace, offer naming and saving it, leaving without saving,
  or cancelling. No confirmation appears when workspace metadata has not changed.
- Keep document saving independent from workspace saving. Never silently
  discard modified documents or terminate running terminal processes.
- Preserve live terminal processes, output and scrollback across project and
  workspace switches within the same Primer instance, associating terminals with
  individual workspace identities. On restart, recreate fresh shells using saved
  terminal metadata and layout; do not replay commands or restore running processes.
- Future enhancement (outside this implementation): optional persistent terminal
  scrollback or session history across application restarts.
- On application exit (including quit-all and window close), detect changes to
  the active project workspace relative to its saved snapshot. Prompt to save,
  leave the previous snapshot unchanged, or cancel only when needed. Keep unsaved
  document checks independent and protect live terminals, including parked ones.
- Clear the active project's saved workspace without unregistering it (Space p s, dashboard s).
- Consolidate relevant decisions into one transition dialog. Skip irrelevant
  questions and honor automatic preferences; use notifications for progress,
  outcomes and actual errors. Preserve the original workspace on cancellation
  or failure wherever possible.

Proposed configuration (not implemented):

```toml
[editor.project-sessions]
enabled = true
on-open = "default"  # restore the default workspace; clean workspace when none
on-close = "ask"     # ask, save, discard
```

Apply the lifecycle consistently to switching, clearing projects, SSH
disconnects and quitting. The exact schema and terminal lifecycle remain
implementation decisions.

### Projects

Projects are remembered locally in `$XDG_DATA_HOME/primer/projects.toml` (default `~/.local/share/primer/projects.toml`). Add a Git repository or any directory with `Space p a`; switch with `Space p p`, forget with `Space p f`, clear with `Space p c`. Forgetting requires the exact project name and never deletes files. Switching preserves open buffers. Missing directories are omitted from the picker; identical names are distinguished by their paths.

Dashboard shortcuts: `p` switch, `b` register, `x` forget, `c` clear, `t` terminal.
