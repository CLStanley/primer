use crate::compositor::{Component, Context, Event, EventResult};
use helix_view::{graphics::Rect, keyboard::{KeyCode, KeyModifiers}, editor::UiBorderStyle};
use tui::{buffer::Buffer, widgets::{Block, BorderType, Widget}};

const ID: &str = "primer-workspace-transition";

/// What to persist for a changed workspace when leaving it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LeaveDecision {
    /// Overwrite the saved workspace being left.
    Update,
    /// Persist the current layout as a new workspace; the name is requested separately.
    SaveAsNew,
    /// Leave without persisting.
    Discard,
}

type Confirm = Box<dyn FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, Option<LeaveDecision>)>;

/// Guarded transition dialogue. The incoming workspace is decided by the caller
/// (default workspaces restore automatically), so only the outgoing workspace
/// needs confirmation, and only when its metadata has changed.
pub struct WorkspaceDialog {
    title: &'static str,
    action: &'static str,
    leaving: Option<(String, bool)>,
    /// Live terminal sessions of the outgoing workspace. Only unnamed
    /// workspaces end their terminals when left without saving.
    terminals: usize,
    opening: Option<String>,
    focus: usize,
    /// Selected save decision, kept separate from keyboard focus so moving to the
    /// confirm button does not lose the choice. `None` means no decision yet.
    selected: Option<LeaveDecision>,
    confirm: Option<Confirm>,
}

impl WorkspaceDialog {
    pub fn new(title: &'static str, action: &'static str, leaving: Option<(String, bool)>, terminals: usize, opening: Option<String>,
        confirm: impl FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, Option<LeaveDecision>) + 'static) -> Self {
        Self { title, action, leaving, terminals, opening, focus: 0, selected: None, confirm: Some(Box::new(confirm)) }
    }

    /// Whether to disclose that leaving without saving ends live terminals. Only
    /// a never-saved workspace loses its identity, and with it its terminals.
    fn shows_terminal_warning(&self) -> bool {
        self.leaving.as_ref().is_some_and(|(_, named)| !*named) && self.terminals > 0
    }

    fn decisions(&self) -> &'static [LeaveDecision] {
        // Indexed by the leaving section's option position.
        if self.leaving.as_ref().is_some_and(|(_, named)| *named) {
            &[LeaveDecision::Update, LeaveDecision::SaveAsNew, LeaveDecision::Discard]
        } else {
            &[LeaveDecision::SaveAsNew, LeaveDecision::Discard]
        }
    }

    fn option_label(&self, index: usize) -> &'static str {
        if self.leaving.as_ref().is_some_and(|(_, named)| *named) {
            ["Update workspace", "Save as new workspace\u{2026}", "Discard changes"][index]
        } else {
            ["Name and save\u{2026}", "Leave without saving"][index]
        }
    }

    /// Focus positions: leaving options first, then the action, then cancel.
    fn field_count(&self) -> usize {
        self.leaving.as_ref().map_or(0, |(_, named)| usize::from(*named) + 2) + 2
    }

    fn action_focus(&self) -> usize { self.field_count() - 2 }
}

