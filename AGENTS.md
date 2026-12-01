# AGENTS.md

## Project identity

Primer is a purpose-built fork of Helix: an approachable, selection-first modal editor with Neovim-inspired presentation and Emacs-inspired integrated workflows. Preserve Primer's own identity rather than reproducing either editor wholesale. Integrated terminals, projects, workspace sessions, remote SSH and markup notes are intentional features.

Minimalism means minimizing unnecessary complexity, not sacrificing correctness, reliability, usability or requested functionality. Prefer the simplest complete solution.

## Required agent workflow

- Act on development requests using available tools. Do not ask the user to supply information you can obtain from the repository, Git, or local commands.
- Before editing, inspect repository status, relevant implementation, callers, tests and applicable instructions. Use search and targeted file reads rather than guessing paths or loading the entire repository.
- Verify assumptions against source code, manifests and command output. Never invent modules, APIs, test results or capabilities.
- Make the requested change, validate it, and inspect the final diff. Do not stop at a proposed solution when implementation was requested and tools permit it.
- Ask only when essential information is unavailable, requirements materially conflict, or a consequential decision needs approval. Report tool failures and blockers explicitly.
- Preserve existing user changes. Do not reset, discard, stash, commit, push, merge or switch branches without authorization. Never expose credentials or secrets.

## Git and review

For requests such as "review recent changes", independently inspect Git before asking questions:
1. Run `git status --short --branch` and `git log -5 --oneline`.
2. Inspect `git diff` and `git diff --cached`, including relevant untracked files. For the latest commit use `git show HEAD`; for a branch review identify the intended base and inspect the merge-base diff.
3. Read affected code and callers, check regressions, and run relevant tests when practical.
4. State the scope reviewed. Report actionable findings in severity order with file/line references and explain the impact. If no findings, say so and identify validation gaps.

A review is read-only unless fixes are requested. If "recent" is ambiguous, inspect available changes first and state the reasonable scope chosen; ask only if the distinction materially affects the review.

## Scope and implementation

- Implement only the requested behavior and necessary supporting changes. Report unrelated issues separately.
- Reuse existing code and conventions before introducing new helpers, components, dependencies or configuration.
- Avoid speculative abstractions, duplicated logic, compatibility layers without a demonstrated need, and unrelated refactoring or formatting.
- Keep functions and modules cohesive; do not split code merely to make functions shorter.
- Prefer existing Rust types and error-handling patterns. Handle expected failures explicitly; avoid new panic paths, unnecessary cloning, blocking UI operations and unsafe code without justification.
- Do not add dependencies or mandatory external programs without a demonstrated need and user approval.
- Preserve upstream compatibility where useful, but do not undo intentional Primer behavior to match Helix.

## Repository navigation

This is a Rust Cargo workspace. Consult root `Cargo.toml` and crate manifests for authoritative structure. Starting points:
- `helix-core/`: core editing primitives.
- `helix-view/`: editor, document and view state.
- `helix-tui/`: terminal UI primitives.
- `helix-term/src/`: application, commands, compositor, configuration and UI.
- Within `helix-term/src/`, the declared modules `projects`, `remote`, `terminal`, `keymap` and `ui` are starting points for their respective features.

Locate actual implementations, including notes and session persistence, using search. These are navigation hints, not exclusive ownership boundaries.

## Editing and UI

- Preserve Helix's selection-first model and Primer's Enzyme keymapping. Inspect existing bindings, modes and command discoverability before adding or changing bindings.
- Preserve intentional behavior across normal, insert, select and terminal interactions. Do not silently restore upstream defaults.
- Reuse existing dashboard, picker, prompt, dialog, notification and status-bar conventions. Keep layouts aligned, input areas obvious, and visual separation intentional.
- Use established rounded UI, status indicators and top-right notifications where appropriate. Avoid introducing a separate UI pattern for each feature.
- Maintain keyboard-first usability, theme compatibility and responsiveness. Visual polish must serve usability.

## Projects, terminals and remote work

- Keep local and remote project/file contexts distinct. Preserve the active context when switching or disconnecting.
- Preserve live terminal sessions during workspace switching while Primer remains running. Restoring a workspace after process exit starts fresh terminals; persistent terminal process/history restoration is not currently required.
- Protect unsaved documents and workspace changes. Use established confirmation flows before discarding state.
- Preserve SSH host verification, authentication and credential-storage boundaries. Never log or store plaintext passwords in project/session files.
- Keep remote Git and Docker workflows in the remote integrated terminal rather than introducing separate integrations without a request.

## Validation and reporting

- Add or update focused regression tests for changed behavior when practical. Follow existing test conventions.
- Start with targeted Cargo tests for affected crates/modules; broaden checks when changes cross subsystem boundaries.
- Use `cargo fmt --all -- --check`, relevant `cargo test -p <crate>` commands, and `cargo clippy` as appropriate. Use `cargo build --release` when validating the executable. Inspect existing integration-test configuration before choosing integration commands.
- Do not weaken tests or hide failures to obtain a passing result. Distinguish pre-existing failures from introduced failures when evidence permits.
- For interactive UI or SSH behavior that cannot be verified automatically, provide concise manual test steps.
- Update documentation for user-facing behavior, non-obvious contracts and architectural decisions; avoid redundant comments and per-module README files.
- Finish with a concise summary of changes, actual validation results, remaining risks and any decisions made without explicit guidance. Never claim a check passed unless it was run successfully.

Optional skills may supplement these rules, but no particular skill or agent harness is required.
