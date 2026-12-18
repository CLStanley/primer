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

use super::sessions::{self, ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef, WorkspaceSnapshot};

/// What to persist for the outgoing workspace before leaving it.
#[derive(Debug, Clone)]
pub enum WorkspaceSave {
    /// Leave without persisting.
    Skip,
    /// Overwrite the saved workspace with the same identity.
    Update,
    /// Persist under a new identity, optionally named.
    New(WorkspaceId, Option<String>),
}

/// Persist a captured snapshot under the requested save mode. An update keeps
/// the saved workspace's display metadata; a new workspace never inherits it.
pub fn persist(
    identity: &ProjectIdentity,
    workspace: &WorkspaceId,
    save: &WorkspaceSave,
    snapshot: WorkspaceSnapshot,
    store_path: &Path,
) -> Result<()> {
    let mut store = SessionStore::read(store_path)?;
    let mut snapshot = snapshot;
    match save {
        WorkspaceSave::Skip => return Ok(()),
        // An update keeps the saved workspace's display metadata.
        WorkspaceSave::Update => {
            if let Some(existing) = store.get_workspace(identity, workspace) {
                snapshot.name = existing.name.clone();
                snapshot.is_default = existing.is_default;
            }
        }
        WorkspaceSave::New(_, name) => snapshot.name = name.clone(),
    }
    store.insert(snapshot);
    store.save(store_path)
}

/// The caller chooses whether to save the outgoing snapshot and restore the
/// incoming one. Project activation itself remains the caller's responsibility.
pub fn transition(
    editor: &mut Editor,
    outgoing: Option<(&ProjectIdentity, &WorkspaceId, &Path)>,
    save: WorkspaceSave,
    incoming: Option<(&WorkspaceSnapshot, &Path)>,
    store_path: &Path,
) -> Result<()> {
    let root = outgoing.map(|(_, _, root)| root);
    check_clean(editor, root, false)?;
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::validate(snapshot, mounted_root)?;
    }
    if !matches!(save, WorkspaceSave::Skip) {
        let (identity, workspace, mounted_root) = outgoing
            .ok_or_else(|| anyhow!("No outgoing workspace to save"))?;
        let workspace = match &save { WorkspaceSave::New(workspace, _) => workspace, _ => workspace };
        let snapshot = sessions::capture(editor, identity.clone(), workspace.clone(), mounted_root)?;
        persist(identity, workspace, &save, snapshot, store_path)?;
    }
    prepare_clean_workspace(editor, root)?;
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::restore(editor, snapshot, mounted_root)?;
    }
    Ok(())
}

/** Transition with live terminal preservation. Validate and save before detaching
 * any PTY. The caller activates the target only after this returns successfully.
 *
 * The transition is not an atomic transaction: failure paths reattach parked
 * terminals where possible, but full partial-transition recovery is deferred
 * (see docs/projects-implementation-plan.md). */
