#[cfg(feature = "integration")]
mod test {
    mod helpers;

    use helix_core::{syntax::config::AutoPairConfig, Selection};
    use helix_term::config::Config;

    use indoc::indoc;

    use self::helpers::*;

    #[tokio::test(flavor = "multi_thread")]
    async fn hello_world() -> anyhow::Result<()> {
        test(("#[\n|]#", "ihello world<esc>", "hello world#[|\n]#")).await?;
        Ok(())
    }

    mod auto_pairs;
    mod command_line;
    mod commands;
    mod movement;
    mod splits;

    #[tokio::test(flavor = "multi_thread")]
    async fn project_session_nested_round_trip() -> anyhow::Result<()> {
        use helix_term::projects::sessions::{capture, restore, ProjectIdentity, WorkspaceId, PaneLayout};
        use helix_view::{editor::Action, view::ViewPosition};
        use helix_core::{Range, Transaction};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let a = root.join("a.txt");
        let b = root.join("b.txt");
        std::fs::write(&a, "abcdefghijklmnopqrstuvwxyz\n".repeat(80))?;
        std::fs::write(&b, "abcdefghijklmnopqrstuvwxyz\n".repeat(80))?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let mut app = AppBuilder::new().with_file(&a, None).build()?;
        let first = app.editor.tree.focus;
        let a_id = app.editor.tree.get(first).doc;
        app.editor.open(&b, Action::VerticalSplit)?;
        let second = app.editor.tree.focus;
        app.editor.switch(a_id, Action::HorizontalSplit);
        let third = app.editor.tree.focus;
        app.editor.focus(second);
        for (index, view) in [first, second, third].into_iter().enumerate() {
            let id = app.editor.tree.get(view).doc;
            let doc = app.editor.document_mut(id).unwrap();
            let start = index * 5;
            doc.set_selection(view, Selection::new(
                [Range::new(start + 3, start + 1), Range::new(start + 8, start + 9)].into_iter().collect(), 1));
            doc.set_view_offset(view, ViewPosition { anchor: index * 27, horizontal_offset: index, vertical_offset: 0 });
        }
        let saved = capture(&app.editor, identity.clone(), WorkspaceId::new(), &root)?;
        assert!(matches!(&saved.layout, Some(PaneLayout::Group { horizontal: false, children }) if children.len() == 2 && matches!(&children[1], PaneLayout::Group { horizontal: true, children } if children.len() == 2)));
        let mut target = AppBuilder::new().with_file(&a, None).build()?;
        let view = target.editor.tree.focus;
        let id = target.editor.tree.get(view).doc;
        let doc = target.editor.document_mut(id).unwrap();
        let change = Transaction::change(doc.text(), [(0, 0, Some("unsaved ".into()))].into_iter());
        doc.apply(&change, view);
        let modified_text = doc.text().to_string();

        let mut invalid = saved.clone();
        invalid.layout = Some(PaneLayout::Group { horizontal: true, children: vec![] });
        assert!(restore(&mut target.editor, &invalid, &root).is_err());
        assert_eq!(target.editor.tree.views().count(), 1);
        assert_eq!(target.editor.document(id).unwrap().text().to_string(), modified_text);
        std::fs::remove_file(&b)?;
        assert!(restore(&mut target.editor, &saved, &root).is_err());
        assert_eq!(target.editor.tree.views().count(), 1);
        std::fs::write(&b, "abcdefghijklmnopqrstuvwxyz\n".repeat(80))?;

        restore(&mut target.editor, &saved, &root)?;
        assert_eq!(target.editor.tree.views().count(), 3);
        assert_eq!(target.editor.document(id).unwrap().text().to_string(), modified_text);
        assert!(target.editor.document(id).unwrap().is_modified());
        let restored = capture(&target.editor, identity, WorkspaceId::new(), &root)?;
        assert_eq!(restored.layout, saved.layout);
        Ok(())
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn project_workspace_transition() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{capture, ProjectIdentity, SessionStore, WorkspaceId}, workspace::{inventory, transition, BufferKind, WorkspaceSave}};
        use helix_view::editor::Action;
        use helix_core::Transaction;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let a = root.join("a");
        let b = root.join("b");
        std::fs::create_dir(&a)?;
        std::fs::create_dir(&b)?;
        let file_a = a.join("a.txt");
        let file_b = b.join("b.txt");
        std::fs::write(&file_a, "first\n")?;
        std::fs::write(&file_b, "second\n")?;
        let identity_a = ProjectIdentity::Local { root: a.clone() };
        let identity_b = ProjectIdentity::Local { root: b.clone() };
        let store = root.join("sessions.json");
        let mut app = AppBuilder::new().with_file(&file_a, None).build()?;
        let id_a = app.editor.tree.get(app.editor.tree.focus).doc;
        let id_b = app.editor.open(&file_b, Action::VerticalSplit)?;
        let workspace_a = WorkspaceId::new();
        let incoming = capture(&app.editor, identity_b, WorkspaceId::new(), &b)?;
        let buffers = inventory(&app.editor, Some(&a));
        assert!(buffers.iter().any(|buffer| buffer.id == id_a && buffer.kind == BufferKind::ProjectFile));
        assert!(buffers.iter().any(|buffer| buffer.id == id_b && buffer.kind == BufferKind::ExternalFile));
        app.editor.terminal_documents.insert(id_b);
        assert!(inventory(&app.editor, Some(&a)).iter().any(|buffer| buffer.id == id_b && buffer.kind == BufferKind::Terminal));
        assert!(transition(&mut app.editor, Some((&identity_a, &workspace_a, &a)), WorkspaceSave::Update, Some((&incoming, &b)), &store).is_err());
        assert!(!store.exists());
        app.editor.terminal_documents.remove(&id_b);
        let mut invalid = incoming.clone();
        invalid.documents[0].path = b.join("missing.txt");
        assert!(transition(&mut app.editor, Some((&identity_a, &workspace_a, &a)), WorkspaceSave::Update, Some((&invalid, &b)), &store).is_err());
        assert_eq!(app.editor.tree.views().count(), 2);
        assert!(!store.exists());
        transition(&mut app.editor, Some((&identity_a, &workspace_a, &a)), WorkspaceSave::Update, Some((&incoming, &b)), &store)?;
        assert!(app.editor.document_by_path(&file_a).is_none());
        assert!(app.editor.document_by_path(&file_b).is_some());
        assert_eq!(app.editor.tree.views().count(), 1);
        assert!(SessionStore::read(&store)?.get_workspace(&identity_a, &workspace_a).is_some());
        let view = app.editor.tree.focus;
        let id = app.editor.tree.get(view).doc;
        let doc = app.editor.document_mut(id).unwrap();
        let change = Transaction::change(doc.text(), [(0, 0, Some("unsaved ".into()))].into_iter());
        doc.apply(&change, view);
        assert!(transition(&mut app.editor, None, WorkspaceSave::Skip, None, &store).is_err());
        assert!(app.editor.document(id).unwrap().is_modified());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn multiple_workspaces_transition_and_restore() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{capture, ProjectIdentity, SessionStore, WorkspaceId}, workspace::{transition, WorkspaceSave}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let file = root.join("main.txt");
        std::fs::write(&file, "alpha\nbeta\n")?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let workspace = WorkspaceId::new();
        // First workspace: open a file and save it under a stable identity.
        let mut app = AppBuilder::new().with_file(&file, None).build()?;
        let saved = capture(&app.editor, identity.clone(), workspace.clone(), &root)?;
        let mut store = SessionStore::read(&store_path)?;
        store.insert(saved);
        store.save(&store_path)?;
        // Second workspace of the same project: transition between them without switching projects.
        let other = WorkspaceId::new();
        let incoming = capture(&app.editor, identity.clone(), other.clone(), &root)?;
        transition(&mut app.editor, Some((&identity, &workspace, &root)), WorkspaceSave::Update, Some((&incoming, &root)), &store_path)?;
        assert!(app.editor.document_by_path(&file).is_some());
        let mut store = SessionStore::read(&store_path)?;
        assert_eq!(store.workspaces(&identity).len(), 1);
        assert!(store.get_workspace(&identity, &workspace).is_some());
        // Updating keeps the workspace identity; the saved snapshot reflects the live layout.
        let updated = capture(&app.editor, identity.clone(), workspace.clone(), &root)?;
        transition(&mut app.editor, Some((&identity, &workspace, &root)), WorkspaceSave::Update, None, &store_path)?;
        let store = SessionStore::read(&store_path)?;
        assert_eq!(store.get_workspace(&identity, &workspace).unwrap().layout_state(), updated.layout_state());
        // A new workspace gets a fresh identity and can coexist with the first.
        let fresh = WorkspaceId::new();
        let snapshot = capture(&app.editor, identity.clone(), fresh.clone(), &root)?;
        let mut store = SessionStore::read(&store_path)?;
        store.insert(snapshot);
        store.save(&store_path)?;
        let mut store = SessionStore::read(&store_path)?;
        assert_eq!(store.workspaces(&identity).len(), 2);
        assert!(store.default_workspace(&identity).is_none());
        store.set_default(&identity, Some(&fresh))?;
        store.save(&store_path)?;
        let store = SessionStore::read(&store_path)?;
        assert_eq!(store.default_workspace(&identity).unwrap().workspace, fresh);
        Ok(())
    }

    /// Spawn a live PTY terminal owned by `owner`, register it with the editor,
    /// and push it onto `compositor`. Returns the backing document id.
    fn spawn_owned_terminal(
        editor: &mut helix_view::Editor,
        compositor: &mut helix_term::compositor::Compositor,
        owner: Option<helix_term::projects::sessions::WorkspaceRef>,
        directory: &std::path::Path,
    ) -> anyhow::Result<helix_view::DocumentId> {
        let terminal = helix_term::terminal::runtime::RunningTerminal::spawn(
            "sh", &["-c", "read primer_hold"], directory, 80, 24, 100,
        )?;
        let id = editor.new_file(helix_view::editor::Action::Load);
        editor.terminal_documents.insert(id);
        editor.terminal_names.insert(id, "shell".to_owned());
        compositor.push(Box::new(
            helix_term::ui::terminal::TerminalView::new(terminal, id).with_workspace(owner, directory.to_path_buf()),
        ));
        Ok(id)
    }

    /// Session identity of a live terminal's backing document. Identity survives
    /// reattachment, unlike document ids, so it pins the same PTY process.
    fn terminal_identity(compositor: &mut helix_term::compositor::Compositor, id: helix_view::DocumentId) -> String {
        compositor.find_terminal_document(id).expect("terminal layer present").session_identity().to_owned()
    }

    /// (session identity, owner, document id, live) for every terminal known to
    /// the editor and compositor, whether live or parked.
    fn terminal_states(editor: &helix_view::Editor, compositor: &mut helix_term::compositor::Compositor)
        -> Vec<(String, Option<helix_term::projects::sessions::WorkspaceRef>, helix_view::DocumentId, bool)> {
        let mut states: Vec<_> = editor.terminal_documents.iter().copied().filter_map(|id| {
            let terminal = compositor.find_terminal_document(id)?;
            Some((terminal.session_identity().to_owned(), terminal.workspace_owner().cloned(), id, true))
        }).collect();
        states.extend(compositor.parked_terminal_states().into_iter()
            .map(|(id, identity, owner)| (identity, owner, id, false)));
        states
    }

    /// Assert that exactly one terminal with `identity` exists, that it belongs
    /// to `owner`, and that it is live or parked as expected. A live terminal
    /// must still be running: the same process, never a replacement shell.
    fn assert_terminal(editor: &helix_view::Editor, compositor: &mut helix_term::compositor::Compositor,
        identity: &str, owner: &helix_term::projects::sessions::WorkspaceRef, live: bool) {
        let states = terminal_states(editor, compositor);
        let matches: Vec<_> = states.iter().filter(|(id, _, _, _)| id == identity).collect();
        assert_eq!(matches.len(), 1, "terminal {identity} must exist exactly once");
        let (_, actual_owner, doc_id, actual_live) = matches[0];
        assert_eq!(actual_owner.as_ref(), Some(owner), "terminal {identity} must keep its original owner");
        assert_eq!(*actual_live, live, "terminal {identity} must be {}", if live { "live" } else { "parked" });
        if live {
            let terminal = compositor.find_terminal_document(*doc_id).expect("live terminal layer");
            assert!(matches!(terminal.terminal_mut().try_wait(), Ok(None)), "terminal {identity} must still be running");
        } else {
            assert!(!editor.terminal_documents.contains(doc_id), "parked terminal must not be a live buffer");
        }
    }

    /// Switch workspaces through the production orchestration (guards, terminal
    /// parking/restoration and `apply_transition_outcome`), deriving the request
    /// from the editor state exactly as the commands do.
    fn orchestration_switch(
        editor: &mut helix_view::Editor,
        compositor: &mut helix_term::compositor::Compositor,
        store_path: &std::path::Path,
        incoming: Option<(helix_term::projects::sessions::WorkspaceSnapshot, std::path::PathBuf)>,
        target: Option<helix_term::projects::sessions::WorkspaceRef>,
        outcome: helix_term::commands::TransitionOutcome,
    ) {
        let outgoing = editor.active_project_root.as_ref()
            .zip(editor.active_workspace.as_deref())
            .and_then(|(root, workspace)| helix_term::projects::sessions::WorkspaceId::parse(workspace).ok()
                .map(|workspace| (helix_term::projects::sessions::ProjectIdentity::Local { root: root.clone() }, workspace, root.clone())));
        let request = helix_term::commands::TransitionRequest {
            store_path: store_path.to_path_buf(),
            outgoing_root: editor.active_project_root.clone(),
            outgoing,
            incoming,
            target,
            outcome,
        };
        helix_term::commands::run_workspace_transition(editor, compositor, request,
            helix_term::projects::workspace::WorkspaceSave::Skip);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn save_as_new_with_live_terminals() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::{capture_live, transition_with_terminals, WorkspaceSave}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        let owner = Some(WorkspaceRef::new(identity.clone(), workspace.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner.clone(), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        // The outgoing workspace is already saved: Save As New must preserve it
        // and its terminal ownership.
        let mut saved = capture_live(&app.editor, &mut compositor, &identity, &workspace, &root)?;
        saved.name = Some("original".to_owned());
        saved.is_default = true;
        let mut store = SessionStore::read(&store_path)?;
        store.insert(saved);
        store.save(&store_path)?;
        let fresh = WorkspaceId::new();
        transition_with_terminals(
            &mut app.editor, &mut compositor,
            Some((&identity, &workspace, &root)),
            WorkspaceSave::New(fresh.clone(), Some("copy".to_owned())),
            None, None, &store_path,
        )?;
        let store = SessionStore::read(&store_path)?;
        let saved = store.get_workspace(&identity, &fresh).expect("new workspace saved");
        assert_eq!(saved.name.as_deref(), Some("copy"));
        assert_eq!(saved.workspace, fresh);
        // The original workspace and its default designation are untouched.
        let original = store.get_workspace(&identity, &workspace).expect("original kept");
        assert_eq!(original.name.as_deref(), Some("original"));
        assert!(original.is_default);
        // The terminal was parked, not killed, and still belongs to the original.
        assert_terminal(&app.editor, &mut compositor, &identity_str, &owner.clone().unwrap(), false);
        let parked = compositor.parked_terminal_ids(owner.as_ref());
        assert!(parked.contains(&term_id), "terminal should remain parked under its original owner");
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn save_as_new_of_unnamed_workspace_associates_terminals() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::{transition_with_terminals, WorkspaceSave}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        // An unnamed, never-saved workspace is saved under a fresh identity as
        // it is left: its terminals must become accessible under that identity.
        let workspace = WorkspaceId::new();
        let owner = Some(WorkspaceRef::new(identity.clone(), workspace.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner.clone(), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        let fresh = WorkspaceId::new();
        transition_with_terminals(
            &mut app.editor, &mut compositor,
            Some((&identity, &workspace, &root)),
            WorkspaceSave::New(fresh.clone(), Some("named".to_owned())),
            None, None, &store_path,
        )?;
        let store = SessionStore::read(&store_path)?;
        assert!(store.get_workspace(&identity, &fresh).is_some(), "workspace saved under the new identity");
        assert!(store.get_workspace(&identity, &workspace).is_none(), "the lost identity is not saved");
        // The terminal follows the workspace to the identity it was saved under.
        let new_owner = WorkspaceRef::new(identity.clone(), fresh.clone());
        assert_terminal(&app.editor, &mut compositor, &identity_str, &new_owner, false);
        assert!(compositor.parked_terminal_ids(Some(&new_owner)).contains(&term_id));
        assert!(compositor.parked_terminal_ids(owner.as_ref()).is_empty(), "terminals must not stay on the lost identity");
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn discarding_unnamed_workspace_ends_its_terminals() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::{transition_with_terminals, WorkspaceSave}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        // Discarding a never-saved workspace ends its terminals: the identity is
        // gone, so parked sessions would be inaccessible. The caller confirms
        // through the leave dialogue before reaching this transition.
        let workspace = WorkspaceId::new();
        let owner = Some(WorkspaceRef::new(identity.clone(), workspace.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner, &root)?;
        transition_with_terminals(
            &mut app.editor, &mut compositor,
            Some((&identity, &workspace, &root)),
            WorkspaceSave::Skip, None, None, &store_path,
        )?;
        // The terminal was terminated, not parked under a lost identity.
        assert!(terminal_states(&app.editor, &mut compositor).is_empty(), "discarded workspace terminals must end");
        assert!(!compositor.has_live_terminals());
        assert!(!app.editor.terminal_documents.contains(&term_id), "terminal buffer must be closed");
        // Nothing was persisted for the discarded workspace.
        let store = SessionStore::read(&store_path)?;
        assert!(store.workspaces(&identity).is_empty());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn save_as_new_preserves_existing_workspace() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId}, workspace::capture_live};
        use helix_term::compositor::Compositor;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let file = root.join("main.txt");
        std::fs::write(&file, "alpha\n")?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let app = AppBuilder::new().with_file(&file, None).build()?;
        let mut compositor = Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        // Persist the active workspace as saved, with a name and default designation.
        let mut saved = capture_live(&app.editor, &mut compositor, &identity, &workspace, &root)?;
        saved.name = Some("original".to_owned());
        saved.is_default = true;
        let mut store = SessionStore::read(&store_path)?;
        store.insert(saved);
        store.save(&store_path)?;
        // Regression guard: inserting under the *active* identity overwrites the
        // saved workspace (the defect). Inserting under a fresh identity preserves it.
        let mut overwrite = capture_live(&app.editor, &mut compositor, &identity, &workspace, &root)?;
        overwrite.name = Some("clobbered".to_owned());
        let mut buggy = SessionStore::read(&store_path)?;
        buggy.insert(overwrite);
        assert_eq!(buggy.workspaces(&identity).len(), 1, "active identity would overwrite the saved workspace");
        assert_eq!(buggy.get_workspace(&identity, &workspace).unwrap().name.as_deref(), Some("clobbered"));

        // Save As New over the already-saved active workspace must not overwrite it.
        let fresh = WorkspaceId::new();
        let mut snapshot = capture_live(&app.editor, &mut compositor, &identity, &workspace, &root)?;
        snapshot.workspace = fresh.clone();
        snapshot.name = Some("copy".to_owned());
        store.insert(snapshot);
        store.save(&store_path)?;
        let store = SessionStore::read(&store_path)?;
        assert_eq!(store.workspaces(&identity).len(), 2, "existing workspace must be preserved");
        let original = store.get_workspace(&identity, &workspace).expect("original kept");
        assert_eq!(original.name.as_deref(), Some("original"));
        assert!(original.is_default, "default designation must survive Save As New");
        assert_eq!(store.default_workspace(&identity).unwrap().workspace, workspace);
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn terminal_isolation_between_workspaces() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::{capture_live, transition_with_terminals, WorkspaceSave}};
        use helix_term::compositor::Compositor;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace_a = WorkspaceId::new();
        let owner_a = Some(WorkspaceRef::new(identity.clone(), workspace_a.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner_a.clone(), &root)?;
        // Workspace A is saved, so leaving it parks its terminal under A.
        // Transitioning away with Skip must not claim that terminal for another
        // workspace. (An unsaved workspace's terminals end on discard; see
        // discarding_unnamed_workspace_ends_its_terminals.)
        let saved = capture_live(&app.editor, &mut compositor, &identity, &workspace_a, &root)?;
        let mut store = SessionStore::read(&store_path)?;
        store.insert(saved);
        store.save(&store_path)?;
        let workspace_b = WorkspaceId::new();
        let owner_b = Some(WorkspaceRef::new(identity.clone(), workspace_b.clone()));
        transition_with_terminals(
            &mut app.editor, &mut compositor,
            Some((&identity, &workspace_a, &root)),
            WorkspaceSave::Skip, None, None, &store_path,
        )?;
        let a_terminals = compositor.parked_terminal_ids(owner_a.as_ref());
        let b_terminals = compositor.parked_terminal_ids(owner_b.as_ref());
        assert!(a_terminals.contains(&term_id));
        assert!(!b_terminals.contains(&term_id), "B must not own A's terminal");
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    /// Production orchestration regression: three workspaces across two
    /// projects, each with a live terminal. Repeatedly switching between them
    /// must never change terminal ownership, session identity or process, and
    /// every terminal must stay reachable by returning to its workspace.
    #[tokio::test(flavor = "multi_thread")]
    async fn terminal_ownership_survives_repeated_workspace_switching() -> anyhow::Result<()> {
        use helix_term::commands::TransitionOutcome;
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::capture_live};
        use helix_term::compositor::Compositor;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        std::fs::create_dir(&dir_a)?;
        std::fs::create_dir(&dir_b)?;
        let identity_a = ProjectIdentity::Local { root: dir_a.clone() };
        let identity_b = ProjectIdentity::Local { root: dir_b.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));

        // Project A, workspace A1, terminal T1. Save A1 with T1's snapshot.
        let a1 = WorkspaceId::new();
        app.editor.active_project_root = Some(dir_a.clone());
        app.editor.active_project_name = Some("A".to_owned());
        app.editor.active_workspace = Some(a1.to_string());
        let owner_a1 = WorkspaceRef::new(identity_a.clone(), a1.clone());
        let t1 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_a1.clone()), &dir_a)?;
        let t1_identity = terminal_identity(&mut compositor, t1);
        let mut snapshot = capture_live(&app.editor, &mut compositor, &identity_a, &a1, &dir_a)?;
        snapshot.layout = None;
        snapshot.name = Some("A1".to_owned());
        let mut store = SessionStore::read(&store_path)?;
        store.insert(snapshot);
        store.save(&store_path)?;
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, true);

        // A1 -> A2 within project A: T1 parks under A1. Spawn T2 and save A2.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path, None, None,
            TransitionOutcome::SwitchWorkspace);
        helpers::assert_status_not_error(&app.editor);
        let a2 = WorkspaceId::parse(app.editor.active_workspace.as_deref().expect("workspace identity")).unwrap();
        let owner_a2 = WorkspaceRef::new(identity_a.clone(), a2.clone());
        let t2 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_a2.clone()), &dir_a)?;
        let t2_identity = terminal_identity(&mut compositor, t2);
        let mut snapshot = capture_live(&app.editor, &mut compositor, &identity_a, &a2, &dir_a)?;
        snapshot.layout = None;
        snapshot.name = Some("A2".to_owned());
        let mut store = SessionStore::read(&store_path)?;
        store.insert(snapshot);
        store.save(&store_path)?;
        app.editor.active_workspace_name = Some("A2".to_owned());
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, false);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, true);

        // A2 -> B1 across projects: T2 parks under A2. Spawn T3 and save B1.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path, None, None,
            TransitionOutcome::ActivateProject { root: dir_b.clone(), name: "B".to_owned() });
        helpers::assert_status_not_error(&app.editor);
        assert_eq!(app.editor.active_project_root.as_deref(), Some(dir_b.as_path()));
        let b1 = WorkspaceId::parse(app.editor.active_workspace.as_deref().expect("workspace identity")).unwrap();
        let owner_b1 = WorkspaceRef::new(identity_b.clone(), b1.clone());
        let t3 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_b1.clone()), &dir_b)?;
        let t3_identity = terminal_identity(&mut compositor, t3);
        let mut snapshot = capture_live(&app.editor, &mut compositor, &identity_b, &b1, &dir_b)?;
        snapshot.layout = None;
        snapshot.name = Some("B1".to_owned());
        let mut store = SessionStore::read(&store_path)?;
        store.insert(snapshot);
        store.save(&store_path)?;
        app.editor.active_workspace_name = Some("B1".to_owned());
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, false);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, false);
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b1, true);

        // Saved snapshots used for the switching rounds.
        let saved_a1 = { SessionStore::read(&store_path)?.get_workspace(&identity_a, &a1).cloned().expect("A1 saved") };
        let saved_a2 = { SessionStore::read(&store_path)?.get_workspace(&identity_a, &a2).cloned().expect("A2 saved") };
        let saved_b1 = { SessionStore::read(&store_path)?.get_workspace(&identity_b, &b1).cloned().expect("B1 saved") };

        // Round 1: B1 -> A2 (project switch). T2 reattaches; T1 and T3 park.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path,
            Some((saved_a2.clone(), dir_a.clone())), Some(owner_a2.clone()),
            TransitionOutcome::ActivateProject { root: dir_a.clone(), name: "A".to_owned() });
        helpers::assert_status_not_error(&app.editor);
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, false);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, true);
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b1, false);

        // Round 2: A2 -> A1 (same project). T1 reattaches; T2 parks.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path,
            Some((saved_a1.clone(), dir_a.clone())), Some(owner_a1.clone()),
            TransitionOutcome::SwitchWorkspace);
        helpers::assert_status_not_error(&app.editor);
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, true);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, false);
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b1, false);

        // Round 3: A1 -> B1 (project switch). T3 reattaches; T1 and T2 park.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path,
            Some((saved_b1.clone(), dir_b.clone())), Some(owner_b1.clone()),
            TransitionOutcome::ActivateProject { root: dir_b.clone(), name: "B".to_owned() });
        helpers::assert_status_not_error(&app.editor);
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, false);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, false);
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b1, true);

        // Round 4: repeat B1 -> A1 to confirm stability over repeated switches.
        orchestration_switch(&mut app.editor, &mut compositor, &store_path,
            Some((saved_a1.clone(), dir_a.clone())), Some(owner_a1.clone()),
            TransitionOutcome::ActivateProject { root: dir_a.clone(), name: "A".to_owned() });
        helpers::assert_status_not_error(&app.editor);
        assert_terminal(&app.editor, &mut compositor, &t1_identity, &owner_a1, true);
        assert_terminal(&app.editor, &mut compositor, &t2_identity, &owner_a2, false);
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b1, false);

        // Exactly three terminal sessions exist in total, each once.
        assert_eq!(terminal_states(&app.editor, &mut compositor).len(), 3);
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    /// Drive a WorkspaceDialog with key events and capture the leave decision it
    /// confirms with, or `None` when it is cancelled without confirming.
    fn drive_workspace_dialog(
        app: &mut helix_term::application::Application,
        keys: &[helix_view::input::KeyEvent],
    ) -> anyhow::Result<Option<helix_term::ui::workspace_dialog::LeaveDecision>> {
        use helix_term::compositor::{Component, Context};
        use helix_term::ui::workspace_dialog::WorkspaceDialog;
        let mut jobs = helix_term::job::Jobs::new();
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let decision = std::rc::Rc::new(std::cell::RefCell::new(None));
        let captured = decision.clone();
        let mut dialog = Box::new(WorkspaceDialog::new(
            "Test", "Confirm", Some(("workspace".to_owned(), true)), 0, None,
            move |_editor, _compositor, choice| *captured.borrow_mut() = choice,
        ));
        for key in keys {
            let event = helix_term::compositor::Event::Key(*key);
            let mut cx = Context { editor: &mut app.editor, scroll: None, jobs: &mut jobs };
            if let helix_term::compositor::EventResult::Consumed(Some(callback)) = dialog.handle_event(&event, &mut cx) {
                let mut cx = Context { editor: &mut app.editor, scroll: None, jobs: &mut jobs };
                callback(&mut compositor, &mut cx);
            }
        }
        // Dropping the dialog releases the closure that holds the shared capture.
        drop(dialog);
        Ok(std::rc::Rc::try_unwrap(decision).ok().map(std::cell::RefCell::into_inner).unwrap_or(None))
    }

    fn key(code: helix_view::keyboard::KeyCode) -> helix_view::input::KeyEvent {
        helix_view::input::KeyEvent { code, modifiers: helix_view::keyboard::KeyModifiers::empty() }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn workspace_dialog_selection_survives_focus_move() -> anyhow::Result<()> {
        use helix_term::ui::workspace_dialog::LeaveDecision;
        use helix_view::keyboard::KeyCode;
        let mut app = AppBuilder::new().build()?;
        // Select "Save as new workspace" (option 1), then tab to the action button
        // and confirm. The selected decision must survive the focus move.
        let decision = drive_workspace_dialog(&mut app, &[
            key(KeyCode::Char(' ')), // select option 1 (Save as new)
            key(KeyCode::Tab),        // focus to option 2
            key(KeyCode::Tab),        // focus to the action button
            key(KeyCode::Enter),      // confirm
        ])?;
        assert_eq!(decision, Some(LeaveDecision::SaveAsNew), "selected decision must survive focus move");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn workspace_dialog_cancel_on_cancel_row() -> anyhow::Result<()> {
        use helix_view::keyboard::KeyCode;
        let mut app = AppBuilder::new().build()?;
        // Tab to the action button, then to Cancel, and press Enter. Enter on
        // Cancel must cancel without confirming a decision.
        let decision = drive_workspace_dialog(&mut app, &[
            key(KeyCode::Tab), // option 1
            key(KeyCode::Tab), // option 2
            key(KeyCode::Tab), // action button
            key(KeyCode::Tab), // Cancel
            key(KeyCode::Enter),
        ])?;
        assert_eq!(decision, None, "Enter on Cancel must not confirm a decision");
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn first_save_associates_unnamed_workspace_and_its_terminals() -> anyhow::Result<()> {
        use helix_term::commands::save_active_workspace;
        use helix_term::projects::sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        let owner = WorkspaceRef::new(identity.clone(), workspace.clone());
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner.clone()), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        app.editor.active_project_root = Some(root.clone());
        app.editor.active_workspace = Some(workspace.to_string());
        // First save: the unnamed workspace is stored under its live identity.
        save_active_workspace(&mut app.editor, &mut compositor, "main", &store_path)?;
        let store = SessionStore::read(&store_path)?;
        let saved = store.get_workspace(&identity, &workspace).expect("first save persists the live identity");
        assert_eq!(saved.name.as_deref(), Some("main"));
        // It becomes the active saved workspace, so later changes offer Update
        // instead of asking for a name again.
        assert_eq!(app.editor.active_workspace_name.as_deref(), Some("main"));
        // The live terminal stays associated with the saved workspace.
        assert_terminal(&app.editor, &mut compositor, &identity_str, &owner, true);
        // Saving again copies under a fresh identity and preserves the first.
        save_active_workspace(&mut app.editor, &mut compositor, "copy", &store_path)?;
        let store = SessionStore::read(&store_path)?;
        assert_eq!(store.workspaces(&identity).len(), 2);
        let original = store.get_workspace(&identity, &workspace).expect("original kept");
        assert_eq!(original.name.as_deref(), Some("main"));
        let copy = store.workspaces(&identity).into_iter()
            .find(|workspace| workspace.name.as_deref() == Some("copy")).expect("copy saved");
        assert_ne!(copy.workspace, workspace);
        // The active workspace did not change to the copy.
        assert_eq!(app.editor.active_workspace_name.as_deref(), Some("main"));
        assert_terminal(&app.editor, &mut compositor, &identity_str, &owner, true);
        let _ = term_id;
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn delete_workspace_with_parked_terminals_ends_them() -> anyhow::Result<()> {
        use helix_term::commands::delete_saved_workspace;
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::capture_live};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        let owner = WorkspaceRef::new(identity.clone(), workspace.clone());
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner.clone()), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        // Save the workspace, then leave it so its terminal parks under it.
        let mut saved = capture_live(&app.editor, &mut compositor, &identity, &workspace, &root)?;
        saved.name = Some("parked".to_owned());
        let mut store = SessionStore::read(&store_path)?;
        store.insert(saved);
        store.save(&store_path)?;
        assert!(compositor.park_terminal(term_id, "shell".to_owned()));
        assert!(app.editor.close_document(term_id, false).is_ok(), "terminal buffer must close");
        assert!(compositor.parked_terminal_states().iter()
            .any(|(id, identity, parked_owner)| *id == term_id && *identity == identity_str && parked_owner.as_ref() == Some(&owner)));
        // Deleting the workspace ends its parked terminals (after confirmation).
        let (terminated, failures) = delete_saved_workspace(&mut app.editor, &mut compositor, &store_path, &identity, &workspace)?;
        assert_eq!(terminated, 1);
        assert!(failures.is_empty(), "no termination failure is expected: {failures:?}");
        assert!(terminal_states(&app.editor, &mut compositor).is_empty(), "parked terminals must end with the workspace");
        assert!(!compositor.has_live_terminals());
        let store = SessionStore::read(&store_path)?;
        assert!(store.get_workspace(&identity, &workspace).is_none());
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    /// Forgetting a project ends every terminal session it owns, live and
    /// parked, which the confirmation must disclose, and keeps every other
    /// project's sessions untouched.
    #[tokio::test(flavor = "multi_thread")]
    async fn forget_project_ends_disclosed_terminals_and_keeps_others() -> anyhow::Result<()> {
        use helix_term::commands::end_project_terminals;
        use helix_term::projects::sessions::{ProjectIdentity, WorkspaceId, WorkspaceRef};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let dir_a = root.join("a");
        let dir_b = root.join("b");
        std::fs::create_dir(&dir_a)?;
        std::fs::create_dir(&dir_b)?;
        let identity_a = ProjectIdentity::Local { root: dir_a.clone() };
        let identity_b = ProjectIdentity::Local { root: dir_b.clone() };
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        // Project A holds one live and one parked terminal; project B the same.
        let owner_a = WorkspaceRef::new(identity_a.clone(), WorkspaceId::new());
        let owner_b = WorkspaceRef::new(identity_b.clone(), WorkspaceId::new());
        let t1 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_a.clone()), &dir_a)?;
        let t1_identity = terminal_identity(&mut compositor, t1);
        let t2 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_a.clone()), &dir_a)?;
        let t2_identity = terminal_identity(&mut compositor, t2);
        let t3 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_b.clone()), &dir_b)?;
        let t3_identity = terminal_identity(&mut compositor, t3);
        let t4 = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner_b.clone()), &dir_b)?;
        let t4_identity = terminal_identity(&mut compositor, t4);
        assert!(compositor.park_terminal(t2, "shell".to_owned()));
        assert!(app.editor.close_document(t2, false).is_ok(), "terminal buffer must close");
        assert!(compositor.park_terminal(t4, "shell".to_owned()));
        assert!(app.editor.close_document(t4, false).is_ok(), "terminal buffer must close");
        // The confirmation discloses every session that forgetting will end,
        // live and parked, for the project being forgotten.
        let disclosed_a = compositor.live_terminal_count_of_project(&identity_a) + compositor.parked_terminal_count_of_project(&identity_a);
        let disclosed_b = compositor.live_terminal_count_of_project(&identity_b) + compositor.parked_terminal_count_of_project(&identity_b);
        assert_eq!(disclosed_a, 2, "live and parked sessions of the project must both be disclosed");
        assert_eq!(disclosed_b, 2);
        // Ending the project's terminals ends exactly its disclosed sessions.
        let (ended, failures) = end_project_terminals(&mut app.editor, &mut compositor, &identity_a);
        assert_eq!(ended, disclosed_a, "every disclosed session must actually end");
        assert!(failures.is_empty(), "no termination failure is expected: {failures:?}");
        let states = terminal_states(&app.editor, &mut compositor);
        let remaining: Vec<&String> = states.iter()
            .filter(|(id, _, _, _)| id == &t1_identity || id == &t2_identity).map(|(id, _, _, _)| id).collect();
        assert!(remaining.is_empty(), "the forgotten project's sessions must all end");
        assert_eq!(compositor.live_terminal_count_of_project(&identity_a) + compositor.parked_terminal_count_of_project(&identity_a), 0);
        // The other project's sessions are untouched; the live one still runs.
        assert_terminal(&app.editor, &mut compositor, &t3_identity, &owner_b, true);
        assert_terminal(&app.editor, &mut compositor, &t4_identity, &owner_b, false);
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    /// Termination counts must only claim sessions that actually ended: a
    /// session whose process already exited counts as terminated without
    /// error, and an unknown terminal is never reported as terminated.
    #[tokio::test(flavor = "multi_thread")]
    async fn discard_only_counts_sessions_it_terminated() -> anyhow::Result<()> {
        use helix_term::projects::sessions::{ProjectIdentity, WorkspaceId, WorkspaceRef};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let owner = WorkspaceRef::new(identity.clone(), WorkspaceId::new());
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        // An unassigned document id can never be a live terminal.
        let unknown = app.editor.next_document_id;
        let discarded = compositor.discard_live_terminal(unknown);
        assert!(matches!(discarded, Ok(false)), "an unknown terminal must not be reported as terminated: {discarded:?}");
        // A session whose process already exited is terminated without error.
        let exited = helix_term::terminal::runtime::RunningTerminal::spawn("sh", &["-c", "exit 0"], &root, 80, 24, 10)?;
        let id = app.editor.new_file(helix_view::editor::Action::Load);
        app.editor.terminal_documents.insert(id);
        compositor.push(Box::new(helix_term::ui::terminal::TerminalView::new(exited, id)
            .with_workspace(Some(owner), root.clone())));
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let terminal = compositor.find_terminal_document(id).expect("terminal layer present");
            if matches!(terminal.terminal_mut().try_wait(), Ok(Some(_))) { break; }
            assert!(std::time::Instant::now() < deadline, "the exited process was never reaped");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(compositor.park_terminal(id, "shell".to_owned()));
        assert!(app.editor.close_document(id, false).is_ok(), "terminal buffer must close");
        let (terminated, failures) = compositor.discard_parked_terminals_of_project(&identity);
        assert_eq!(terminated, 1, "an already-exited session counts as terminated");
        assert!(failures.is_empty(), "an already-exited session must not fail: {failures:?}");
        assert!(!compositor.has_live_terminals());
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn failed_transition_leaves_state_unchanged() -> anyhow::Result<()> {
        use helix_term::commands::TransitionOutcome;
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        let owner = WorkspaceRef::new(identity.clone(), workspace.clone());
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner.clone()), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        app.editor.active_project_root = Some(root.clone());
        app.editor.active_workspace = Some(workspace.to_string());
        // A modified document blocks the transition (unsaved-document protection).
        let file = root.join("main.txt");
        std::fs::write(&file, "alpha\n")?;
        let doc_id = app.editor.open(&file, helix_view::editor::Action::Load)?;
        let view = app.editor.tree.focus;
        let doc = app.editor.document_mut(doc_id).unwrap();
        let change = helix_core::Transaction::change(doc.text(), [(0, 0, Some("unsaved ".into()))].into_iter());
        doc.apply(&change, view);
        orchestration_switch(&mut app.editor, &mut compositor, &store_path, None, None,
            TransitionOutcome::SwitchWorkspace);
        // The transition failed and reported the unsaved-document error.
        let errored = matches!(app.editor.get_status(), Some((_, helix_core::diagnostic::Severity::Error)));
        assert!(errored, "transition must report the unsaved-document error");
        // Documents, terminals, workspace identity and persistence are unchanged.
        assert!(app.editor.document(doc_id).unwrap().is_modified());
        assert_terminal(&app.editor, &mut compositor, &identity_str, &owner, true);
        assert_eq!(app.editor.active_workspace.as_deref(), Some(workspace.as_str()));
        assert_eq!(app.editor.active_project_root.as_deref(), Some(root.as_path()));
        let store = SessionStore::read(&store_path)?;
        assert!(store.workspaces(&identity).is_empty());
        let _ = term_id;
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn cancelling_the_leave_dialog_runs_no_transition() -> anyhow::Result<()> {
        use helix_term::compositor::{Component, Context, Event};
        use helix_term::projects::sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef};
        use helix_term::ui::workspace_dialog::WorkspaceDialog;
        use helix_view::keyboard::KeyCode;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let mut jobs = helix_term::job::Jobs::new();
        let workspace = WorkspaceId::new();
        let owner = WorkspaceRef::new(identity.clone(), workspace.clone());
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, Some(owner.clone()), &root)?;
        let identity_str = terminal_identity(&mut compositor, term_id);
        app.editor.active_project_root = Some(root.clone());
        app.editor.active_workspace = Some(workspace.to_string());
        let confirmed = std::rc::Rc::new(std::cell::Cell::new(false));
        let flag = confirmed.clone();
        let mut dialog = Box::new(WorkspaceDialog::new(
            "Test", "Confirm", Some(("workspace".to_owned(), false)), 1, None,
            move |_editor, _compositor, _decision| flag.set(true),
        ));
        // Escape cancels the dialog without confirming anything.
        let event = Event::Key(key(KeyCode::Esc));
        let mut cx = Context { editor: &mut app.editor, scroll: None, jobs: &mut jobs };
        if let helix_term::compositor::EventResult::Consumed(Some(callback)) = dialog.handle_event(&event, &mut cx) {
            let mut cx = Context { editor: &mut app.editor, scroll: None, jobs: &mut jobs };
            callback(&mut compositor, &mut cx);
        }
        drop(dialog);
        assert!(!confirmed.get(), "cancelling must not confirm a transition");
        // Documents, terminals, workspace identity and persistence are unchanged.
        assert_terminal(&app.editor, &mut compositor, &identity_str, &owner, true);
        assert_eq!(app.editor.active_workspace.as_deref(), Some(workspace.as_str()));
        assert_eq!(app.editor.active_project_root.as_deref(), Some(root.as_path()));
        let store = SessionStore::read(&store_path)?;
        assert!(store.workspaces(&identity).is_empty());
        let _ = term_id;
        let _ = compositor.shutdown_terminals();
        Ok(())
    }

}
