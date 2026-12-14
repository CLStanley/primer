//! Versioned workspace metadata, independent of live editor state.
use std::{fs, io, path::{Path, PathBuf}};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use super::registry::ProjectRegistry;

const VERSION: u32 = 2;

#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
pub enum ProjectIdentity {
    Local { root: PathBuf },
    Remote { destination: String, root: PathBuf },
}

/// Stable workspace identity, independent of its display name.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WorkspaceId(String);

impl WorkspaceId {
    pub fn new() -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        Self(format!("{timestamp:x}-{:x}-{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)))
    }

    pub fn as_str(&self) -> &str { &self.0 }

    pub fn parse(text: &str) -> Result<Self> {
        anyhow::ensure!(!text.is_empty() && text.len() <= 64 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'), "Invalid workspace identity");
        Ok(Self(text.to_owned()))
    }
}

impl Default for WorkspaceId {
    fn default() -> Self { Self::new() }
}

impl std::fmt::Display for WorkspaceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(&self.0) }
}

/// A workspace within a project, used to scope live terminal ownership.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceRef {
    pub project: ProjectIdentity,
    pub workspace: WorkspaceId,
}

impl WorkspaceRef {
    pub fn new(project: ProjectIdentity, workspace: WorkspaceId) -> Self {
        Self { project, workspace }
    }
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
    pub workspace: WorkspaceId,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_default: bool,
    pub documents: Vec<DocumentSnapshot>,
    pub active_document: Option<usize>,
    #[serde(default)]
    pub buffer_order: Vec<BufferOrder>,
    #[serde(default)]
    pub terminals: Vec<TerminalSnapshot>,
    #[serde(default)]
    pub layout: Option<PaneLayout>,
}

/// Persisted layout state, excluding display metadata (name, default) that
/// live capture cannot know. Used for change detection.
pub type LayoutState = (Vec<DocumentSnapshot>, Option<usize>, Vec<BufferOrder>, Vec<TerminalSnapshot>, Option<PaneLayout>);

impl WorkspaceSnapshot {
    pub fn layout_state(&self) -> LayoutState {
        (self.documents.clone(), self.active_document, self.buffer_order.clone(), self.terminals.clone(), self.layout.clone())
    }
}

#[derive(Debug, Serialize, Deserialize)]
pub struct SessionStore {
    version: u32,
    sessions: Vec<WorkspaceSnapshot>,
}

/// Version 1 stored a single unnamed snapshot per project.
#[derive(Debug, Deserialize)]
struct LegacyStore {
    version: u32,
    sessions: Vec<LegacySnapshot>,
}

