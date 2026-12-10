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
        use helix_term::projects::sessions::{capture, restore, ProjectIdentity, PaneLayout};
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
        let saved = capture(&app.editor, identity.clone(), &root)?;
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
        let restored = capture(&target.editor, identity, &root)?;
        assert_eq!(restored.layout, saved.layout);
        Ok(())
    }
    #[tokio::test(flavor = "multi_thread")]
    async fn project_workspace_transition() -> anyhow::Result<()> {
        use helix_term::projects::{sessions::{capture, ProjectIdentity, SessionStore}, workspace::{inventory, transition, BufferKind}};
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
        let incoming = capture(&app.editor, identity_b, &b)?;
        let buffers = inventory(&app.editor, Some(&a));
        assert!(buffers.iter().any(|buffer| buffer.id == id_a && buffer.kind == BufferKind::ProjectFile));
        assert!(buffers.iter().any(|buffer| buffer.id == id_b && buffer.kind == BufferKind::ExternalFile));
        app.editor.terminal_documents.insert(id_b);
        assert!(inventory(&app.editor, Some(&a)).iter().any(|buffer| buffer.id == id_b && buffer.kind == BufferKind::Terminal));
        assert!(transition(&mut app.editor, Some((&identity_a, &a)), true, Some((&incoming, &b)), &store).is_err());
        assert!(!store.exists());
        app.editor.terminal_documents.remove(&id_b);
        let mut invalid = incoming.clone();
        invalid.documents[0].path = b.join("missing.txt");
        assert!(transition(&mut app.editor, Some((&identity_a, &a)), true, Some((&invalid, &b)), &store).is_err());
        assert_eq!(app.editor.tree.views().count(), 2);
        assert!(!store.exists());
        transition(&mut app.editor, Some((&identity_a, &a)), true, Some((&incoming, &b)), &store)?;
        assert!(app.editor.document_by_path(&file_a).is_none());
        assert!(app.editor.document_by_path(&file_b).is_some());
        assert_eq!(app.editor.tree.views().count(), 1);
        assert!(SessionStore::read(&store)?.get(&identity_a).is_some());
        let view = app.editor.tree.focus;
        let id = app.editor.tree.get(view).doc;
        let doc = app.editor.document_mut(id).unwrap();
        let change = Transaction::change(doc.text(), [(0, 0, Some("unsaved ".into()))].into_iter());
        doc.apply(&change, view);
        assert!(transition(&mut app.editor, None, false, None, &store).is_err());
        assert!(app.editor.document(id).unwrap().is_modified());
        Ok(())
    }

}
