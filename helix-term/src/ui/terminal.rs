//! Compositor component for a live terminal session.
//!
//! Each PTY is associated with an editor document, so buffer navigation and
//! the shared bufferline can select it without converting PTY output into text.

use crate::compositor::{Component, Context, Event, EventResult};
use crate::keymap::KeyTrie;
use crate::terminal::input::encode_key;
use crate::terminal::TerminalInputMode;
use crate::terminal::{render::render_terminal, runtime::RunningTerminal};
use helix_core::{Position, Rope, Selection};
use helix_view::document::Mode;
use helix_view::graphics::{Color, CursorKind, Rect};
use helix_view::input::KeyEvent;
use helix_view::keyboard::{KeyCode, KeyModifiers};
use tui::buffer::Buffer;

/// PTY-backed terminal surface associated with an editor document.
pub struct TerminalView {
    terminal: RunningTerminal,
    document_id: helix_view::DocumentId,
    workspace_owner: Option<crate::projects::sessions::WorkspaceRef>,
    launch_directory: Option<std::path::PathBuf>,
    session_identity: String,
    last_size: Option<(u16, u16)>,
    error: Option<String>,
    input_mode: TerminalInputMode,
    escape_pending: bool,
    close_sequence: u8,
    pending_keys: Vec<KeyEvent>,
    navigation_row: u16,
    navigation_col: u16,
    selection_anchor: Option<(u16, u16)>,
    /// Native Helix selection over a read-only snapshot of the VT grid.
    terminal_selection: Option<Selection>,
}

impl TerminalView {
    pub fn new(terminal: RunningTerminal, document_id: helix_view::DocumentId) -> Self {
        Self {
            terminal,
            document_id,
            workspace_owner: None,
            launch_directory: None,
            session_identity: new_session_identity(),
            last_size: None,
            error: None,
            input_mode: TerminalInputMode::Terminal,
            escape_pending: false,
            close_sequence: 0,
            pending_keys: Vec::new(),
            navigation_row: 0,
            navigation_col: 0,
            selection_anchor: None,
            terminal_selection: None,
        }
    }

    /// Record workspace ownership independently of focus and temporary SSH mounts.
    pub fn with_workspace(mut self, owner: Option<crate::projects::sessions::WorkspaceRef>, directory: std::path::PathBuf) -> Self {
        self.workspace_owner = owner;
        self.launch_directory = Some(directory);
        self
    }

    /// Rebind the same running PTY to a newly created editor document.
    pub fn rebind_document(&mut self, id: helix_view::DocumentId) {
        self.document_id = id;
    }

    pub fn poll_output(&mut self) {
        if let Err(error) = self.terminal.drain_output() {
            self.error = Some(error.to_string());
        }
    }

    pub fn workspace_owner(&self) -> Option<&crate::projects::sessions::WorkspaceRef> {
        self.workspace_owner.as_ref()
    }

    /// Reassign ownership. Only used to associate a never-saved workspace's
    /// terminals with the identity it was just saved under; ordinary
    /// transitions must never change ownership.
    pub fn set_workspace_owner(&mut self, owner: Option<crate::projects::sessions::WorkspaceRef>) {
        self.workspace_owner = owner;
    }

    pub fn session_identity(&self) -> &str { &self.session_identity }

    pub fn with_session_identity(mut self, identity: String) -> Self {
        self.session_identity = identity;
        self
    }

    pub fn launch_directory(&self) -> Option<&std::path::Path> {
        self.launch_directory.as_deref()
    }

    /// Convert the visible VT grid to a Rope with one line per screen row.
    /// Keep padding so screen coordinates map to character offsets.
    fn selection_snapshot(&self) -> Rope {
        let screen = self.terminal.screen().screen();
        let (columns, rows) = self.terminal.screen().size();
        let mut text = String::new();
        for row in 0..rows {
            if row != 0 {
                text.push('\n');
            }
            for col in 0..columns {
                if let Some(cell) = screen.cell(row, col) {
                    let content = cell.contents();
                    if content.is_empty() {
                        text.push(' ');
                    } else {
                        text.push_str(&content);
                    }
                } else {
                    text.push(' ');
                }
            }
        }
        Rope::from(text)
    }

    fn update_terminal_selection(&mut self) {
        let Some((anchor_row, anchor_col)) = self.selection_anchor else {
            return;
        };
        let text = self.selection_snapshot();
        let offset = |row: u16, col: u16| {
            let line = (row as usize).min(text.len_lines().saturating_sub(1));
            (text.line_to_char(line) + col as usize).min(text.len_chars().saturating_sub(1))
        };
        self.terminal_selection = Some(Selection::single(
            offset(anchor_row, anchor_col),
            offset(self.navigation_row, self.navigation_col),
        ));
    }