#[derive(Debug, Serialize, Deserialize)]
struct LegacySnapshot {
    project: ProjectIdentity,
    documents: Vec<DocumentSnapshot>,
    active_document: Option<usize>,
    #[serde(default)]
    buffer_order: Vec<BufferOrder>,
    #[serde(default)]
    terminals: Vec<TerminalSnapshot>,
    #[serde(default)]
    layout: Option<PaneLayout>,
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
        #[derive(Deserialize)]
        struct Version { version: u32 }
        let header: Version = serde_json::from_slice(&bytes).context("Invalid project session store")?;
        match header.version {
            VERSION => serde_json::from_slice(&bytes).context("Invalid project session store"),
            1 => {
                let legacy: LegacyStore = serde_json::from_slice(&bytes).context("Invalid project session store")?;
                anyhow::ensure!(legacy.version == 1);
                // Migrated workspaces keep their data and become the project default.
                // Each receives a fresh identity; the migration is written back
                // atomically before those identities are handed out, so a failed
                // write cannot leak identities that were never persisted. The
                // original version 1 store stays on disk for a later retry.
                let store = Self { version: VERSION, sessions: legacy.sessions.into_iter().map(|snapshot| WorkspaceSnapshot {
                    workspace: WorkspaceId::new(),
                    name: None,
                    is_default: true,
                    project: snapshot.project,
                    documents: snapshot.documents,
                    active_document: snapshot.active_document,
                    buffer_order: snapshot.buffer_order,
                    terminals: snapshot.terminals,
                    layout: snapshot.layout,
                }).collect() };
                store.save(path).context("Could not persist project session migration")?;
                Ok(store)
            }
            version => anyhow::bail!("Unsupported project session version: {version}"),
        }
    }

    pub fn workspaces(&self, project: &ProjectIdentity) -> Vec<&WorkspaceSnapshot> {
        self.sessions.iter().filter(|session| &session.project == project).collect()
    }

    pub fn get_workspace(&self, project: &ProjectIdentity, workspace: &WorkspaceId) -> Option<&WorkspaceSnapshot> {
        self.sessions.iter().find(|session| &session.project == project && session.workspace == *workspace)
    }

    /// The single optional default workspace of a project.
    pub fn default_workspace(&self, project: &ProjectIdentity) -> Option<&WorkspaceSnapshot> {
        self.sessions.iter().find(|session| &session.project == project && session.is_default)
    }

    /// Replace the workspace with the same identity. A default snapshot clears
    /// any other default of the same project.
    pub fn insert(&mut self, snapshot: WorkspaceSnapshot) {
        self.sessions.retain(|session| !(session.project == snapshot.project && session.workspace == snapshot.workspace));
        if snapshot.is_default {
            for session in self.sessions.iter_mut().filter(|session| session.project == snapshot.project) {
                session.is_default = false;
            }
        }
        self.sessions.push(snapshot);
    }

    /// Designate one workspace as default, or remove the designation with `None`.
    pub fn set_default(&mut self, project: &ProjectIdentity, workspace: Option<&WorkspaceId>) -> Result<()> {
        if let Some(workspace) = workspace {
            anyhow::ensure!(self.get_workspace(project, workspace).is_some(), "Unknown workspace");
        }
        for session in self.sessions.iter_mut().filter(|session| session.project == *project) {
            session.is_default = workspace.is_some_and(|workspace| &session.workspace == workspace);
        }
        Ok(())
    }

    pub fn rename(&mut self, project: &ProjectIdentity, workspace: &WorkspaceId, name: String) -> Result<()> {
        anyhow::ensure!(!name.trim().is_empty(), "Workspace name cannot be empty");
        let session = self.sessions.iter_mut()
            .find(|session| session.project == *project && session.workspace == *workspace)
            .ok_or_else(|| anyhow::anyhow!("Unknown workspace"))?;
        session.name = Some(name);
        Ok(())
    }

    pub fn remove(&mut self, project: &ProjectIdentity, workspace: &WorkspaceId) -> bool {
        let count = self.sessions.len();
        self.sessions.retain(|session| !(session.project == *project && session.workspace == *workspace));
        self.sessions.len() != count
    }

    /// Remove every saved workspace of a project.
    pub fn clear(&mut self, project: &ProjectIdentity) {
        self.sessions.retain(|session| &session.project != project);
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let parent = path.parent().context("Session store has no parent directory")?;
        fs::create_dir_all(parent)?;
        let mut temporary = tempfile::NamedTempFile::new_in(parent)?;
        {
            use std::io::Write;
            let mut writer = io::BufWriter::new(temporary.as_file_mut());
            serde_json::to_writer_pretty(&mut writer, self)?;
            writer.flush()?;
        }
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
    workspace: WorkspaceId,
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
    Ok(WorkspaceSnapshot { project, workspace, name: None, is_default: false, documents, active_document, buffer_order, terminals: Vec::new(), layout })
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
    let validation_started = std::time::Instant::now();
    let paths = validate(snapshot, mounted_root)?;
    log::debug!("Workspace restore validation: {:?}", validation_started.elapsed());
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
    // Prepare independent documents concurrently, but register them in saved buffer order.
    // Keep editor state, events, LSP and terminal attachment on the editor thread.
    let mut prepared = std::collections::BTreeMap::new();
    let workers = std::thread::available_parallelism().map_or(1, |n| n.get()).min(4);
    if workers > 1 && paths.len() > 1 {
        let started = std::time::Instant::now();
        let pending: Vec<_> = paths.iter().enumerate()
            .filter(|(_, path)| editor.document_id_by_path(path).is_none())
            .collect();
        let config = &editor.config;
        let loader = &editor.syn_loader;
        let runtime = tokio::runtime::Handle::try_current().ok();
        std::thread::scope(|scope| {
            for batch in pending.chunks(workers) {
                let handles: Vec<_> = batch.iter().map(|&(index, path)| {
                    let runtime = runtime.clone();
                    (index, std::thread::Builder::new().spawn_scoped(scope, move || {
                        let _guard = runtime.as_ref().map(|handle| handle.enter());
                        helix_view::Document::open(path, None, true, config.clone(), loader.clone())
                    }))
                }).collect();
                for (index, handle) in handles {
                    // A failed worker spawn falls back to the ordinary sequential open.
                    if let Ok(handle) = handle {
                        prepared.insert(index, handle.join().expect("document preparation worker panicked"));
                    }
                }
            }
        });
        log::debug!("Workspace restore parallel preparation: {:?}", started.elapsed());
    }
    let mut terminals = vec![None; terminal_count];
    for entry in order {
        let index = match entry {
            BufferOrder::Terminal(index) => {
                if index < terminal_count {
                    let started = std::time::Instant::now();
                    terminals[index] = attach(editor, index);
                    log::debug!("Workspace restore terminal {index}: {:?}", started.elapsed());
                }
                continue;
            }
            BufferOrder::Document(index) => index,
        };
        let (path, saved) = (&paths[index], &snapshot.documents[index]);
        let action = if editor.tree.is_empty() { Action::VerticalSplit } else { Action::Load };
        let started = std::time::Instant::now();
        let document = prepared.remove(&index).transpose()?;
        let id = editor.open_prepared(path, action, document)?;
        log::debug!("Workspace restore document {index}: {:?}", started.elapsed());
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
    let layout_started = std::time::Instant::now();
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
    log::debug!("Workspace restore layout: {:?}", layout_started.elapsed());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snapshot(project: ProjectIdentity, workspace: WorkspaceId) -> WorkspaceSnapshot {
        WorkspaceSnapshot {
            project,
            workspace,
            name: None,
            is_default: false,
            documents: vec![DocumentSnapshot { path: PathBuf::from("/code/main.rs"), cursor: 12, scroll: 3, ranges: vec![(12, 8), (20, 22)], primary: 1, horizontal_offset: 4, vertical_offset: 2 }],
            active_document: Some(0),
            buffer_order: vec![BufferOrder::Document(0)],
            terminals: Vec::new(),
            layout: None,
        }
    }

    #[test]
    fn round_trip_and_clear_are_identity_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        let mut store = SessionStore::read(&path).unwrap();
        let local = ProjectIdentity::Local { root: PathBuf::from("/code") };
        let remote = ProjectIdentity::Remote { destination: "user@host".into(), root: PathBuf::from("/code") };
        for project in [local.clone(), remote.clone()] {
            store.insert(snapshot(project, WorkspaceId::new()));
        }
        store.save(&path).unwrap();
        let mut restored = SessionStore::read(&path).unwrap();
        let local_workspace = restored.workspaces(&local).first().unwrap().workspace.clone();
        assert_eq!(restored.get_workspace(&local, &local_workspace), store.get_workspace(&local, &local_workspace));
        restored.clear(&local);
        restored.save(&path).unwrap();
        let restored = SessionStore::read(&path).unwrap();
        assert!(restored.workspaces(&local).first().is_none());
        assert!(restored.workspaces(&remote).first().is_some());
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

    #[test]
    fn multiple_workspaces_per_project_with_single_default() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        let mut store = SessionStore::read(&path).unwrap();
        let project = ProjectIdentity::Local { root: PathBuf::from("/code") };
        let first = WorkspaceId::new();
        let second = WorkspaceId::new();
        let mut default = snapshot(project.clone(), first.clone());
        default.is_default = true;
        store.insert(default);
        store.insert(snapshot(project.clone(), second.clone()));
        // Inserting another default clears the previous designation.
        let mut also_default = snapshot(project.clone(), second.clone());
        also_default.is_default = true;
        store.insert(also_default);
        assert_eq!(store.default_workspace(&project).unwrap().workspace, second);
        store.set_default(&project, Some(&first)).unwrap();
        assert_eq!(store.default_workspace(&project).unwrap().workspace, first);
        // Removing the designation keeps the workspace.
        store.set_default(&project, None).unwrap();
        assert!(store.default_workspace(&project).is_none());
        assert!(store.get_workspace(&project, &first).is_some());
        // Renaming is scoped to one workspace and rejects empty names.
        store.rename(&project, &first, "main".into()).unwrap();
        assert_eq!(store.get_workspace(&project, &first).unwrap().name.as_deref(), Some("main"));
        assert!(store.rename(&project, &first, "  ".into()).is_err());
        assert!(store.rename(&project, &second, String::new()).is_err());
        assert!(store.set_default(&project, Some(&WorkspaceId::new())).is_err());
        // Deleting one workspace leaves the others intact.
        assert!(store.remove(&project, &first));
        assert!(!store.remove(&project, &first));
        assert!(store.get_workspace(&project, &second).is_some());
        store.save(&path).unwrap();
        let restored = SessionStore::read(&path).unwrap();
        assert_eq!(restored.workspaces(&project).len(), 1);
        assert_eq!(restored.get_workspace(&project, &second).unwrap().name, None);
    }

    #[test]
    fn version_one_snapshots_migrate_without_losing_data() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        let project = ProjectIdentity::Local { root: PathBuf::from("/code") };
        let legacy = serde_json::json!({
            "version": 1,
            "sessions": [{
                "project": { "kind": "local", "root": "/code" },
                "documents": [{ "path": "/code/main.rs", "cursor": 12, "scroll": 3, "ranges": [[12, 8]], "primary": 0, "horizontal_offset": 1, "vertical_offset": 2 }],
                "active_document": 0,
                "buffer_order": [{ "kind": "document", "index": 0 }],
                "terminals": [],
                "layout": null,
            }],
        });
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        let store = SessionStore::read(&path).unwrap();
        let migrated = store.workspaces(&project).first().expect("migrated workspace").clone();
        assert_eq!(migrated.documents, vec![DocumentSnapshot { path: PathBuf::from("/code/main.rs"), cursor: 12, scroll: 3, ranges: vec![(12, 8)], primary: 0, horizontal_offset: 1, vertical_offset: 2 }]);
        assert_eq!(migrated.active_document, Some(0));
        assert_eq!(migrated.name, None);
        // The migrated workspace becomes the default so reopening restores it.
        assert_eq!(store.default_workspace(&project).unwrap().workspace, migrated.workspace);
        // Re-saving persists the current version without further loss.
        store.save(&path).unwrap();
        let restored = SessionStore::read(&path).unwrap();
        assert_eq!(restored.workspaces(&project).first(), Some(&migrated));
    }

    #[test]
    fn migration_is_persisted_atomically() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        write_legacy_store(&path);
        // Reading migrates and writes the version 2 store back to disk.
        let store = SessionStore::read(&path).unwrap();
        let bytes = fs::read(&path).unwrap();
        let header: serde_json::Value = serde_json::from_slice(&bytes).unwrap();
        assert_eq!(header["version"], 2, "the migrated store must be persisted");
        assert_eq!(header["sessions"].as_array().unwrap().len(), 1);
        // A second read sees the persisted version 2 data, unchanged.
        let restored = SessionStore::read(&path).unwrap();
        assert_eq!(restored.sessions, store.sessions);
    }

    #[test]
    fn failed_migration_persistence_reports_error_and_preserves_original() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        write_legacy_store(&path);
        let original = fs::read(&path).unwrap();
        // Make the directory read-only so the migrated store cannot be written.
        let permissions = fs::metadata(directory.path()).unwrap().permissions();
        let mut readonly = permissions.clone();
        readonly.set_readonly(true);
        fs::set_permissions(directory.path(), readonly).unwrap();
        let result = SessionStore::read(&path);
        // Restore the original permissions so cleanup can remove the directory.
        fs::set_permissions(directory.path(), permissions).unwrap();
        if let Ok(store) = result {
            // The environment ignored the read-only bit (e.g. running as root),
            // so the migration was persisted and may be handed out safely.
            let header: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
            assert_eq!(header["version"], 2);
            let project = ProjectIdentity::Local { root: PathBuf::from("/code") };
            assert!(!store.workspaces(&project).is_empty());
            return;
        }
        // A failed write must not hand out identities that were never persisted:
        // the read fails and the original version 1 store is preserved for a retry.
        let error = result.unwrap_err();
        assert!(format!("{error:#}").contains("migration"), "error must explain the migration failure: {error:#}");
        assert_eq!(fs::read(&path).unwrap(), original, "the original store must stay intact");
        let header: serde_json::Value = serde_json::from_slice(&fs::read(&path).unwrap()).unwrap();
        assert_eq!(header["version"], 1);
    }

    fn write_legacy_store(path: &Path) {
        let legacy = serde_json::json!({
            "version": 1,
            "sessions": [{
                "project": { "kind": "local", "root": "/code" },
                "documents": [{ "path": "/code/main.rs", "cursor": 0, "scroll": 0, "ranges": [], "primary": 0, "horizontal_offset": 0, "vertical_offset": 0 }],
                "active_document": null,
                "buffer_order": [],
                "terminals": [],
                "layout": null,
            }],
        });
        fs::write(path, serde_json::to_vec(&legacy).unwrap()).unwrap();
    }

    #[test]
    fn legacy_migration_is_stable_across_repeated_reads() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sessions.json");
        let project = ProjectIdentity::Local { root: PathBuf::from("/code") };
        let legacy = serde_json::json!({
            "version": 1,
            "sessions": [{
                "project": { "kind": "local", "root": "/code" },
                "documents": [{ "path": "/code/main.rs", "cursor": 0, "scroll": 0, "ranges": [], "primary": 0, "horizontal_offset": 0, "vertical_offset": 0 }],
                "active_document": null,
                "buffer_order": [],
                "terminals": [],
                "layout": null,
            }],
        });
        fs::write(&path, serde_json::to_vec(&legacy).unwrap()).unwrap();
        // Reading an unmigrated store repeatedly must return the same identity.
        let first = SessionStore::read(&path).unwrap();
        let second = SessionStore::read(&path).unwrap();
        let first_id = first.workspaces(&project).first().unwrap().workspace.clone();
        let second_id = second.workspaces(&project).first().unwrap().workspace.clone();
        assert_eq!(first_id, second_id, "migrated identity must be stable across reads");
        assert_eq!(first_id.as_str(), second_id.as_str());
    }
}