pub fn transition_with_terminals(
    editor: &mut Editor,
    compositor: &mut crate::compositor::Compositor,
    outgoing: Option<(&ProjectIdentity, &WorkspaceId, &Path)>,
    save: WorkspaceSave,
    incoming: Option<(&WorkspaceSnapshot, &Path)>,
    target_owner: Option<&WorkspaceRef>,
    store_path: &Path,
) -> Result<()> {
    let started = std::time::Instant::now();
    let root = outgoing.map(|(_, _, root)| root);
    let owner = outgoing.map(|(identity, workspace, _)| WorkspaceRef::new(identity.clone(), workspace.clone()));
    let buffers = check_clean(editor, root, true)?;
    let terminals: Vec<_> = buffers.iter().filter(|buffer| buffer.kind == BufferKind::Terminal)
        .map(|buffer| buffer.id).collect();
    for &id in &terminals {
        let terminal = compositor.find_terminal_document(id)
            .ok_or_else(|| anyhow!("Terminal component missing; transition cancelled"))?;
        ensure!(terminal.workspace_owner() == owner.as_ref(), "Terminal belongs to a different workspace");
    }
    if let Some((snapshot, mounted_root)) = incoming {
        sessions::validate(snapshot, mounted_root)?;
    }
    // A never-saved outgoing workspace cannot be returned to after leaving it.
    // Discarding it must end its terminals, and saving it for the first time
    // must associate them with the identity it was saved under. A saved
    // workspace keeps its terminal ownership in every case.
    let outgoing_unsaved = !terminals.is_empty() && match (&save, outgoing) {
        (WorkspaceSave::Skip | WorkspaceSave::New(_, _), Some((identity, workspace, _))) => {
            sessions::SessionStore::read(store_path)?.get_workspace(identity, workspace).is_none()
        },
        _ => false,
    };
    if !matches!(save, WorkspaceSave::Skip) {
        let (identity, workspace, mounted_root) = outgoing.ok_or_else(|| anyhow!("No outgoing workspace to save"))?;
        // Capture against the original workspace: live terminals still belong to it.
        // Only the persisted snapshot takes the new identity for Save As New.
        let snapshot = capture_live(editor, compositor, identity, workspace, mounted_root)?;
        let target = match &save { WorkspaceSave::New(workspace, _) => workspace, _ => workspace };
        let mut snapshot = snapshot;
        snapshot.workspace = target.clone();
        persist(identity, target, &save, snapshot, store_path)?;
    }
    log::debug!("Workspace transition preparation: {:?}", started.elapsed());
    let detach_started = std::time::Instant::now();
    for id in terminals {
        let name = editor.terminal_names.get(&id).cloned().unwrap_or_else(|| "terminal".into());
        ensure!(compositor.park_terminal(id, name), "Terminal could not be parked");
        if editor.close_document(id, false).is_err() {
            if let Some(name) = compositor.reattach_terminal(id, id) {
                editor.terminal_documents.insert(id);
                editor.terminal_names.insert(id, name);
            }
            compositor.restore_parked_terminals(editor, owner.as_ref());
            return Err(anyhow!("Could not detach terminal buffer"));
        }
    }
    if let Err(error) = prepare_clean_workspace(editor, root) {
        compositor.restore_parked_terminals(editor, owner.as_ref());
        return Err(error);
    }
    log::debug!("Workspace transition detach: {:?}", detach_started.elapsed());
    let restore_started = std::time::Instant::now();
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
                        .with_workspace(Some(WorkspaceRef::new(snapshot.project.clone(), snapshot.workspace.clone())), directory.to_path_buf())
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
    log::debug!("Workspace transition restore: {:?}", restore_started.elapsed());
    // Terminal lifecycle for a never-saved outgoing workspace, applied only
    // after the rest of the transition succeeded.
    if outgoing_unsaved {
        match &save {
            WorkspaceSave::Skip => {
                if let Some((identity, workspace, _)) = outgoing {
                    // Discarding ended the workspace, so parked sessions under
                    // its lost identity would be inaccessible. End them; sessions
                    // that cannot be terminated stay parked and are reported.
                    let (_, failures) = compositor.discard_parked_terminals(&WorkspaceRef::new(identity.clone(), workspace.clone()));
                    if !failures.is_empty() {
                        editor.set_error(format!("{} parked terminal session(s) could not be terminated: {}", failures.len(), failures.join("; ")));
                    }
                }
            },
            WorkspaceSave::New(new_workspace, _) => {
                if let Some((identity, workspace, _)) = outgoing {
                    // First-time save: associate the terminals with the identity
                    // the workspace was just saved under.
                    compositor.reassign_parked_terminals(
                        &WorkspaceRef::new(identity.clone(), workspace.clone()),
                        &WorkspaceRef::new(identity.clone(), new_workspace.clone()),
                    );
                }
            },
            WorkspaceSave::Update => {}
        }
    }
    log::debug!("Workspace transition total: {:?}", started.elapsed());
    Ok(())
}