    /// Advance through editor documents, including terminal-backed buffers.
    fn switch_buffer(editor: &mut helix_view::Editor, forward: bool) {
        let current = editor.tree.get(editor.tree.focus).doc;
        let ids: Vec<_> = editor.documents.keys().copied().collect();
        if ids.len() < 2 {
            return;
        }
        if let Some(index) = ids.iter().position(|id| *id == current) {
            let next = if forward {
                (index + 1) % ids.len()
            } else {
                (index + ids.len() - 1) % ids.len()
            };
            editor.switch(ids[next], helix_view::editor::Action::Replace);
        }
    }

    pub fn document_id(&self) -> helix_view::DocumentId {
        self.document_id
    }

    pub fn terminal(&self) -> &RunningTerminal {
        &self.terminal
    }

    pub fn terminal_mut(&mut self) -> &mut RunningTerminal {
        &mut self.terminal
    }

    pub fn input_mode(&self) -> TerminalInputMode {
        self.input_mode
    }

    pub fn set_input_mode(&mut self, mode: TerminalInputMode) {
        self.input_mode = mode;
        if mode != TerminalInputMode::Select {
            self.selection_anchor = None;
            self.terminal_selection = None;
        }
        if mode == TerminalInputMode::Terminal {
            self.terminal.screen_mut().set_scrollback_offset(0);
        }
        self.escape_pending = false;
        self.pending_keys.clear();
        self.close_sequence = 0;
    }

    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }
}

