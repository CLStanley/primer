# Agents.md

## Project Overview
This repository is a fork of the **Helix** editor that aims to deliver a lightweight, modal editor blending the ergonomics of Neovim with the extensibility of Emacs.  It adds integrated terminals, project & SSH support, a markup‑note system, and a modern look‑and‑feel while staying true to the core Helix architecture.

## Mission
*Deliver a user‑friendly modal editor that is a clean amalgamation of Neovim and Emacs, without unnecessary bloat.*

* Core editing experience should be intuitive and efficient.
* Integrated terminals and project management should feel native.
* SSH and note features should enhance the workflow, not distract.
* The codebase must remain focused, purpose‑oriented, and easy to maintain.

## Core Values & Design Principles
| Value | How it shows in the code |
|-------|------------------------|
| **Minimalism** | Add a feature only if it solves a real problem. No “nice‑to‑have” dependencies.
| **Clarity** | Code reads like a description of intent. Avoid over‑engineering.
| **Modularity** | Separate concerns into well‑named modules (`terminal`, `project`, `ssh`, `notes`, `keymap`).
| **Reliability** | All public APIs are documented, tested, and type‑checked.
| **Performance** | UI and terminal integration remain snappy. No expensive loops in hot paths.
| **Extensibility** | Users can plug in custom behaviours via the existing Helix keymap & configuration system.
| **Documentation** | Every public module has a concise README and inline docs.

## Architecture Overview
```
src/
├─ helix-core/          # Core Helix engine (unchanged)
├─ helix-term/          # UI, editor, terminal integration
│   ├─ projects/        # Workspace/project handling
│   ├─ compositor.rs    # Terminal rendering & parking
│   └─ ui/              # UI components (TerminalView, etc.)
├─ helix-ssh/           # SSH session handling (new)
├─ helix-notes/         # Markup note system (new)
├─ keymap/              # Custom keybindings & modal logic
└─ config/              # Project & editor configuration
```
*All changes live in `helix-term` and the new modules.  The Helix core is untouched.*

## Key Features
* Integrated PTY‑backed terminals with full selection.
* Project support – load, switch, persist workspaces.
* SSH remote terminal sessions.
* Lightweight markup notes system.
* Custom, modal keybindings.
* Modern UI: clean theme, status bar, split layout.

## Guidelines for Development
1. **Justify every feature** – does it improve the core experience?
2. **Avoid new dependencies** unless they provide clear value.
3. **Write small, single‑purpose functions** – use `ponytail` style minimalism.
4. **Test** – every public API change must be covered.
5. **Document** – update README, docs, and inline comments.
6. **Review** – use the `code-review` skill; keep error handling robust.

## Guidelines for Agents
* Focus on tasks that align with the mission.
* Keep scope tight; refuse unrelated or decorative changes.
* Provide tests and docs for any new functionality.
* Suggest removal or deferment if a change adds unnecessary complexity.

## Contribution Guidelines
* Fork, branch, commit with clear messages, run `cargo test` and `cargo clippy`.
* Open a PR with a concise description of the change and why it's needed.

---

*This file is the living contract for the project's direction.  All agents should refer to it before starting work to ensure alignment with our minimal‑yet‑powerful vision.*