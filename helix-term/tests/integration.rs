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

    #[tokio::test(flavor = "multi_thread")]
    async fn save_as_new_with_live_terminals() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, SessionStore, WorkspaceId, WorkspaceRef}, workspace::{transition_with_terminals, WorkspaceSave}};
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let store_path = root.join("sessions.json");
        let mut app = AppBuilder::new().build()?;
        let mut compositor = helix_term::compositor::Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace = WorkspaceId::new();
        let owner = Some(WorkspaceRef::new(identity.clone(), workspace.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner, &root)?;
        // Save As New must capture against the original workspace (live terminals
        // belong to it) and persist under the new identity.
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
        // The terminal was parked, not killed, and is still a live session.
        let parked = compositor.parked_terminal_ids(Some(&WorkspaceRef::new(identity.clone(), workspace.clone())));
        assert!(parked.contains(&term_id), "terminal should remain parked under its original owner");
        let _ = compositor.shutdown_terminals();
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
        use helix_term::projects::{sessions::{ProjectIdentity, WorkspaceId, WorkspaceRef}, workspace::{transition_with_terminals, WorkspaceSave}};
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
        // Transitioning away from workspace A with Skip must not claim its terminal
        // for another workspace.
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

    #[tokio::test(flavor = "multi_thread")]
    async fn parked_terminals_can_be_adopted_by_new_workspace() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{ProjectIdentity, WorkspaceId, WorkspaceRef}, workspace::WorkspaceSave};
        use helix_term::compositor::Compositor;
        let directory = tempfile::tempdir()?;
        let root = directory.path().canonicalize()?;
        let identity = ProjectIdentity::Local { root: root.clone() };
        let mut app = AppBuilder::new().build()?;
        let mut compositor = Compositor::new(helix_view::graphics::Rect::new(0, 0, 80, 24));
        let workspace_a = WorkspaceId::new();
        let owner_a = Some(WorkspaceRef::new(identity.clone(), workspace_a.clone()));
        let term_id = spawn_owned_terminal(&mut app.editor, &mut compositor, owner_a.clone(), &root)?;
        // Park the terminal, then adopt it into a new workspace so it is not orphaned.
        assert!(compositor.park_terminal(term_id, "shell".into()));
        let workspace_b = WorkspaceId::new();
        let owner_b = WorkspaceRef::new(identity.clone(), workspace_b.clone());
        compositor.adopt_parked_terminals(&owner_b);
        assert!(compositor.parked_terminal_ids(Some(&owner_b)).contains(&term_id),
            "adopted terminal must belong to the new workspace");
        assert!(compositor.parked_terminal_ids(owner_a.as_ref()).is_empty(),
            "adoption must move ownership off the abandoned workspace");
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
            "Test", "Confirm", Some(("workspace".to_owned(), true)), None,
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

}