impl Component for WorkspaceDialog {
    fn id(&self) -> Option<&'static str> { Some(ID) }

    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let Event::Key(key) = event else { return EventResult::Consumed(None); };
        let count = self.field_count();
        let leaving = self.leaving.as_ref().map_or(0, |(_, named)| usize::from(*named) + 2);
        match key.code {
            KeyCode::Esc => return EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(ID); }))),
            // Enter on Cancel cancels explicitly instead of doing nothing.
            KeyCode::Enter if self.focus == self.action_focus() + 1 => {
                return EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(ID); })));
            }
            // Confirm from the action row or a leave option; the selected decision carries over.
            KeyCode::Enter => {
                let confirm = self.confirm.take();
                let decision = if self.focus < leaving { Some(self.decisions()[self.focus]) } else { self.selected };
                return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(ID);
                    if let Some(confirm) = confirm { confirm(cx.editor, compositor, decision); }
                })));
            }
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => self.focus = (self.focus + count - 1) % count,
            KeyCode::Tab | KeyCode::Down => self.focus = (self.focus + 1) % count,
            KeyCode::Up => self.focus = (self.focus + count - 1) % count,
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') if self.focus < leaving => {
                let step = if matches!(key.code, KeyCode::Left) || key.modifiers.contains(KeyModifiers::SHIFT) { leaving - 1 } else { 1 };
                self.focus = (self.focus + step) % leaving;
                // Navigating the leaving options records the selected decision.
                self.selected = Some(self.decisions()[self.focus]);
            }
            _ => {}
        }
        EventResult::Consumed(None)
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        // Two border rows, three action/footer rows, and every section row.
        let leaving_rows = self.leaving.as_ref().map_or(0, |_| 3 + self.decisions().len() + usize::from(self.shows_terminal_warning()));
        let height = (5 + leaving_rows + usize::from(self.opening.is_some()) * 2) as u16;
        let width = area.width.saturating_sub(4).min(72);
        if width < 24 || area.height < height { return; }
        let popup = Rect::new(area.x + (area.width - width) / 2,
            area.y + (area.height - height) / 2, width, height);
        let theme = &cx.editor.theme;
        surface.clear_with(popup, theme.get("ui.background"));
        let border = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered().title(format!(" {} ", self.title)).border_type(border)
            .border_style(theme.get("ui.window")).render(popup, surface);
        let mut y = popup.y + 1;
        let mut line = |text: &str, style: &str| {
            let text: String = text.chars().take(width.saturating_sub(4) as usize).collect();
            surface.set_string(popup.x + 2, y, &text, theme.get(style));
            y += 1;
        };
        let normal = "ui.text";
        let selected = "ui.menu.selected";
        let rule = "─".repeat(width.saturating_sub(4) as usize);
        if let Some((name, named)) = &self.leaving {
            line(&format!("Leaving: {name}"), "ui.text.focus");
            line(if *named { "What should happen to this workspace?" } else { "This workspace is not named yet." }, normal);
            for index in 0..self.decisions().len() {
                let decision = self.decisions()[index];
                let chosen = self.selected == Some(decision);
                let focused = self.focus == index;
                line(&format!("{} {}", if chosen { "(*)"} else { "( )"}, self.option_label(index)),
                    if focused || chosen { selected } else { normal });
            }
            if self.shows_terminal_warning() {
                line(&format!("Leaving without saving ends {} live terminal session(s).", self.terminals), normal);
            }
            line(&rule, "ui.window");
        }
        if let Some(opening) = &self.opening {
            line(&format!("Opening: {opening}"), "ui.text.focus");
            line(&rule, "ui.window");
        }
        let action = self.action_focus();
        line(&format!("  {}", self.action), if self.focus == action { selected } else { normal });
        line("  Cancel", if self.focus == action + 1 { selected } else { normal });
        line("Tab: Next   Enter: Confirm", normal);
    }
}

const ACTION_ID: &str = "primer-workspace-action";

/// Action to perform on a saved workspace selected in the workspace picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkspaceAction {
    Open,
    Rename,
    SetDefault,
    UnsetDefault,
    Delete,
}

type ActionConfirm = Box<dyn FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, WorkspaceAction)>;

pub struct WorkspaceActionDialog {
    name: String,
    is_default: bool,
    choice: usize,
    confirm: Option<ActionConfirm>,
}

impl WorkspaceActionDialog {
    pub fn new(name: String, is_default: bool, confirm: impl FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, WorkspaceAction) + 'static) -> Self {
        Self { name, is_default, choice: 0, confirm: Some(Box::new(confirm)) }
    }

    fn choices(&self) -> Vec<(&'static str, Option<WorkspaceAction>)> {
        let mut choices = vec![("Open", Some(WorkspaceAction::Open)), ("Rename\u{2026}", Some(WorkspaceAction::Rename))];
        choices.push((if self.is_default { "Unset as default" } else { "Set as default" },
            Some(if self.is_default { WorkspaceAction::UnsetDefault } else { WorkspaceAction::SetDefault })));
        choices.push(("Delete\u{2026}", Some(WorkspaceAction::Delete)));
        choices.push(("Cancel", None));
        choices
    }
}