impl Component for TerminalView {
    fn handle_event(&mut self, event: &Event, ctx: &mut Context) -> EventResult {
        if matches!(
            self.input_mode,
            TerminalInputMode::Normal | TerminalInputMode::Select
        ) {
            if let Event::Key(key) = event {
                // Navigate the visible VT grid without sending input to the PTY.
                if self.close_sequence == 0 && key.modifiers.is_empty() {
                    // Route the four basic movement keys through Primer's active
                    // Enzyme keymap. Terminal Mode continues sending keys to PTY;
                    // only Normal/Select resolve editor navigation bindings.
                    if matches!(key.code,
                        KeyCode::Char('h') | KeyCode::Char('j') |
                        KeyCode::Char('k') | KeyCode::Char('l') |
                        KeyCode::Left | KeyCode::Right |
                        KeyCode::Up | KeyCode::Down)
                    {
                        let key = *key;
                        let document_id = self.document_id;
                        return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                            let binding = compositor.find::<crate::ui::EditorView>()
                                .and_then(|view| {
                                    view.keymaps.map()[&cx.editor.mode]
                                        .search(&[key]).cloned()
                                });
                            let movement = match binding {
                                Some(KeyTrie::MappableCommand(command)) => match command.name() {
                                    "move_char_left" | "extend_char_left" => Some((-1i32, 0i32)),
                                    "move_char_right" | "extend_char_right" => Some((1, 0)),
                                    "move_visual_line_down" | "extend_visual_line_down" |
                                    "move_line_down" | "extend_line_down" => Some((0, 1)),
                                    "move_visual_line_up" | "extend_visual_line_up" |
                                    "move_line_up" | "extend_line_up" => Some((0, -1)),
                                    _ => None,
                                },
                                _ => None,
                            };
                            if let Some((dx, dy)) = movement {
                                if let Some(terminal) = compositor.find_terminal_document(document_id) {
                                    let (cols, rows) = terminal.terminal.screen().size();
                                    if dy < 0 && terminal.navigation_row == 0 {
                                        let offset = terminal.terminal.screen().scrollback_offset();
                                        terminal.terminal.screen_mut()
                                            .set_scrollback_offset(offset.saturating_add(1));
                                    } else if dy > 0 && terminal.navigation_row >= rows.saturating_sub(1) {
                                        let offset = terminal.terminal.screen().scrollback_offset();
                                        terminal.terminal.screen_mut()
                                            .set_scrollback_offset(offset.saturating_sub(1));
                                    }
                                    terminal.navigation_col = (terminal.navigation_col as i32 + dx)
                                        .clamp(0, cols.saturating_sub(1) as i32) as u16;
                                    terminal.navigation_row = (terminal.navigation_row as i32 + dy)
                                        .clamp(0, rows.saturating_sub(1) as i32) as u16;
                                    if terminal.input_mode == TerminalInputMode::Select {
                                        terminal.update_terminal_selection();
                                    }
                                }
                            }
                        })));
                    }
                    // Resolve word navigation from the same active keymap used
                    // by editable buffers. Only the read-only motion is applied
                    // to the VT snapshot; no document mutation is permitted.
                    if matches!(key.code,
                        KeyCode::Char('w') | KeyCode::Char('b') |
                        KeyCode::Char('e') | KeyCode::Char('W') |
                        KeyCode::Char('B') | KeyCode::Char('E'))
                    {
                        let key = *key;
                        let document_id = self.document_id;
                        return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                            let binding = compositor.find::<crate::ui::EditorView>()
                                .and_then(|view| view.keymaps.map()[&cx.editor.mode]
                                    .search(&[key]).cloned());
                            type WordMotion = for<'a> fn(
                                helix_core::RopeSlice<'a>,
                                helix_core::Range,
                                usize,
                            ) -> helix_core::Range;
                            let motion: Option<WordMotion> = match binding {
                                Some(KeyTrie::MappableCommand(command)) => match command.name() {
                                    "move_next_word_start" | "extend_next_word_start" =>
                                        Some(helix_core::movement::move_next_word_start),
                                    "move_prev_word_start" | "extend_prev_word_start" =>
                                        Some(helix_core::movement::move_prev_word_start),
                                    "move_next_word_end" | "extend_next_word_end" =>
                                        Some(helix_core::movement::move_next_word_end),
                                    "move_prev_word_end" | "extend_prev_word_end" =>
                                        Some(helix_core::movement::move_prev_word_end),
                                    "move_next_long_word_start" | "extend_next_long_word_start" =>
                                        Some(helix_core::movement::move_next_long_word_start),
                                    "move_prev_long_word_start" | "extend_prev_long_word_start" =>
                                        Some(helix_core::movement::move_prev_long_word_start),
                                    "move_next_long_word_end" | "extend_next_long_word_end" =>
                                        Some(helix_core::movement::move_next_long_word_end),
                                    _ => None,
                                },
                                _ => None,
                            };
                            if let Some(motion) = motion {
                                if let Some(terminal) = compositor.find_terminal_document(document_id) {
                                    let snapshot = terminal.selection_snapshot();
                                    if snapshot.len_chars() == 0 { return; }
                                    let line = (terminal.navigation_row as usize)
                                        .min(snapshot.len_lines().saturating_sub(1));
                                    let cursor = (snapshot.line_to_char(line)
                                        + terminal.navigation_col as usize)
                                        .min(snapshot.len_chars().saturating_sub(1));
                                    let target = motion(
                                        snapshot.slice(..),
                                        helix_core::Range::point(cursor),
                                        1,
                                    ).cursor(snapshot.slice(..));
                                    let new_line = snapshot.char_to_line(target);
                                    terminal.navigation_row = new_line.min(u16::MAX as usize) as u16;
                                    terminal.navigation_col =
                                        (target - snapshot.line_to_char(new_line))
                                            .min(u16::MAX as usize) as u16;
                                    if terminal.input_mode == TerminalInputMode::Select {
                                        terminal.update_terminal_selection();
                                    }
                                }
                            }
                        })));
                    }
                    if key.code == KeyCode::Char('y')
                        && self.input_mode == TerminalInputMode::Select
                    {
                        if let Some(selection) = &self.terminal_selection {
                            let snapshot = self.selection_snapshot();
                            let selected =
                                selection.primary().fragment(snapshot.slice(..)).to_string();
                            let register = ctx.editor.config().default_yank_register;
                            // Match Primer's configured yank register, and also
                            // populate the system clipboard for external paste.
                            let result =
                                ctx.editor.registers.write(register, vec![selected.clone()]);
                            match result {
                                Ok(()) => {
                                    if register == '+' {
                                        ctx.editor
                                            .set_status("Yanked terminal selection to clipboard");
                                    } else {
                                        match ctx.editor.registers.write('+', vec![selected]) {
                                            Ok(()) => ctx.editor.set_status(format!(
                                                "Yanked terminal selection to register {register} and clipboard"
                                            )),
                                            Err(error) => ctx.editor.set_error(format!(
                                                "Yanked to register {register}, but clipboard failed: {error}"
                                            )),
                                        }
                                    }
                                }
                                Err(error) => ctx.editor.set_error(error.to_string()),
                            }
                        }
                        self.set_input_mode(TerminalInputMode::Normal);
                        ctx.editor.mode = Mode::Normal;
                        return EventResult::Consumed(None);
                    }
                    if key.code == KeyCode::Char('v') {
                        self.set_input_mode(TerminalInputMode::Select);
                        self.selection_anchor = Some((self.navigation_row, self.navigation_col));
                        self.update_terminal_selection();
                        ctx.editor.mode = Mode::Select;
                        return EventResult::Consumed(None);
                    }
                }
                // Terminal Normal Mode shares the editor's buffer navigation.
                // Terminals may report shifted letters with a SHIFT modifier.
                if self.close_sequence == 0
                    && (key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT)
                    && matches!(key.code, KeyCode::Char('H') | KeyCode::Char('L'))
                {
                    let forward = key.code == KeyCode::Char('L');
                    return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                        TerminalView::switch_buffer(cx.editor, forward);
                        compositor.sync_terminal_document(cx.editor);
                    })));
                }
                if key.modifiers.is_empty() || key.modifiers == KeyModifiers::SHIFT {
                    // Let Primer's real editor command-line keymap open the
                    // prompt. The prompt becomes the top compositor layer, so
                    // subsequent keystrokes go to it rather than the PTY.
                    if self.close_sequence == 0 && key.code == KeyCode::Char(':') {
                        return EventResult::Ignored(None);
                    }
                    // Escape cancels an unfinished terminal key family, including
                    // its shared Which-Key popup, without closing the terminal.
                    if key.code == KeyCode::Esc {
                        if self.input_mode == TerminalInputMode::Select {
                            self.set_input_mode(TerminalInputMode::Normal);
                            ctx.editor.mode = Mode::Normal;
                            return EventResult::Consumed(None);
                        }
                        self.close_sequence = 0;
                        self.pending_keys.clear();
                        ctx.editor.autoinfo = None;
                        return EventResult::Consumed(None);
                    }
                    match (self.close_sequence, key.code) {
                        (0, KeyCode::Char(' ')) => {
                            self.close_sequence = 1;
                            self.pending_keys.clear();
                            self.pending_keys.push(*key);
                            let keys = self.pending_keys.clone();
                            return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                                if let Some(view) = compositor.find::<crate::ui::EditorView>() {
                                    let keymaps = view.keymaps.map();
                                    if let Some(KeyTrie::Node(node)) =
                                        keymaps[&Mode::Normal].search(&keys)
                                    {
                                        cx.editor.autoinfo = Some(node.infobox());
                                    }
                                }
                            })));
                        }
                        // Creating a scratch buffer must work from a PTY even if
                        // the terminal's key-event representation differs from
                        // the editor keymap's representation of uppercase N.
                        (2, KeyCode::Char('N'))
                        | (2, KeyCode::Char('n')) if key.modifiers == KeyModifiers::SHIFT
                            || key.code == KeyCode::Char('N') => {
                            self.close_sequence = 0;
                            self.pending_keys.clear();
                            ctx.editor.autoinfo = None;
                            return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                                cx.editor.new_file(helix_view::editor::Action::Replace);
                                cx.editor.mode = Mode::Normal;
                                compositor.sync_terminal_document(cx.editor);
                            })));
                        }
                        (1, KeyCode::Char('b')) | (2, KeyCode::Char('q')) => {
                            let closing = self.close_sequence == 2;
                            self.pending_keys.push(*key);
                            self.close_sequence = if closing { 0 } else { 2 };
                            if closing {
                                self.pending_keys.clear();
                                ctx.editor.autoinfo = None;
                                let id = self.document_id;
                                let name = ctx
                                    .editor
                                    .terminal_names
                                    .get(&id)
                                    .cloned()
                                    .unwrap_or_else(|| "terminal".to_owned());
                                return EventResult::Consumed(Some(Box::new(
                                    move |compositor, _cx| {
                                        compositor.push(Box::new(TerminalCloseDialog {
                                            id,
                                            name,
                                            selected_close: false,
                                        }));
                                    },
                                )));
                            }
                            // Look up the canonical buffer prefix instead of relying on
                            // the raw key events forwarded by the terminal layer.
                            // Some terminals attach modifiers to character events,
                            // which can make a valid submenu silently disappear.
                            return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                                let prefix = [
                                    KeyEvent { code: KeyCode::Char(' '), modifiers: KeyModifiers::empty() },
                                    KeyEvent { code: KeyCode::Char('b'), modifiers: KeyModifiers::empty() },
                                ];
                                let submenu = compositor.find::<crate::ui::EditorView>()
                                    .and_then(|view| {
                                        view.keymaps.map()[&Mode::Normal].search(&prefix).cloned()
                                    });
                                match submenu {
                                    Some(KeyTrie::Node(node)) => {
                                        cx.editor.autoinfo = Some(node.infobox());
                                    }
                                    _ => {
                                        cx.editor.autoinfo = None;
                                        cx.editor.set_error("Terminal: Space b buffer submenu not found in active Normal keymap");
                                    }
                                }
                            })));
                        }
                        (_, KeyCode::Char('i')) => {
                            self.close_sequence = 0;
                            self.set_input_mode(TerminalInputMode::Terminal);
                            return EventResult::Consumed(None);
                        }
                        _ if !self.pending_keys.is_empty() => {
                            self.pending_keys.push(*key);
                            let keys = self.pending_keys.clone();
                            // Keep the sequence alive while traversing a nested
                            // family. Only a completed or invalid binding resets it.
                            return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                                let result =
                                    compositor.find::<crate::ui::EditorView>().and_then(|view| {
                                        let keymaps = view.keymaps.map();
                                        keymaps[&Mode::Normal].search(&keys).cloned()
                                    });
                                match result {
                                    Some(KeyTrie::Node(node)) => {
                                        cx.editor.autoinfo = Some(node.infobox());
                                        // Preserve the pending keys for the next level.
                                    }
                                    Some(KeyTrie::MappableCommand(command)) => {
                                        if let Some(terminal) = compositor.find_terminal_document(
                                            cx.editor.tree.get(cx.editor.tree.focus).doc,
                                        ) {
                                            terminal.pending_keys.clear();
                                            terminal.close_sequence = 0;
                                        }
                                        cx.editor.autoinfo = None;
                                        // Switching away from the terminal should
                                        // reveal the editor's currently selected buffer.
                                        // The PTY remains parked and can be resumed
                                        // with :terminal.
                                        if matches!(
                                            command.name(),
                                            "primer_buffer_next"
                                                | "primer_buffer_previous"
                                                | "buffer_next"
                                                | "buffer_previous"
                                        ) {
                                            let forward = matches!(
                                                command.name(),
                                                "primer_buffer_next" | "buffer_next"
                                            );
                                            TerminalView::switch_buffer(cx.editor, forward);
                                            compositor.sync_terminal_document(cx.editor);
                                            return;
                                        }
                                        // Pane navigation is valid for PTY-backed
                                        // views even though they are not editable text.
                                        let direction = match command.name() {
                                            "jump_view_left" => {
                                                Some(helix_view::tree::Direction::Left)
                                            }
                                            "jump_view_right" => {
                                                Some(helix_view::tree::Direction::Right)
                                            }
                                            "jump_view_up" => Some(helix_view::tree::Direction::Up),
                                            "jump_view_down" => {
                                                Some(helix_view::tree::Direction::Down)
                                            }
                                            _ => None,
                                        };
                                        if let Some(direction) = direction {
                                            cx.editor.focus_direction(direction);
                                            compositor.sync_terminal_document(cx.editor);
                                            return;
                                        }
                                        // A PTY belongs to one pane at a time. Splitting
                                        // from a terminal creates an editable scratch pane,
                                        // leaving the running shell in its original pane.
                                        if matches!(
                                            command.name(),
                                            "hsplit" | "vsplit" | "hsplit_new" | "vsplit_new"
                                        ) {
                                            let action = if matches!(
                                                command.name(),
                                                "hsplit" | "hsplit_new"
                                            ) {
                                                helix_view::editor::Action::HorizontalSplit
                                            } else {
                                                helix_view::editor::Action::VerticalSplit
                                            };
                                            cx.editor.new_file(action);
                                            compositor.sync_terminal_document(cx.editor);
                                            return;
                                        }
                                        // Closing a split is different from killing
                                        // its PTY-backed buffer. Keep the session alive
                                        // so it remains available in the bufferline.
                                        if command.name() == "wclose" {
                                            let view_id = cx.editor.tree.focus;
                                            if cx.editor.tree.views().count() > 1 {
                                                cx.editor.close(view_id);
                                                compositor.sync_terminal_document(cx.editor);
                                            } else {
                                                cx.editor.set_status("Cannot close the last pane");
                                            }
                                            return;
                                        }
                                        // Editor-wide commands, including creating a
                                        // new PTY, work from terminal Normal Mode.
                                        if matches!(
                                            command.name(),
                                            "file_picker"
                                                | "file_picker_in_current_directory"
                                                | "file_explorer"
                                                | "file_explorer_in_current_buffer_directory"
                                                | "global_search"
                                                | "command_palette"
                                                | "buffer_picker"
                                                | "primer_buffer_new"
                                                | "primer_project_picker"
                                                | "primer_workspace_picker"
                                                | "primer_agenda"
                                                | "primer_terminal"
                                                | "primer_terminal_hsplit"
                                                | "primer_terminal_vsplit"
                                                | "primer_terminal_rename"
                                                | "primer_terminal_lazygit"
                                                | "primer_terminal_lazydocker"
                                        ) {
                                            let mut command_cx = crate::commands::Context {
                                                editor: cx.editor,
                                                count: None,
                                                register: None,
                                                callback: Vec::new(),
                                                on_next_key_callback: None,
                                                jobs: cx.jobs,
                                            };
                                            command.execute(&mut command_cx);
                                            let callbacks =
                                                std::mem::take(&mut command_cx.callback);
                                            drop(command_cx);
                                            for callback in callbacks {
                                                callback(compositor, cx);
                                            }
                                            // The selected editor document controls which
                                            // surface is visible after picker callbacks.
                                            compositor.sync_terminal_document(cx.editor);
                                        } else {
                                            cx.editor.set_error(format!(
                                                "Switch to an editable buffer before using {}",
                                                command.name()
                                            ));
                                        }
                                    }
                                    _ => {
                                        if let Some(terminal) = compositor.find_terminal_document(
                                            cx.editor.tree.get(cx.editor.tree.focus).doc,
                                        ) {
                                            terminal.pending_keys.clear();
                                            terminal.close_sequence = 0;
                                        }
                                        cx.editor.autoinfo = None;
                                    }
                                }
                            })));
                        }
                        _ => {
                            self.close_sequence = 0;
                            ctx.editor.autoinfo = None;
                        }
                    }
                } else {
                    self.close_sequence = 0;
                    ctx.editor.autoinfo = None;
                }
            }
            return EventResult::Consumed(None);
        }
        match event {
            Event::Key(key) => {
                if key.code == KeyCode::Char(' ') && key.modifiers == KeyModifiers::CONTROL {
                    self.set_input_mode(TerminalInputMode::Normal);
                    ctx.editor.mode = Mode::Normal;
                    return EventResult::Consumed(None);
                }
                let prefix = key.code == KeyCode::Char('\\')
                    && key.modifiers.contains(KeyModifiers::CONTROL);
                if self.escape_pending {
                    self.escape_pending = false;
                    if key.code == KeyCode::Char('n')
                        && key.modifiers.contains(KeyModifiers::CONTROL)
                    {
                        self.input_mode = TerminalInputMode::Normal;
                        return EventResult::Consumed(None);
                    }
                    if let Err(err) = self.terminal.write_input(&[28]) {
                        self.error = Some(err.to_string());
                    }
                } else if prefix {
                    self.escape_pending = true;
                    return EventResult::Consumed(None);
                }
                if let Some(bytes) = encode_key(*key) {
                    if let Err(err) = self.terminal.write_input(&bytes) {
                        self.error = Some(err.to_string());
                    }
                }
                EventResult::Consumed(None)
            }
            Event::Paste(text) => {
                if self.escape_pending {
                    self.escape_pending = false;
                    let _ = self.terminal.write_input(&[28]);
                }
                if let Err(err) = self.terminal.write_input(text.as_bytes()) {
                    self.error = Some(err.to_string());
                }
                EventResult::Consumed(None)
            }
            _ => EventResult::Ignored(None),
        }
    }
    fn cursor(&self, area: Rect, _editor: &helix_view::Editor) -> (Option<Position>, CursorKind) {
        let pane = area;
        if pane.width == 0 || pane.height == 0 {
            return (None, CursorKind::Hidden);
        }
        if self.input_mode != TerminalInputMode::Terminal {
            return (
                Some(Position::new(
                    (pane.y + self.navigation_row.min(pane.height - 1)) as usize,
                    (pane.x + self.navigation_col.min(pane.width - 1)) as usize,
                )),
                CursorKind::Block,
            );
        }
        let screen = self.terminal.screen().screen();
        if screen.hide_cursor() {
            return (None, CursorKind::Hidden);
        }
        let (row, col) = screen.cursor_position();
        if col >= pane.width || row >= pane.height {
            return (None, CursorKind::Hidden);
        }
        (
            Some(Position::new(
                (pane.y + row) as usize,
                (pane.x + col) as usize,
            )),
            CursorKind::Bar,
        )
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        // The compositor passes the active editor pane's content rectangle.
        // Terminal chrome is shared with EditorView rather than recreated here.
        if area.width > 0 && area.height > 0 {
            let size = (area.width, area.height);
            if self.last_size != Some(size) {
                match self.terminal.resize(size.0, size.1) {
                    Ok(()) => self.last_size = Some(size),
                    Err(err) => self.error = Some(err.to_string()),
                }
            }
        }
        self.poll_output();
        render_terminal(
            self.terminal.screen(),
            area,
            surface,
            cx.editor.theme.get("ui.text").fg(Color::LightGray),
        );
        // Paint from the same native Selection used for yanking. This keeps
        // visual feedback and copied text in agreement (including reversed
        // selections), rather than maintaining a second selection algorithm.
        if self.input_mode == TerminalInputMode::Select && area.width > 0 && area.height > 0 {
            if let Some(selection) = &self.terminal_selection {
                let snapshot = self.selection_snapshot();
                let range = selection.primary();
                let start = range.from();
                let end = range.to();
                let style = cx.editor.theme.get("ui.selection");
                for row in 0..area.height {
                    let line = row as usize;
                    if line >= snapshot.len_lines() { break; }
                    let line_start = snapshot.line_to_char(line);
                    let line_end = if line + 1 < snapshot.len_lines() {
                        snapshot.line_to_char(line + 1).saturating_sub(1)
                    } else {
                        snapshot.len_chars()
                    };
                    let first = start.max(line_start);
                    let last = end.min(line_end);
                    if first < last {
                        let x = (first - line_start).min(area.width as usize);
                        let width = (last - first).min(area.width as usize - x);
                        if width > 0 {
                            surface.set_style(Rect::new(area.x + x as u16, area.y + row,
                                width as u16, 1), style);
                        }
                    }
                }
            }
        }
    }
}

