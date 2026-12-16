//! `Ctrl` 组合的归属、应用命令与未完成按键的配合、命令行的补全，以及保存与关闭的命令。

use super::*;

#[test]
fn write_and_quit_saves_before_closing_without_asking() {
    let (mut app, dir) = vim_app("vim-wq", "one\ntwo\n");
    let path = dir.join("vim.txt");
    keys(&mut app, "x");
    ex(&mut app, "wq");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "ne\ntwo\n");
    assert_eq!(app.editor.documents.len(), 0);
    assert!(!app.closing_pending());

    // 没有修改时 `:x` 只关闭。
    app.open_path(&path);
    app.focus = Focus::Editor;
    paint(&mut app);
    ex(&mut app, "x");
    assert_eq!(app.editor.documents.len(), 0);

    // 没有路径的文档：先选择保存的位置，选好之前不关闭，也不询问是否保存。
    app.new_file();
    app.focus = Focus::Editor;
    paint(&mut app);
    keys(&mut app, "inew<Esc>");
    ex(&mut app, "wq");
    assert_eq!(app.editor.documents.len(), 1);
    assert!(app.closing_pending() && !app.quit_pending());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn writing_to_a_path_leaves_the_document_where_it_is() {
    let (mut app, dir) = vim_app("vim-write-copy", "one\ntwo\n");
    let path = winc_editor::canonical_path(&dir.join("vim.txt"));
    let copy = dir.join("copy.txt");
    keys(&mut app, "x");
    ex(&mut app, "w copy.txt");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "ne\ntwo\n");
    assert_eq!(app.status.message.as_deref(), Some("已写出 copy.txt"));
    // 文档仍对应原来的路径，修改仍未保存。
    let doc = app.editor.active().unwrap();
    assert_eq!((doc.path.as_ref(), doc.is_dirty()), (Some(&path), true));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "one\ntwo\n");

    // 目标上已有文件时要加 `!`。
    keys(&mut app, "x");
    ex(&mut app, "w copy.txt");
    assert_eq!(
        app.status.message.as_deref(),
        Some("文件已存在，加 ! 可覆盖")
    );
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "ne\ntwo\n");
    ex(&mut app, "w! copy.txt");
    assert_eq!(std::fs::read_to_string(&copy).unwrap(), "e\ntwo\n");
    // 写到文档自己的路径就是保存。
    ex(&mut app, "w! vim.txt");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "e\ntwo\n");
    assert!(!app.editor.active().unwrap().is_dirty());

    // 没有路径的文档以给出的路径保存。
    app.new_file();
    app.focus = Focus::Editor;
    paint(&mut app);
    keys(&mut app, "inew<Esc>");
    ex(&mut app, "w named.txt");
    let named = winc_editor::canonical_path(&dir.join("named.txt"));
    let doc = app.editor.active().unwrap();
    assert_eq!((doc.path.as_ref(), doc.is_dirty()), (Some(&named), false));
    assert_eq!(std::fs::read_to_string(&named).unwrap(), "new");
    let _ = std::fs::remove_dir_all(&dir);
}

#[cfg(unix)]
#[test]
fn writing_a_copy_to_user_config_uses_private_permissions_and_requires_utf8() {
    use std::os::unix::fs::PermissionsExt;

    let content =
        r#"{"lsp":{"commands":{"rust":{"command":"fixture","env":{"DUMMY":"test-only"}}}}}"#;
    let (mut app, dir) = vim_app("vim-write-copy-config", content);
    let config = dir.join("config.json");
    app.store.config_path = Some(config.clone());
    std::fs::write(&config, "{}").unwrap();
    std::fs::set_permissions(&config, std::fs::Permissions::from_mode(0o644)).unwrap();
    assert!(
        app.editor
            .active_mut()
            .unwrap()
            .set_save_encoding(winc_editor::Encoding::Utf16Le)
    );
    ex(&mut app, "w! config.json");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), "{}");
    assert!(
        app.editor
            .active_mut()
            .unwrap()
            .set_save_encoding(winc_editor::Encoding::Utf8)
    );
    ex(&mut app, "w! config.json");
    assert_eq!(std::fs::read_to_string(&config).unwrap(), content);
    assert_eq!(
        std::fs::metadata(&config).unwrap().permissions().mode() & 0o777,
        0o600
    );
    std::fs::remove_dir_all(dir).unwrap();
}


#[test]
fn command_window_opens_edits_and_executes_without_dirty_prompt() {
    let (mut app, dir) = vim_app("vim-cmd-window", "alpha\nbeta\ngamma\n");
    ex(&mut app, "set number");
    keys(&mut app, "/");
    app.set_focus(Focus::Editor);
    app.vim_prompt_submit("beta");
    assert_eq!(app.editor.documents.len(), 1);

    // `q:` 打开命令行窗口，编辑后按 `<CR>` 执行。
    keys(&mut app, "q:");
    assert_eq!(app.editor.documents.len(), 2);
    assert!(app.editor.panes.is_split());
    assert_eq!(app.editor.active().unwrap().name(), "[Command Line]");
    keys(&mut app, "i3<Esc><CR>");
    assert_eq!(app.editor.documents.len(), 1);
    assert!(!app.editor.panes.is_split());
    assert!(!app.closing_pending());
    assert_eq!(app.editor.active().unwrap().selection.head, 11);

    // 再次打开 `q:` 并用 `:q` 关闭，不弹出保存询问。
    keys(&mut app, "q:");
    assert_eq!(app.editor.documents.len(), 2);
    keys(&mut app, "iedited<Esc>");
    ex(&mut app, "q");
    assert_eq!(app.editor.documents.len(), 1);
    assert!(!app.closing_pending());

    // `q/` 打开查找历史窗口，编辑后按 `<CR>` 查找跳转。
    keys(&mut app, "q/");
    assert_eq!(app.editor.documents.len(), 2);
    assert_eq!(app.editor.active().unwrap().name(), "[Search History]");
    keys(&mut app, "ialpha<CR>");
    assert_eq!(app.editor.documents.len(), 1);
    assert_eq!(app.editor.active().unwrap().selection.head, 0);

    let _ = std::fs::remove_dir_all(&dir);
}