impl Component for WorkspaceActionDialog {
    fn id(&self) -> Option<&'static str> { Some(ACTION_ID) }

    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let Event::Key(key) = event else { return EventResult::Consumed(None); };
        let choices = self.choices();
        let count = choices.len();
        match key.code {
            KeyCode::Esc => EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(ACTION_ID); }))),
            KeyCode::Enter => {
                let action = choices[self.choice].1;
                let confirm = if action.is_some() { self.confirm.take() } else { None };
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(ACTION_ID);
                    if let (Some(confirm), Some(action)) = (confirm, action) { confirm(cx.editor, compositor, action); }
                })))
            }
            KeyCode::Left | KeyCode::Up => { self.choice = (self.choice + count - 1) % count; EventResult::Consumed(None) }
            KeyCode::Right | KeyCode::Down | KeyCode::Tab => { self.choice = (self.choice + 1) % count; EventResult::Consumed(None) }
            _ => EventResult::Consumed(None),
        }
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        let width = area.width.saturating_sub(4).min(68);
        let height = 10;
        if width < 24 || area.height < height { return; }
        let popup = Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height);
        let theme = &cx.editor.theme;
        surface.clear_with(popup, theme.get("ui.background"));
        let border = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered().title(" Workspace ").border_type(border)
            .border_style(theme.get("ui.window")).render(popup, surface);
        let x = popup.x + 2;
        let normal = theme.get("ui.text");
        let selected = theme.get("ui.menu.selected");
        surface.set_stringn(x, popup.y + 1, &format!("Workspace: {}", self.name), (width - 4) as usize, normal);
        for (index, (label, _)) in self.choices().iter().enumerate() {
            surface.set_stringn(x, popup.y + 3 + index as u16, label, (width - 4) as usize,
                if index == self.choice { selected } else { normal });
        }
        surface.set_stringn(x, popup.y + 8, "Tab: Choose   Enter: Confirm   Esc: Cancel", (width - 4) as usize, normal);
    }
}

const CLEAR_ID: &str = "primer-clear-saved-workspace";

type ClearConfirm = Box<dyn FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor)>;

/// Confirmation for deleting a saved workspace. `terminals` is the number of
/// parked terminal sessions owned by the workspace; confirming ends them,
/// because the workspace can no longer be reopened to reach them.
pub struct ClearSavedDialog {
    name: String,
    terminals: usize,
    yes: bool,
    confirm: Option<ClearConfirm>,
}

impl ClearSavedDialog {
    pub fn new(name: String, terminals: usize, confirm: impl FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor) + 'static) -> Self {
        Self { name, terminals, yes: false, confirm: Some(Box::new(confirm)) }
    }
}

impl Component for ClearSavedDialog {
    fn id(&self) -> Option<&'static str> { Some(CLEAR_ID) }

    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let Event::Key(key) = event else { return EventResult::Consumed(None); };
        match key.code {
            KeyCode::Esc => EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(CLEAR_ID); }))),
            KeyCode::Enter => {
                let confirm = if self.yes { self.confirm.take() } else { None };
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(CLEAR_ID);
                    if let Some(confirm) = confirm { confirm(cx.editor, compositor); }
                })))
            }
            KeyCode::Left | KeyCode::Right | KeyCode::Tab | KeyCode::Up | KeyCode::Down => {
                self.yes = !self.yes;
                EventResult::Consumed(None)
            }
            _ => EventResult::Consumed(None),
        }
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        let width = area.width.saturating_sub(4).min(68);
        let warning = usize::from(self.terminals > 0);
        let height = 8 + warning as u16;
        if width < 24 || area.height < height { return; }
        let popup = Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height);
        let theme = &cx.editor.theme;
        surface.clear_with(popup, theme.get("ui.background"));
        let border = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered().title(" Delete Saved Workspace ").border_type(border)
            .border_style(theme.get("ui.window")).render(popup, surface);
        let x = popup.x + 2;
        let normal = theme.get("ui.text");
        let selected = theme.get("ui.menu.selected");
        surface.set_stringn(x, popup.y + 1, &format!("Delete saved workspace {}?", self.name), (width - 4) as usize, normal);
        if warning > 0 {
            surface.set_stringn(x, popup.y + 2, &format!("{} parked terminal session(s) will be ended.", self.terminals), (width - 4) as usize, normal);
            surface.set_stringn(x, popup.y + 3, "Open buffers and project registration remain unchanged.", (width - 4) as usize, normal);
        } else {
            surface.set_stringn(x, popup.y + 2, "Open buffers and project registration remain unchanged.", (width - 4) as usize, normal);
        }
        let choices = popup.y + 4 + warning as u16;
        let center = popup.x + width / 2;
        surface.set_string(center - 8, choices, "  No  ", if !self.yes { selected } else { normal });
        surface.set_string(center + 2, choices, " Yes ", if self.yes { selected } else { normal });
        surface.set_stringn(x, popup.y + 6 + warning as u16, "Left/Right: Choose   Enter: Confirm   Esc: Cancel", (width - 4) as usize, normal);
    }
}

