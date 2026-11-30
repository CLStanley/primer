//! Versioned workspace metadata, independent of live editor state.
use std::{fs, io, path::{Path, PathBuf}};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::registry::ProjectRegistry;

const VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProjectIdentity {
    Local { root: PathBuf },
    Remote { destination: String, root: PathBuf },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DocumentSnapshot {
    pub path: PathBuf,
    pub cursor: usize,
    pub scroll: usize,
    #[serde(default)]
    pub ranges: Vec<(usize, usize)>,
    #[serde(default)]
    pub primary: usize,
    #[serde(default)]
    pub horizontal_offset: usize,
    #[serde(default)]
    pub vertical_offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum PaneLayout {
    Pane { document: DocumentSnapshot, focused: bool },
    Terminal { index: usize, focused: bool },
    Group { horizontal: bool, children: Vec<PaneLayout> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "index", rename_all = "kebab-case")]
pub enum BufferOrder { Document(usize), Terminal(usize) }

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TerminalSnapshot {
    pub identity: String,
    pub name: String,
    pub directory: PathBuf,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceSnapshot {
    pub project: ProjectIdentity,
    pub documents: Vec<DocumentSnapshot>,
    pub active_document: Option<usize>,
    #[serde(default)]
    pub buffer_order: Vec<BufferOrder>,
    #[serde(default)]
    pub terminals: Vec<TerminalSnapshot>,
    #[serde(default)]
    pub layout: Option<PaneLayout>,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SessionStore {
    version: u32,
    sessions: Vec<WorkspaceSnapshot>,
}

impl Default for SessionStore {
    fn default() -> Self {
        Self { version: VERSION, sessions: Vec::new() }
    }
}

impl SessionStore {
    pub fn default_path() -> Result<PathBuf> {
        Ok(ProjectRegistry::default_path()?.with_file_name("sessions.json"))
    }

    pub fn read(path: &Path) -> Result<Self> {
        let bytes = match fs::read(path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(error) => return Err(error.into()),
        };
        let store: Self = serde_json::from_slice(&bytes).context("Invalid project session store")?;
        anyhow::ensure!(store.version == VERSION, "Unsupported project session version: {}", store.version);
        Ok(store)
    }

    pub fn get(&self, project: &ProjectIdentity) -> Option<&WorkspaceSnapshot> {
        self.sessions.iter().find(|session| &session.project == project)
    }

    pub fn insert(&mut self, snapshot: WorkspaceSnapshot) {
        self.clear(&snapshot.project);
        self.sessions.push(snapshot);
    }

    pub fn clear(&mut self, project: &ProjectIdentity) {
        self.sessions.retain(|session| &session.project != project);
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("Session store has no parent directory")?;
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        serde_json::to_writer_pretty(temporary.as_file_mut(), self)?;
        temporary.as_file().sync_all()?;
        temporary.persist(path).context("Replacing project session store")?;
        Ok(())
    }
}

/// Capture file-backed buffers in the project, without modifying the editor.
/// For remote projects, mounted_root is the local mount of the project root.
pub fn capture(
    editor: &helix_view::Editor,
    project: ProjectIdentity,
    mounted_root: &Path,
) -> Result<WorkspaceSnapshot> {
    let root = match &project {
        ProjectIdentity::Local { root } | ProjectIdentity::Remote { root, .. } => root,
    };
    anyhow::ensure!(root.is_absolute() && mounted_root.is_absolute(), "Project roots must be absolute");
    let focused = editor.tree.views().find(|(_, focused)| *focused).map(|(view, _)| view);
    let mut documents = Vec::new();
    let mut active_document = None;
    let mut buffer_order = Vec::new();
    let mut terminal_index = 0;
    for doc in editor.documents() {
        if editor.terminal_documents.contains(&doc.id()) {
            buffer_order.push(BufferOrder::Terminal(terminal_index));
            terminal_index += 1;
            continue;
        }
        let Some(path) = doc.path() else { continue };
        let Ok(relative) = path.strip_prefix(mounted_root) else { continue };
        let view = focused.filter(|view| doc.selections().contains_key(&view.id))
            .or_else(|| editor.tree.views().map(|(view, _)| view)
                .find(|view| doc.selections().contains_key(&view.id)));
        let (cursor, scroll) = view.map(|view| (
            doc.selection(view.id).primary().cursor(doc.text().slice(..)),
            doc.view_offset(view.id).anchor,
        )).unwrap_or_default();
        if focused.is_some_and(|view| view.doc == doc.id()) {
            active_document = Some(documents.len());
        }
        let (ranges, primary, horizontal_offset, vertical_offset) = view.map(|view| {
            let selection = doc.selection(view.id);
            let offset = doc.view_offset(view.id);
            (selection.ranges().iter().map(|range| (range.anchor, range.head)).collect(),
             selection.primary_index(), offset.horizontal_offset, offset.vertical_offset)
        }).unwrap_or_default();
        buffer_order.push(BufferOrder::Document(documents.len()));
        documents.push(DocumentSnapshot { path: root.join(relative), cursor, scroll,
            ranges, primary, horizontal_offset, vertical_offset });
    }
    fn capture_layout(
        editor: &helix_view::Editor,
        tree: helix_view::tree::SplitTree,
        root: &Path,
        mounted_root: &Path,
    ) -> Option<PaneLayout> {
        use helix_view::tree::{Layout, SplitTree};
        match tree {
            SplitTree::Pane(id) => {
                let view = editor.tree.get(id);
                if editor.terminal_documents.contains(&view.doc) {
                    let index = editor.documents().filter(|doc| editor.terminal_documents.contains(&doc.id())).position(|doc| doc.id() == view.doc)?;
                    return Some(PaneLayout::Terminal { index, focused: editor.tree.focus == id });
                }
                let doc = editor.document(view.doc)?;
                let relative = doc.path()?.strip_prefix(mounted_root).ok()?;
                let selection = doc.selection(id);
                let offset = doc.view_offset(id);
                Some(PaneLayout::Pane {
                    document: DocumentSnapshot {
                        path: root.join(relative),
                        cursor: selection.primary().cursor(doc.text().slice(..)),
                        scroll: offset.anchor,
                        ranges: selection.ranges().iter().map(|range| (range.anchor, range.head)).collect(),
                        primary: selection.primary_index(),
                        horizontal_offset: offset.horizontal_offset,
                        vertical_offset: offset.vertical_offset,
                    },
                    focused: editor.tree.focus == id,
                })
            }
            SplitTree::Group { layout, children } => {
                let mut children: Vec<_> = children.into_iter()
                    .filter_map(|child| capture_layout(editor, child, root, mounted_root)).collect();
                match children.len() {
                    0 => None,
                    1 => children.pop(),
                    _ => Some(PaneLayout::Group { horizontal: layout == Layout::Horizontal, children }),
                }
            }
        }
    }
    let layout = capture_layout(editor, editor.tree.split_tree(), root, mounted_root);
    Ok(WorkspaceSnapshot { project, documents, active_document, buffer_order, terminals: Vec::new(), layout })
}

fn validate_layout(layout: &PaneLayout, documents: &[DocumentSnapshot], depth: usize) -> Result<usize> {
        anyhow::ensure!(depth <= 64, "Session layout is too deeply nested");
        match layout {
            PaneLayout::Pane { document, focused } => {
                anyhow::ensure!(documents.iter().any(|doc| doc.path == document.path), "Pane document missing from session");
                Ok(usize::from(*focused))
            }
            PaneLayout::Terminal { focused, .. } => Ok(usize::from(*focused)),
            PaneLayout::Group { children, .. } => {
                anyhow::ensure!(children.len() >= 2, "Invalid session split group");
                let mut focused = 0;
                for child in children {
                    focused += validate_layout(child, documents, depth + 1)?;
                }
                Ok(focused)
            }
        }
    }

/// Validate the incoming snapshot without changing the editor.
pub fn validate(snapshot: &WorkspaceSnapshot, mounted_root: &Path) -> Result<Vec<PathBuf>> {
    let root = match &snapshot.project {
        ProjectIdentity::Local { root } | ProjectIdentity::Remote { root, .. } => root,
    };
    anyhow::ensure!(root.is_absolute() && mounted_root.is_absolute(), "Project roots must be absolute");
    anyhow::ensure!(snapshot.active_document.is_none_or(|index| index < snapshot.documents.len()), "Invalid active document index");
    let mut identities = std::collections::BTreeSet::new();
    for terminal in &snapshot.terminals {
        anyhow::ensure!(!terminal.identity.is_empty() && identities.insert(&terminal.identity), "Invalid terminal identity");
        anyhow::ensure!(terminal.directory.is_absolute(), "Invalid terminal directory");
    }
    let mut seen_documents = std::collections::BTreeSet::new();
    let mut seen_terminals = std::collections::BTreeSet::new();
    for entry in &snapshot.buffer_order {
        match *entry {
            BufferOrder::Document(index) => anyhow::ensure!(index < snapshot.documents.len() && seen_documents.insert(index), "Invalid document buffer order"),
            BufferOrder::Terminal(index) => anyhow::ensure!(seen_terminals.insert(index), "Duplicate terminal buffer order"),
        }
    }
    let canonical_root = fs::canonicalize(mounted_root)?;
    let paths = snapshot.documents.iter().map(|doc| -> Result<PathBuf> {
        let relative = doc.path.strip_prefix(root).context("Session document outside project")?;
        anyhow::ensure!(relative.components().all(|part| matches!(part, std::path::Component::Normal(_))), "Invalid session document path");
        let path = fs::canonicalize(canonical_root.join(relative))?;
        anyhow::ensure!(path.starts_with(&canonical_root) && path.is_file(), "Session document outside project or not a file");
        Ok(path)
    }).collect::<Result<Vec<_>>>()?;
    if let Some(layout) = &snapshot.layout {
        anyhow::ensure!(validate_layout(layout, &snapshot.documents, 0)? <= 1, "Multiple focused session panes");
    }
    Ok(paths)
}

/// Restore file-backed buffers additively. Never close existing documents.
/// Resolve all paths before opening any buffers; reject paths outside the project.
pub fn restore(
    editor: &mut helix_view::Editor,
    snapshot: &WorkspaceSnapshot,
    mounted_root: &Path,
) -> Result<()> {
    restore_with_terminals(editor, snapshot, mounted_root, &[])
}

pub fn restore_with_terminals(
    editor: &mut helix_view::Editor,
    snapshot: &WorkspaceSnapshot,
    mounted_root: &Path,
    terminals: &[helix_view::DocumentId],
) -> Result<()> {
    restore_ordered(editor, snapshot, mounted_root, terminals.len(), |_, index| terminals.get(index).copied())
}

/// Create or reattach terminal buffers in the same sequence as file buffers.
pub fn restore_ordered(
    editor: &mut helix_view::Editor,
    snapshot: &WorkspaceSnapshot,
    mounted_root: &Path,
    terminal_count: usize,
    mut attach: impl FnMut(&mut helix_view::Editor, usize) -> Option<helix_view::DocumentId>,
) -> Result<()> {
    use helix_view::{editor::Action, view::ViewPosition};
    use helix_core::{Range, Selection};
    let paths = validate(snapshot, mounted_root)?;
    fn apply_state(editor: &mut helix_view::Editor, id: helix_view::DocumentId, view_id: helix_view::ViewId, saved: &DocumentSnapshot) {
        if let Some(doc) = editor.document_mut(id) {
            let len = doc.text().len_chars();
            let selection = if saved.ranges.is_empty() {
                Selection::point(saved.cursor.min(len))
            } else {
                Selection::new(saved.ranges.iter().map(|&(anchor, head)| Range::new(anchor.min(len), head.min(len))).collect(),
                    saved.primary.min(saved.ranges.len() - 1))
            };
            doc.set_selection(view_id, selection);
            doc.set_view_offset(view_id, ViewPosition { anchor: saved.scroll.min(len),
                horizontal_offset: saved.horizontal_offset, vertical_offset: saved.vertical_offset });
        }
    }

    if snapshot.layout.is_some() {
        anyhow::ensure!(editor.tree.views().count() <= 1, "Restore requires an empty or single-pane workspace");
    }

    let mut ids = std::collections::BTreeMap::new();
    let mut active_id = None;
    let mut order = snapshot.buffer_order.clone();
    for index in 0..paths.len() {
        if !order.contains(&BufferOrder::Document(index)) { order.push(BufferOrder::Document(index)); }
    }
    for index in 0..terminal_count {
        if !order.contains(&BufferOrder::Terminal(index)) { order.push(BufferOrder::Terminal(index)); }
    }
    let mut terminals = vec![None; terminal_count];
    for entry in order {
        let index = match entry {
            BufferOrder::Terminal(index) => {
                if index < terminal_count { terminals[index] = attach(editor, index); }
                continue;
            }
            BufferOrder::Document(index) => index,
        };
        let (path, saved) = (&paths[index], &snapshot.documents[index]);
        let action = if editor.tree.is_empty() { Action::VerticalSplit } else { Action::Load };
        let id = editor.open(path, action)?;
        ids.insert(saved.path.clone(), id);
        let view_id = editor.tree.focus;
        apply_state(editor, id, view_id, saved);
        if snapshot.active_document == Some(index) {
            active_id = Some(id);
        }
    }

    fn first_document(layout: &PaneLayout, ids: &std::collections::BTreeMap<PathBuf, helix_view::DocumentId>, terminals: &[Option<helix_view::DocumentId>]) -> helix_view::DocumentId {
        match layout {
            PaneLayout::Pane { document, .. } => ids[&document.path],
            PaneLayout::Terminal { index, .. } => terminals[*index].expect("validated terminal pane"),
            PaneLayout::Group { children, .. } => first_document(&children[0], ids, terminals),
        }
    }

    fn rebuild(
        editor: &mut helix_view::Editor,
        layout: &PaneLayout,
        ids: &std::collections::BTreeMap<PathBuf, helix_view::DocumentId>,
        terminals: &[Option<helix_view::DocumentId>],
        view: helix_view::ViewId,
        focused: &mut Option<helix_view::ViewId>,
    ) {
        editor.focus(view);
        match layout {
            PaneLayout::Pane { document, focused: is_focused } => {
                let id = ids[&document.path];
                editor.switch(id, Action::Replace);
                if *is_focused { *focused = Some(view); }
            }
            PaneLayout::Terminal { index, focused: is_focused } => {
                editor.switch(terminals[*index].expect("validated terminal pane"), Action::Replace);
                if *is_focused { *focused = Some(view); }
            }
            PaneLayout::Group { horizontal, children } => {
                let mut views = vec![view];
                // Create siblings before nesting their descendants.
                for child in &children[1..] {
                    let action = if *horizontal { Action::HorizontalSplit } else { Action::VerticalSplit };
                    editor.switch(first_document(child, ids, terminals), action);
                    views.push(editor.tree.focus);
                }
                for (child, view) in children.iter().zip(views) {
                    rebuild(editor, child, ids, terminals, view, focused);
                }
            }
        }
    }

    fn restore_pane_state(editor: &mut helix_view::Editor, layout: &PaneLayout, views: &mut impl Iterator<Item = helix_view::ViewId>) {
        match layout {
            PaneLayout::Pane { document, .. } => {
                if let Some(view) = views.next() {
                    let id = editor.tree.get(view).doc;
                    apply_state(editor, id, view, document);
                }
            }
            PaneLayout::Terminal { .. } => { views.next(); }
            PaneLayout::Group { children, .. } => {
                for child in children { restore_pane_state(editor, child, views); }
            }
        }
    }

    fn available_layout(layout: &PaneLayout, terminals: &[Option<helix_view::DocumentId>]) -> Option<PaneLayout> {
        match layout {
            PaneLayout::Terminal { index, .. } if terminals.get(*index).is_none_or(|id| id.is_none()) => None,
            PaneLayout::Group { horizontal, children } => {
                let mut children: Vec<_> = children.iter().filter_map(|child| available_layout(child, terminals)).collect();
                match children.len() { 0 => None, 1 => children.pop(), _ => Some(PaneLayout::Group { horizontal: *horizontal, children }) }
            }
            _ => Some(layout.clone()),
        }
    }
    let layout = snapshot.layout.as_ref().and_then(|layout| available_layout(layout, &terminals));
    if let Some(layout) = &layout {
        let mut focused = None;
        let view = editor.tree.focus;
        rebuild(editor, layout, &ids, &terminals, view, &mut focused);
        if let Some(view) = focused { editor.focus(view); }
        fn leaves(tree: helix_view::tree::SplitTree, out: &mut Vec<helix_view::ViewId>) {
            match tree {
                helix_view::tree::SplitTree::Pane(view) => out.push(view),
                helix_view::tree::SplitTree::Group { children, .. } => {
                    for child in children { leaves(child, out); }
                }
            }
        }
        let mut views = Vec::new();
        leaves(editor.tree.split_tree(), &mut views);
        restore_pane_state(editor, layout, &mut views.into_iter());
    } else if let Some(id) = active_id {
        editor.switch(id, Action::Replace);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_clear_are_identity_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        let mut store = SessionStore::read(&path).unwrap();
        let local = ProjectIdentity::Local { root: PathBuf::from("/code") };
        let remote = ProjectIdentity::Remote { destination: "user@host".into(), root: PathBuf::from("/code") };
        for project in [local.clone(), remote.clone()] {
            store.insert(WorkspaceSnapshot {
                project, documents: vec![DocumentSnapshot { path: PathBuf::from("/code/main.rs"), cursor: 12, scroll: 3, ranges: vec![(12, 8), (20, 22)], primary: 1, horizontal_offset: 4, vertical_offset: 2 }],
                active_document: Some(0),
                buffer_order: vec![BufferOrder::Document(0)],
                terminals: Vec::new(),
                layout: None,
            });
        }
        store.save(&path).unwrap();
        let mut restored = SessionStore::read(&path).unwrap();
        assert_eq!(restored.get(&local), store.get(&local));
        restored.clear(&local);
        restored.save(&path).unwrap();
        let restored = SessionStore::read(&path).unwrap();
        assert!(restored.get(&local).is_none());
        assert!(restored.get(&remote).is_some());
    }

    #[test]
    fn invalid_or_unknown_version_is_not_treated_as_empty() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        for data in ["not json", r#"{"version":99,"sessions":[]}"#] {
            fs::write(&path, data).unwrap();
            assert!(SessionStore::read(&path).is_err());
            assert_eq!(fs::read_to_string(&path).unwrap(), data);
        }
    }
}
