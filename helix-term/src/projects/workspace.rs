//! Shared workspace transition primitives. No project registration or UI changes.
use std::path::Path;
use anyhow::{anyhow, ensure, Result};
use helix_view::{DocumentId, Editor};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BufferKind {
    ProjectFile,
    ExternalFile,
    Scratch,
    Terminal,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceBuffer {
    pub id: DocumentId,
    pub kind: BufferKind,
    pub modified: bool,
}

/// Classify all live buffers, including hidden buffers.
pub fn inventory(editor: &Editor, root: Option<&Path>) -> Vec<WorkspaceBuffer> {
    editor.documents().map(|doc| {
        let kind = if editor.terminal_documents.contains(&doc.id()) {
            BufferKind::Terminal
        } else if let Some(path) = doc.path() {
            if root.is_some_and(|root| path.starts_with(root)) {
                BufferKind::ProjectFile
            } else {
                BufferKind::ExternalFile
            }
        } else {
            BufferKind::Scratch
        };
        WorkspaceBuffer { id: doc.id(), kind, modified: doc.is_modified() }
    }).collect()
}

/// Prepare a clean editor for a transition. Until terminal parking and document
/// decisions are implemented, refuse to close any modified buffer or terminal.
/// External files are included because the target workspace must be isolated.
fn check_clean(editor: &Editor, root: Option<&Path>, allow_terminals: bool) -> Result<Vec<WorkspaceBuffer>> {
    ensure!(editor.write_count == 0, "Wait for pending document writes");
    let buffers = inventory(editor, root);
    ensure!(!buffers.iter().any(|buffer| buffer.modified), "Workspace contains unsaved documents");
    ensure!(allow_terminals || !buffers.iter().any(|buffer| buffer.kind == BufferKind::Terminal), "Workspace contains live terminals");
    Ok(buffers)
}

pub fn prepare_clean_workspace(editor: &mut Editor, root: Option<&Path>) -> Result<()> {
    let buffers = check_clean(editor, root, false)?;
    for buffer in buffers {
        editor.close_document(buffer.id, false)
            .map_err(|error| match error {
                helix_view::editor::CloseError::SaveError(error) => error.context("Closing workspace buffer"),
                helix_view::editor::CloseError::DoesNotExist => anyhow!("Workspace buffer no longer exists"),
                helix_view::editor::CloseError::BufferModified(name) => anyhow!("Workspace buffer has unsaved changes: {name}"),
            })?;
    }
    // Closing the last document creates a scratch buffer. Collapse any remaining
    // scratch views without closing the final view.
    let focus = editor.tree.focus;
    let extra: Vec<_> = editor.tree.views().filter_map(|(view, _)| (view.id != focus).then_some(view.id)).collect();
    for view in extra {
        editor.close(view);
    }
    Ok(())
}

use super::sessions::{self, ProjectIdentity, SessionStore, WorkspaceSnapshot};

/// The caller chooses whether to save the outgoing snapshot and restore the
/// incoming one. Project activation itself remains the caller's responsibility.
pub fn transition(
    editor: &mut Editor,
    outgoing: Option<(&ProjectIdentity, &Path)>,
    save_outgoing: bool,
    incoming: Option<(&WorkspaceSnapshot, &Path)>,
    store_path: &Path,
) -> Result<()> {
    let root = outgoing.map(|(_, root)| root);
    check_clean(editor, root, false)?;
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::validate(snapshot, mounted_root)?;
    }
    if save_outgoing {
        let (identity, mounted_root) = outgoing
            .ok_or_else(|| anyhow!("No outgoing project to save"))?;
        let snapshot = sessions::capture(editor, identity.clone(), mounted_root)?;
        let mut store = SessionStore::read(store_path)?;
        store.insert(snapshot);
        store.save(store_path)?;
    }
    prepare_clean_workspace(editor, root)?;
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::restore(editor, snapshot, mounted_root)?;
    }
    Ok(())
}

/** Transition with live terminal preservation. Validate and save before detaching
 * any PTY. The caller activates the target only after this returns successfully. */
