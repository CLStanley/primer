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
fn check_clean(editor: &Editor, root: Option<&Path>) -> Result<Vec<WorkspaceBuffer>> {
    ensure!(editor.write_count == 0, "Wait for pending document writes");
    let buffers = inventory(editor, root);
    ensure!(!buffers.iter().any(|buffer| buffer.modified), "Workspace contains unsaved documents");
    ensure!(!buffers.iter().any(|buffer| buffer.kind == BufferKind::Terminal), "Workspace contains live terminals");
    Ok(buffers)
}

pub fn prepare_clean_workspace(editor: &mut Editor, root: Option<&Path>) -> Result<()> {
    let buffers = check_clean(editor, root)?;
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
    check_clean(editor, root)?;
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