const TERMINAL_CLOSE_DIALOG_ID: &str = "terminal-close-dialog";

/// A modal confirmation that uses Primer's normal compositor layering.
pub(crate) struct TerminalCloseDialog {
    id: helix_view::DocumentId,
    name: String,
    selected_close: bool,
}

impl TerminalCloseDialog {
    pub(crate) fn new(id: helix_view::DocumentId, name: String) -> Self {
        Self {
            id,
            name,
            selected_close: false,
        }
    }
}

impl Component for TerminalCloseDialog {
    fn id(&self) -> Option<&'static str> {
        Some(TERMINAL_CLOSE_DIALOG_ID)
    }

    fn handle_event(&mut self, event: &Event, _ctx: &mut Context) -> EventResult {
        let Event::Key(key) = event else {
            return EventResult::Consumed(None);
        };
        if matches!(
            key.code,
            KeyCode::Up | KeyCode::Down | KeyCode::Char('j') | KeyCode::Char('k') | KeyCode::Tab
        ) {
            self.selected_close = !self.selected_close;
            return EventResult::Consumed(None);
        }
        let confirmed =
            key.code == KeyCode::Char('y') || (key.code == KeyCode::Enter && self.selected_close);
        let cancelled = matches!(key.code, KeyCode::Char('n') | KeyCode::Esc)
            || (key.code == KeyCode::Enter && !self.selected_close);
        if !confirmed && !cancelled {
            return EventResult::Consumed(None);
        }
        let id = self.id;
        EventResult::Consumed(Some(Box::new(move |compositor, cx| {
            compositor.remove(TERMINAL_CLOSE_DIALOG_ID);
            if !confirmed {
                return;
            }
            if let Some(terminal) = compositor.find_terminal_document(id) {
                let _ = terminal.terminal_mut().kill();
            }
            if cx.editor.close_document(id, true).is_err() {
                cx.editor.terminal_documents.remove(&id);
            }
            compositor.remove_terminal_document(id);
            if !cx.editor.documents().any(|doc| doc.path().is_some())
                && cx.editor.terminal_documents.is_empty()
                && compositor
                    .find::<crate::ui::dashboard::Dashboard>()
                    .is_none()
            {
                compositor.push(Box::new(crate::ui::dashboard::Dashboard::new()));
            }
        })))
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        use helix_view::editor::UiBorderStyle;
        use tui::widgets::{Block, BorderType, Widget};
        // Fit the dialog to its labels and choices rather than allocating
        // a large fixed popup. Leave room for the border and padding.
        let content_width = self
            .name
            .chars()
            .count()
            .max("Closing stops all running processes.".len())
            .max("Close Terminal".len());
        let width = area.width.saturating_sub(4).min((content_width + 4) as u16);
        let height = area.height.saturating_sub(2).min(9);
        if width < 12 || height < 7 {
            return;
        }
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        surface.clear_with(popup, cx.editor.theme.get("ui.background"));
        let border_type = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered()
            .title(" Close Terminal ")
            .border_type(border_type)
            .border_style(cx.editor.theme.get("ui.window"))
            .render(popup, surface);
        let text_style = cx.editor.theme.get("ui.text");
        let selected_style = cx.editor.theme.get("ui.text.focus");
        surface.set_string(popup.x + 2, popup.y + 2, &self.name, text_style);
        surface.set_string(
            popup.x + 2,
            popup.y + 3,
            "Closing stops all running processes.",
            text_style,
        );
        let row_width = popup.width.saturating_sub(4);
        for (index, (label, selected)) in [
            ("Cancel", !self.selected_close),
            ("Close Terminal", self.selected_close),
        ]
        .iter()
        .enumerate()
        {
            let y = popup.y + 5 + index as u16;
            let style = if *selected {
                selected_style
            } else {
                text_style
            };
            if *selected {
                surface.set_stringn(
                    popup.x + 2,
                    y,
                    &" ".repeat(row_width as usize),
                    row_width as usize,
                    style,
                );
            }
            surface.set_string(
                popup.x + 3,
                y,
                &format!("{} {label}", if *selected { ">" } else { " " }),
                style,
            );
        }
    }
}

