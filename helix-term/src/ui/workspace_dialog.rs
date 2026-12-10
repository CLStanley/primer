use crate::compositor::{Component, Context, Event, EventResult};
use helix_view::{graphics::Rect, keyboard::{KeyCode, KeyModifiers}, editor::UiBorderStyle};
use tui::{buffer::Buffer, widgets::{Block, BorderType, Widget}};

const ID: &str = "primer-workspace-transition";
type Confirm = Box<dyn FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, bool, bool) -> bool>;

pub struct WorkspaceDialog {
    leaving: Option<String>,
    opening: Option<String>,
    has_snapshot: bool,
    save: bool,
    restore: bool,
    focus: usize,
    confirm: Option<Confirm>,
}

impl WorkspaceDialog {
    pub fn new(leaving: Option<String>, opening: String, has_snapshot: bool,
        confirm: impl FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, bool, bool) -> bool + 'static) -> Self {
        Self { save: leaving.is_some(), restore: has_snapshot, leaving, opening: Some(opening),
            has_snapshot, focus: 0, confirm: Some(Box::new(confirm)) }
    }

    pub fn leaving_only(leaving: String, confirm: impl FnOnce(&mut helix_view::Editor, &mut crate::compositor::Compositor, bool, bool) -> bool + 'static) -> Self {
        Self { leaving: Some(leaving), opening: None, has_snapshot: false, save: true, restore: false, focus: 0, confirm: Some(Box::new(confirm)) }
    }

    fn fields(&self) -> Vec<u8> {
        let mut fields = Vec::new();
        if self.leaving.is_some() { fields.push(0); }
        if self.has_snapshot { fields.push(1); }
        fields.extend([2, 3]);
        fields
    }
}

impl Component for WorkspaceDialog {
    fn id(&self) -> Option<&'static str> { Some(ID) }

    fn handle_event(&mut self, event: &Event, _: &mut Context) -> EventResult {
        let Event::Key(key) = event else { return EventResult::Consumed(None); };
        let fields = self.fields();
        let field = fields[self.focus];
        match key.code {
            KeyCode::Esc => return EventResult::Consumed(Some(Box::new(|compositor, _| { compositor.remove(ID); }))),
            KeyCode::Enter => {
                let confirm = if field == 3 { None } else { self.confirm.take() };
                let (save, restore) = (self.save, self.restore);
                return EventResult::Consumed(Some(Box::new(move |compositor, cx| {
                    compositor.remove(ID);
                    if let Some(confirm) = confirm {
                        if confirm(cx.editor, compositor, save, restore) {
                            compositor.push(Box::new(crate::ui::dashboard::Dashboard::new()));
                        }
                    }
                })));
            }
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => self.focus = (self.focus + fields.len() - 1) % fields.len(),
            KeyCode::Tab | KeyCode::Down => self.focus = (self.focus + 1) % fields.len(),
            KeyCode::Up => self.focus = (self.focus + fields.len() - 1) % fields.len(),
            KeyCode::Left | KeyCode::Right | KeyCode::Char(' ') => match field {
                0 => self.save = !self.save,
                1 => self.restore = !self.restore,
                2 => self.focus = fields.len() - 1,
                3 => self.focus = fields.len() - 2,
                _ => {}
            },
            _ => {}
        }
        EventResult::Consumed(None)
    }

    fn render(&mut self, area: Rect, surface: &mut Buffer, cx: &mut Context) {
        let height = (if self.opening.is_some() { 8 } else { 6 }) + if self.leaving.is_some() { 5 } else { 0 } + if self.has_snapshot { 3 } else { 0 };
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
        Block::bordered().title(if self.opening.is_some() { " Switch Project " } else { " Clear Project " }).border_type(border)
            .border_style(theme.get("ui.window")).render(popup, surface);
        let field = self.fields()[self.focus];
        let mut y = popup.y + 1;
        let mut line = |text: &str, style: &str| {
            let text: String = text.chars().take(width.saturating_sub(4) as usize).collect();
            surface.set_string(popup.x + 2, y, &text, theme.get(style));
            y += 1;
        };
        let normal = "ui.text";
        let selected = "ui.menu.selected";
        let rule = "─".repeat(width.saturating_sub(4) as usize);
        if let Some(name) = &self.leaving {
            line(&format!("Leaving: {name}"), "ui.text.focus");
            line("What should happen to the current workspace?", normal);
            line(&format!("{} Save current workspace", if self.save { "(*)" } else { "( )" }), if field == 0 && self.save { selected } else { normal });
            line(&format!("{} Keep previous saved workspace", if !self.save { "(*)" } else { "( )" }), if field == 0 && !self.save { selected } else { normal });
            line(&rule, "ui.window");
        }
        if let Some(opening) = &self.opening {
        line(&format!("Opening: {opening}"), "ui.text.focus");
        if self.has_snapshot {
            line("How should this workspace be opened?", normal);
            line(&format!("{} Restore saved workspace", if self.restore { "(*)" } else { "( )" }), if field == 1 && self.restore { selected } else { normal });
            line(&format!("{} Start with an empty workspace", if !self.restore { "(*)" } else { "( )" }), if field == 1 && !self.restore { selected } else { normal });
        } else {
            line("Start with an empty workspace", normal);
        }
        line(&rule, "ui.window");
        }
        line(if self.opening.is_some() { "  Switch Project" } else { "  Clear Project" }, if field == 2 { selected } else { normal });
        line("  Cancel", if field == 3 { selected } else { normal });
        line("Tab: Next   Left/Right: Choose   Enter: Confirm", normal);
    }
}

const CLEAR_ID: &str = "primer-clear-saved-workspace";

pub struct ClearSavedDialog {
    name: String,
    yes: bool,
    confirm: Option<Box<dyn FnOnce(&mut helix_view::Editor)>>,
}

impl ClearSavedDialog {
    pub fn new(name: String, confirm: impl FnOnce(&mut helix_view::Editor) + 'static) -> Self {
        Self { name, yes: false, confirm: Some(Box::new(confirm)) }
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
                    if let Some(confirm) = confirm { confirm(cx.editor); }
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
        let height = 8;
        if width < 24 || area.height < height { return; }
        let popup = Rect::new(area.x + (area.width - width) / 2, area.y + (area.height - height) / 2, width, height);
        let theme = &cx.editor.theme;
        surface.clear_with(popup, theme.get("ui.background"));
        let border = match cx.editor.config().border_style {
            UiBorderStyle::Square => BorderType::Plain,
            UiBorderStyle::Rounded => BorderType::Rounded,
            UiBorderStyle::Double => BorderType::Double,
        };
        Block::bordered().title(" Clear Saved Workspace ").border_type(border)
            .border_style(theme.get("ui.window")).render(popup, surface);
        let x = popup.x + 2;
        let normal = theme.get("ui.text");
        let selected = theme.get("ui.menu.selected");
        surface.set_stringn(x, popup.y + 1, &format!("Clear saved workspace for {}?", self.name), (width - 4) as usize, normal);
        surface.set_stringn(x, popup.y + 2, "Open buffers and registration remain unchanged.", (width - 4) as usize, normal);
        let center = popup.x + width / 2;
        surface.set_string(center - 8, popup.y + 4, "  No  ", if !self.yes { selected } else { normal });
        surface.set_string(center + 2, popup.y + 4, " Yes ", if self.yes { selected } else { normal });
        surface.set_stringn(x, popup.y + 6, "Left/Right: Choose   Enter: Confirm   Esc: Cancel", (width - 4) as usize, normal);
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