const QUIT_ID: &str = "primer-quit-workspace";
type QuitConfirm = Box<dyn FnOnce(&mut helix_view::Editor, bool)>;

pub struct QuitWorkspaceDialog {
    name: Option<String>,
    live_terminals: bool,
    choice: usize,
    confirm: Option<QuitConfirm>,
}

impl QuitWorkspaceDialog {
    pub fn new(name: Option<String>, live_terminals: bool, confirm: impl FnOnce(&mut helix_view::Editor, bool) + 'static) -> Self {
        Self { name, live_terminals, choice: 0, confirm: Some(Box::new(confirm)) }
    }
    fn choices(&self) -> &[&str] {
        if self.name.is_some() { &["Save & Quit", "Don't Save", "Cancel"] }
        else { &["Quit", "Cancel"] }
    }
}

impl Component for QuitWorkspaceDialog {
    fn id(&self) -> Option<&'static str> { Some(QUIT_ID) }
    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let Event::Key(key) = event else { return EventResult::Consumed(None); };
        let count = self.choices().len();
        match key.code {
            KeyCode::Esc => EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(QUIT_ID); }))),
            KeyCode::Enter => {
                let confirm = if self.choice == count - 1 { None } else { self.confirm.take() };
                let save = self.name.is_some() && self.choice == 0;
                EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(QUIT_ID);
                    if let Some(confirm) = confirm { confirm(cx.editor, save); }
                })))
            }
            KeyCode::Left | KeyCode::Up => { self.choice = (self.choice + count - 1) % count; EventResult::Consumed(None) }
            KeyCode::Right | KeyCode::Down | KeyCode::Tab => { self.choice = (self.choice + count + if key.modifiers.contains(KeyModifiers::SHIFT) { count - 1 } else { 1 }) % count; EventResult::Consumed(None) }
            _ => EventResult::Consumed(None),
        }
    }
    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        let width = area.width.saturating_sub(4).min(72);
        let height = 9;
        if width < 24 || area.height < height { return; }
        let popup = Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height);
        let theme = &cx.editor.theme;
        surface.clear_with(popup, theme.get("ui.background"));
        let border = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered().title(" Quit Primer ").border_type(border).border_style(theme.get("ui.window")).render(popup, surface);
        let x = popup.x + 2;
        let normal = theme.get("ui.text");
        let message = self.name.as_ref().map(|name| format!("Save changed workspace for {name}?")).unwrap_or_else(|| "Quit Primer?".into());
        surface.set_stringn(x, popup.y + 1, &message, (width - 4) as usize, normal);
        if self.live_terminals {
            surface.set_stringn(x, popup.y + 2, "Quitting ends live terminals, including parked sessions.", (width - 4) as usize, normal);
        }
        for (index, choice) in self.choices().iter().enumerate() {
            surface.set_stringn(x, popup.y + 4 + index as u16, choice, (width - 4) as usize, if index == self.choice { theme.get("ui.menu.selected") } else { normal });
        }
        surface.set_stringn(x, popup.y + 7, "Tab: Choose   Enter: Confirm   Esc: Cancel", (width - 4) as usize, normal);
    }
}
