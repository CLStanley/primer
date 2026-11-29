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
}