const TERMINAL_RENAME_DIALOG_ID: &str = "terminal-rename-dialog";

pub struct TerminalRenameDialog {
    id: helix_view::DocumentId,
    name: String,
}

impl TerminalRenameDialog {
    pub fn new(id: helix_view::DocumentId, name: String) -> Self {
        Self { id, name }
    }
}

impl Component for TerminalRenameDialog {
    fn cursor(&self, area: Rect, _editor: &helix_view::Editor) -> (Option<Position>, CursorKind) {
        let width = area
            .width
            .saturating_sub(4)
            .min((self.name.chars().count() + 8).max(32).min(88) as u16);
        let height = area.height.saturating_sub(2).min(5);
        if width < 12 || height < 5 {
            return (None, CursorKind::Hidden);
        }
        let x = area.x + (area.width - width) / 2;
        let y = area.y + (area.height - height) / 2;
        let max = width.saturating_sub(4) as usize;
        let visible_width = self.name.chars().count().min(max);
        (
            Some(Position::new(
                (y + 1) as usize,
                (x + 2 + visible_width.min(max) as u16) as usize,
            )),
            CursorKind::Bar,
        )
    }

    fn id(&self) -> Option<&'static str> {
        Some(TERMINAL_RENAME_DIALOG_ID)
    }

    fn handle_event(&mut self, event: &Event, _ctx: &mut Context) -> EventResult {
        let Event::Key(key) = event else {
            return EventResult::Consumed(None);
        };
        match key.code {
            KeyCode::Esc => EventResult::Consumed(Some(Box::new(|compositor, _| {
                compositor.remove(TERMINAL_RENAME_DIALOG_ID);
            }))),
            KeyCode::Enter => {
                let name = self.name.trim().to_owned();
                let id = self.id;
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(TERMINAL_RENAME_DIALOG_ID);
                    if name.is_empty() {
                        cx.editor.set_error("Terminal tab name cannot be empty");
                    } else if let Some(current) = cx.editor.terminal_names.get_mut(&id) {
                        *current = name;
                    }
                })))
            }
            KeyCode::Backspace => {
                self.name.pop();
                EventResult::Consumed(None)
            }
            KeyCode::Char(c)
                if key.modifiers.is_empty()
                    || key.modifiers == helix_view::keyboard::KeyModifiers::SHIFT =>
            {
                if self.name.chars().count() < 80 {
                    self.name.push(c);
                }
                EventResult::Consumed(None)
            }
            _ => EventResult::Consumed(None),
        }
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        use helix_view::editor::UiBorderStyle;
        use tui::widgets::{Block, BorderType, Widget};
        let width = area
            .width
            .saturating_sub(4)
            .min((self.name.chars().count() + 8).max(32).min(88) as u16);
        let height = area.height.saturating_sub(2).min(5);
        if width < 12 || height < 5 {
            return;
        }
        let popup = Rect::new(
            area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2,
            width,
            height,
        );
        surface.clear_with(popup, cx.editor.theme.get("ui.background"));
        let border_type = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered()
            .title(" Rename Tab ")
            .border_type(border_type)
            .border_style(cx.editor.theme.get("ui.window"))
            .render(popup, surface);
        let style = cx.editor.theme.get("ui.text");
        let max = width.saturating_sub(4) as usize;
        let visible: String = self
            .name
            .chars()
            .rev()
            .take(max)
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
            .collect();
        surface.set_string(popup.x + 2, popup.y + 1, &visible, style);
        surface.set_string(
            popup.x + 1,
            popup.y + 2,
            &"─".repeat(width.saturating_sub(2) as usize),
            cx.editor.theme.get("ui.window"),
        );
        surface.set_string(
            popup.x + 2,
            popup.y + 3,
            "Enter: Save    Esc: Cancel",
            style,
        );
    }
}

// Independent of document IDs, which change when a terminal is reattached.
fn new_session_identity() -> String {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{timestamp:x}-{:x}-{:x}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed))
}