/// Capture workspace metadata without closing buffers or changing terminal state.
pub fn capture_live(editor: &Editor, compositor: &mut crate::compositor::Compositor, identity: &ProjectIdentity, workspace: &WorkspaceId, mounted_root: &Path) -> Result<WorkspaceSnapshot> {
    let terminals: Vec<_> = editor.documents().filter(|doc| editor.terminal_documents.contains(&doc.id())).map(|doc| doc.id()).collect();
    let owner = WorkspaceRef::new(identity.clone(), workspace.clone());
    let mut snapshot = sessions::capture(editor, identity.clone(), workspace.clone(), mounted_root)?;
    for &id in &terminals {
        let terminal = compositor.find_terminal_document(id).ok_or_else(|| anyhow!("Terminal component missing"))?;
        ensure!(terminal.workspace_owner() == Some(&owner), "Terminal belongs to a different workspace");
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

/// Compare only persisted layout state, not document contents, terminal output
/// or display metadata such as the workspace name and default designation.
pub fn has_changed(snapshot: &WorkspaceSnapshot, previous: Option<&WorkspaceSnapshot>) -> bool {
    match previous {
        Some(previous) => snapshot.layout_state() != previous.layout_state(),
        None => !snapshot.documents.is_empty() || !snapshot.terminals.is_empty(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::projects::sessions::{BufferOrder, DocumentSnapshot, PaneLayout, ProjectIdentity, TerminalSnapshot, WorkspaceId};

    fn document(path: &str) -> DocumentSnapshot {
        DocumentSnapshot { path: path.into(), cursor: 0, scroll: 0, ranges: Vec::new(), primary: 0, horizontal_offset: 0, vertical_offset: 0 }
    }

    fn snapshot(documents: Vec<DocumentSnapshot>, terminals: Vec<TerminalSnapshot>, layout: Option<PaneLayout>) -> WorkspaceSnapshot {
        let buffer_order = documents.iter().enumerate().map(|(index, _)| BufferOrder::Document(index)).collect();
        WorkspaceSnapshot {
            project: ProjectIdentity::Local { root: "/code".into() },
            workspace: WorkspaceId::new(),
            name: None,
            is_default: false,
            documents,
            active_document: None,
            buffer_order,
            terminals,
            layout,
        }
    }

    #[test]
    fn display_metadata_does_not_count_as_change() {
        let saved = snapshot(vec![document("/code/main.rs")], Vec::new(), None);
        let mut live = saved.clone();
        live.name = Some("renamed".into());
        live.is_default = true;
        assert!(!has_changed(&live, Some(&saved)));
        // A workspace that was never saved only counts as changed when it holds buffers.
        assert!(!has_changed(&snapshot(Vec::new(), Vec::new(), None), None));
        assert!(has_changed(&saved, None));
    }

    #[test]
    fn layout_and_buffer_changes_are_detected() {
        let saved = snapshot(vec![document("/code/main.rs")], Vec::new(), None);
        let mut more_documents = saved.clone();
        more_documents.documents.push(document("/code/other.rs"));
        assert!(has_changed(&more_documents, Some(&saved)));
        let mut moved_cursor = saved.clone();
        moved_cursor.documents[0].cursor = 7;
        assert!(has_changed(&moved_cursor, Some(&saved)));
        let terminal = TerminalSnapshot { identity: "t1".into(), name: "shell".into(), directory: "/code".into() };
        let with_terminal = snapshot(Vec::new(), vec![terminal], None);
        assert!(has_changed(&with_terminal, Some(&saved)));
        let layout = Some(PaneLayout::Group { horizontal: true, children: vec![
            PaneLayout::Pane { document: document("/code/main.rs"), focused: true },
            PaneLayout::Pane { document: document("/code/other.rs"), focused: false },
        ]});
        let mut split = saved.clone();
        split.documents.push(document("/code/other.rs"));
        split.layout = layout;
        assert!(has_changed(&split, Some(&saved)));
        assert!(!has_changed(&split, Some(&split)));
    }
}