pub fn transition_with_terminals(
    editor: &mut Editor,
    compositor: &mut crate::compositor::Compositor,
    outgoing: Option<(&ProjectIdentity, &Path)>,
    save_outgoing: bool,
    incoming: Option<(&WorkspaceSnapshot, &Path)>,
    target_owner: Option<&ProjectIdentity>,
    store_path: &Path,
) -> Result<()> {
    let root = outgoing.map(|(_, root)| root);
    let owner = outgoing.map(|(identity, _)| identity);
    let buffers = check_clean(editor, root, true)?;
    let terminals: Vec<_> = buffers.iter().filter(|buffer| buffer.kind == BufferKind::Terminal)
        .map(|buffer| buffer.id).collect();
    for &id in &terminals {
        let terminal = compositor.find_terminal_document(id)
            .ok_or_else(|| anyhow!("Terminal component missing; transition cancelled"))?;
        ensure!(terminal.workspace_owner() == owner, "Terminal belongs to a different workspace");
    }
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::validate(snapshot, mounted_root)?;
    }
    if save_outgoing {
        let (identity, mounted_root) = outgoing.ok_or_else(|| anyhow!("No outgoing project to save"))?;
        let snapshot = capture_live(editor, compositor, identity, mounted_root)?;
        let mut store = SessionStore::read(store_path)?;
        store.insert(snapshot);
        store.save(store_path)?;
    }
    for id in terminals {
        let name = editor.terminal_names.get(&id).cloned().unwrap_or_else(|| "terminal".into());
        ensure!(compositor.park_terminal(id, name), "Terminal could not be parked");
        if editor.close_document(id, false).is_err() {
            if let Some(name) = compositor.reattach_terminal(id, id) {
                editor.terminal_documents.insert(id);
                editor.terminal_names.insert(id, name);
            }
            compositor.restore_parked_terminals(editor, owner);
            return Err(anyhow!("Could not detach terminal buffer"));
        }
    }
    if let Err(error) = prepare_clean_workspace(editor, root) {
        compositor.restore_parked_terminals(editor, owner);
        return Err(error);
    }
    if let Some((snapshot, mounted_root)) = incoming {
        let mut parked = compositor.parked_terminal_ids(target_owner);
        // Legacy snapshots have no identities; retain their positional behavior.
        let mut slots: Vec<Option<helix_view::DocumentId>> = if snapshot.terminals.is_empty() {
            parked.drain(..).map(Some).collect()
        } else {
            snapshot.terminals.iter().map(|saved| {
                let index = parked.iter().position(|&id| compositor.parked_terminal_identity(id) == Some(saved.identity.as_str()))?;
                Some(parked.remove(index))
            }).collect()
        };
        slots.extend(parked.into_iter().map(Some));
        let mut warnings = Vec::new();
        sessions::restore_ordered(editor, snapshot, mounted_root, slots.len(), |editor, index| {
            if let Some(old_id) = slots[index] {
                let id = editor.new_file(helix_view::editor::Action::Load);
                let name = compositor.reattach_terminal(old_id, id)?;
                editor.terminal_documents.insert(id);
                editor.terminal_names.insert(id, name);
                return Some(id);
            }
            let saved = snapshot.terminals.get(index)?;
            // Restore a shell, never replay an arbitrary saved command.
            if !matches!(&snapshot.project, ProjectIdentity::Local { .. }) {
                warnings.push(format!("{}: remote terminal recreation is not supported yet", saved.name));
                return None;
            }
            let directory = if saved.directory.is_dir() { saved.directory.as_path() } else { mounted_root };
            let shell = std::env::var("SHELL").unwrap_or_else(|_| "sh".to_owned());
            match crate::terminal::runtime::RunningTerminal::spawn(&shell, &[], directory, 80, 24, 1000) {
                Ok(terminal) => {
                    let id = editor.new_file(helix_view::editor::Action::Load);
                    editor.terminal_documents.insert(id);
                    editor.terminal_names.insert(id, saved.name.clone());
                    compositor.push(Box::new(crate::ui::terminal::TerminalView::new(terminal, id)
                        .with_workspace(Some(snapshot.project.clone()), directory.to_path_buf())
                        .with_session_identity(saved.identity.clone())));
                    Some(id)
                }
                Err(error) => {
                    warnings.push(format!("{}: {error}", saved.name));
                    None
                }
            }
        })?;
        if !warnings.is_empty() {
            editor.set_error(format!("Some terminals could not be restored: {}", warnings.join("; ")));
        }
    } else {
        let restored = compositor.restore_parked_terminals(editor, target_owner);
        if let Some(&id) = restored.first() {
            editor.switch(id, helix_view::editor::Action::Replace);
        }
    }
    Ok(())
}

/// Capture workspace metadata without closing buffers or changing terminal state.
pub fn capture_live(editor: &Editor, compositor: &mut crate::compositor::Compositor, identity: &ProjectIdentity, mounted_root: &Path) -> Result<WorkspaceSnapshot> {
    let terminals: Vec<_> = editor.documents().filter(|doc| editor.terminal_documents.contains(&doc.id())).map(|doc| doc.id()).collect();
    let mut snapshot = sessions::capture(editor, identity.clone(), mounted_root)?;
    for &id in &terminals {
        let terminal = compositor.find_terminal_document(id).ok_or_else(|| anyhow!("Terminal component missing"))?;
        ensure!(terminal.workspace_owner() == Some(identity), "Terminal belongs to a different workspace");
        snapshot.terminals.push(sessions::TerminalSnapshot {
            identity: terminal.session_identity().to_owned(),
            name: editor.terminal_names.get(&id).cloned().unwrap_or_else(|| "terminal".into()),
            directory: if matches!(identity, ProjectIdentity::Local { .. }) {
                terminal.terminal().working_directory()
                    .unwrap_or_else(|| terminal.launch_directory().unwrap_or(mounted_root).to_path_buf())
            } else {
                // A local SSH client's cwd is not the remote shell's cwd.
                terminal.launch_directory().unwrap_or(mounted_root).to_path_buf()
            },
        });
    }

    Ok(snapshot)
}

/// Compare only persisted metadata, not document contents or terminal output.
pub fn has_changed(snapshot: &WorkspaceSnapshot, previous: Option<&WorkspaceSnapshot>) -> bool {
    match previous {
        Some(previous) => snapshot != previous,
        None => !snapshot.documents.is_empty() || !snapshot.terminals.is_empty(),
    }
}
