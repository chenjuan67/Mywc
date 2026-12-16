//! 独立的 VS Code 风格 `keybindings.json` 加载、热重载、`when` 条件求值与命令分发。
//!
//! 配置文件位置由 [`winc_config::keybindings_path`] 决定（便携版为 `data/keybindings.json`，
//! 安装版为 `%APPDATA%\winc\keybindings.json`），支持 JSONC 注释与尾逗号。
//!
//! 匹配规则遵循 VS Code 习惯：
//! - 靠后的规则优先级高于靠前的规则（自底向上匹配第一条满足 `when` 的规则）。
//! - 命令名以 `-` 开头表示取消绑定（屏蔽对应内置快捷键，不拦截其他按键）。

use std::path::PathBuf;
use std::time::{Instant, SystemTime};

use winc_config::Json;
use winc_editor::Command;
use super::vim::command::named_action;
use super::*;
use crate::keymap::{self, Action, KeyCode, Mods, Stroke};

/// 热重载检查节流间隔（避免每次按键都高频 `stat` 磁盘）。
const RELOAD_INTERVAL_MS: u64 = 500;

/// 一条解析后的 `keybindings.json` 规则。
#[derive(Debug, Clone)]
pub(crate) struct UserKeybinding {
    pub stroke: Stroke,
    pub command: String,
    pub remove: bool,
    pub when: Option<WhenExpr>,
    pub args: Option<Json>,
}

/// 独立 `keybindings.json` 的运行时缓存。
#[derive(Debug, Default)]
pub(crate) struct UserKeybindings {
    path: Option<PathBuf>,
    modified: Option<SystemTime>,
    last_check: Option<Instant>,
    pub(crate) entries: Vec<UserKeybinding>,
}

impl UserKeybindings {
    /// 启动时加载一次 `keybindings.json`。
    pub(crate) fn load() -> Self {
        let mut state = Self {
            path: winc_config::keybindings_path(),
            modified: None,
            last_check: None,
            entries: Vec::new(),
        };
        state.reload(true);
        state
    }

    /// 节流检查磁盘上的 `keybindings.json` 是否有修改，有则自动热重载。
    pub(crate) fn maybe_reload(&mut self) {
        let now = Instant::now();
        if let Some(last) = self.last_check
            && now.duration_since(last).as_millis() < u128::from(RELOAD_INTERVAL_MS)
        {
            return;
        }
        self.last_check = Some(now);
        self.reload(false);
    }

    fn reload(&mut self, force: bool) {
        let Some(path) = self.path.as_deref() else {
            return;
        };
        let meta_mtime = std::fs::metadata(path).and_then(|m| m.modified()).ok();
        if !force && meta_mtime == self.modified {
            return;
        }
        self.modified = meta_mtime;
        match std::fs::read_to_string(path) {
            Ok(text) => {
                self.entries = parse_keybindings_jsonc(&text);
            }
            Err(_) => {
                self.entries.clear();
            }
        }
    }
}

/// 解析 JSONC 格式的 `keybindings.json` 文本。
pub(crate) fn parse_keybindings_jsonc(text: &str) -> Vec<UserKeybinding> {
    let Some((Json::Array(items), _)) = Json::parse_jsonc(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in items {
        let Some(obj) = item.as_object() else {
            continue;
        };
        let Some(raw_key) = obj.get("key").and_then(Json::as_str) else {
            continue;
        };
        let Some(raw_cmd) = obj.get("command").and_then(Json::as_str) else {
            continue;
        };
        let Some(stroke) = parse_vscode_stroke(raw_key) else {
            continue;
        };
        let (remove, command) = match raw_cmd.strip_prefix('-') {
            Some(c) => (true, c.trim().to_owned()),
            None => (false, raw_cmd.trim().to_owned()),
        };
        if command.is_empty() {
            continue;
        }
        let when = obj
            .get("when")
            .and_then(Json::as_str)
            .and_then(|w| parse_when(w));
        let args = obj.get("args").cloned();
        out.push(UserKeybinding {
            stroke,
            command,
            remove,
            when,
            args,
        });
    }
    out
}

/// 解析 VS Code 按键字符串（例如 `"alt+h"`, `"ctrl+="`, `"shift+j"`, `"tab"`, `"x"`）。
pub(crate) fn parse_vscode_stroke(spec: &str) -> Option<Stroke> {
    let part = spec.split_whitespace().next()?;
    if part.is_empty() {
        return None;
    }
    let mut mods = Mods::NONE;
    let tokens: Vec<&str> = part.split('+').collect();
    let (mod_tokens, key_token) = if tokens.len() >= 2 && part.ends_with('+') {
        (&tokens[..tokens.len() - 2], "+")
    } else {
        (&tokens[..tokens.len() - 1], *tokens.last()?)
    };

    for &m in mod_tokens {
        match m.to_ascii_lowercase().as_str() {
            "ctrl" | "control" => mods = mods | Mods::CTRL,
            "alt" | "option" => mods = mods | Mods::ALT,
            "shift" => mods = mods | Mods::SHIFT,
            "cmd" | "meta" | "win" | "super" => mods = mods | Mods::META,
            _ => return None,
        }
    }

    let key = match key_token.to_ascii_lowercase().as_str() {
        "tab" => KeyCode::Tab,
        "enter" | "return" => KeyCode::Enter,
        "escape" | "esc" => KeyCode::Escape,
        "backspace" => KeyCode::Backspace,
        "delete" | "del" => KeyCode::Delete,
        "space" => KeyCode::Space,
        "up" => KeyCode::Up,
        "down" => KeyCode::Down,
        "left" => KeyCode::Left,
        "right" => KeyCode::Right,
        "home" => KeyCode::Home,
        "end" => KeyCode::End,
        "pageup" => KeyCode::PageUp,
        "pagedown" => KeyCode::PageDown,
        "equal" | "=" => KeyCode::Char('='),
        "minus" | "-" => KeyCode::Char('-'),
        "plus" | "+" => KeyCode::Char('+'),
        "comma" | "," => KeyCode::Char(','),
        "period" | "." => KeyCode::Char('.'),
        "slash" | "/" => KeyCode::Char('/'),
        "backslash" | "\\" => KeyCode::Char('\\'),
        "bracketleft" | "[" => KeyCode::Char('['),
        "bracketright" | "]" => KeyCode::Char(']'),
        "semicolon" | ";" => KeyCode::Char(';'),
        "quote" | "'" => KeyCode::Char('\''),
        "backquote" | "`" => KeyCode::Char('`'),
        s if s.starts_with('f') && s.len() >= 2 => {
            let n: u8 = s[1..].parse().ok()?;
            if (1..=20).contains(&n) {
                KeyCode::F(n)
            } else {
                return None;
            }
        }
        s if s.chars().count() == 1 => {
            let ch = s.chars().next()?;
            KeyCode::Char(ch.to_ascii_lowercase())
        }
        _ => return None,
    };

    Some(Stroke { key, mods })
}

/// 编译后的 `when` 布尔表达式抽象语法树。
#[derive(Debug, Clone)]
pub(crate) enum WhenExpr {
    Or(Box<WhenExpr>, Box<WhenExpr>),
    And(Box<WhenExpr>, Box<WhenExpr>),
    Not(Box<WhenExpr>),
    Eq(String, String),
    Ne(String, String),
    Var(String),
}

pub(crate) fn parse_when(input: &str) -> Option<WhenExpr> {
    let tokens = tokenize_when(input);
    if tokens.is_empty() {
        return None;
    }
    let mut pos = 0;
    parse_or(&tokens, &mut pos)
}

#[derive(Debug, PartialEq, Eq)]
enum Token {
    Or,
    And,
    Not,
    Eq,
    Ne,
    LParen,
    RParen,
    Str(String),
    Ident(String),
}

fn tokenize_when(input: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if i + 1 < bytes.len() {
            match &bytes[i..i + 2] {
                b"||" => {
                    out.push(Token::Or);
                    i += 2;
                    continue;
                }
                b"&&" => {
                    out.push(Token::And);
                    i += 2;
                    continue;
                }
                b"==" => {
                    out.push(Token::Eq);
                    i += 2;
                    continue;
                }
                b"!=" => {
                    out.push(Token::Ne);
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        match b {
            b'!' => {
                out.push(Token::Not);
                i += 1;
            }
            b'(' => {
                out.push(Token::LParen);
                i += 1;
            }
            b')' => {
                out.push(Token::RParen);
                i += 1;
            }
            b'\'' | b'"' => {
                let quote = b;
                i += 1;
                let start = i;
                while i < bytes.len() && bytes[i] != quote {
                    i += 1;
                }
                let text = String::from_utf8_lossy(&bytes[start..i]).into_owned();
                if i < bytes.len() {
                    i += 1;
                }
                out.push(Token::Str(text));
            }
            _ => {
                let start = i;
                while i < bytes.len() {
                    let c = bytes[i];
                    if c.is_ascii_whitespace()
                        || matches!(c, b'!' | b'&' | b'|' | b'=' | b'(' | b')')
                    {
                        break;
                    }
                    i += 1;
                }
                let ident = String::from_utf8_lossy(&bytes[start..i]).into_owned();
                out.push(Token::Ident(ident));
            }
        }
    }
    out
}

fn parse_or(tokens: &[Token], pos: &mut usize) -> Option<WhenExpr> {
    let mut lhs = parse_and(tokens, pos)?;
    while tokens.get(*pos) == Some(&Token::Or) {
        *pos += 1;
        let rhs = parse_and(tokens, pos)?;
        lhs = WhenExpr::Or(Box::new(lhs), Box::new(rhs));
    }
    Some(lhs)
}

fn parse_and(tokens: &[Token], pos: &mut usize) -> Option<WhenExpr> {
    let mut lhs = parse_unary(tokens, pos)?;
    while tokens.get(*pos) == Some(&Token::And) {
        *pos += 1;
        let rhs = parse_unary(tokens, pos)?;
        lhs = WhenExpr::And(Box::new(lhs), Box::new(rhs));
    }
    Some(lhs)
}

fn parse_unary(tokens: &[Token], pos: &mut usize) -> Option<WhenExpr> {
    if tokens.get(*pos) == Some(&Token::Not) {
        *pos += 1;
        let inner = parse_unary(tokens, pos)?;
        return Some(WhenExpr::Not(Box::new(inner)));
    }
    parse_primary(tokens, pos)
}

fn parse_primary(tokens: &[Token], pos: &mut usize) -> Option<WhenExpr> {
    match tokens.get(*pos)? {
        Token::LParen => {
            *pos += 1;
            let inner = parse_or(tokens, pos)?;
            if tokens.get(*pos) == Some(&Token::RParen) {
                *pos += 1;
            }
            Some(inner)
        }
        Token::Ident(name) => {
            let name = name.clone();
            *pos += 1;
            if matches!(tokens.get(*pos), Some(Token::Eq | Token::Ne)) {
                let is_eq = tokens.get(*pos) == Some(&Token::Eq);
                *pos += 1;
                let rhs = match tokens.get(*pos)? {
                    Token::Str(s) | Token::Ident(s) => {
                        *pos += 1;
                        s.clone()
                    }
                    _ => return None,
                };
                if is_eq {
                    Some(WhenExpr::Eq(name, rhs))
                } else {
                    Some(WhenExpr::Ne(name, rhs))
                }
            } else {
                Some(WhenExpr::Var(name))
            }
        }
        _ => None,
    }
}

impl App {
    /// 检查当前按键是否命中 `keybindings.json` 中的 `-command`（取消内置绑定）或正向命令。
    ///
    /// 返回 `(handled, blocked_actions)`：
    /// - 若 `handled == true`，说明已执行正向命令并消费该按键。
    /// - 否则调用方应在 `blocked_actions` 不为空时阻止对应内置 `Action`。
    pub(in crate::app) fn dispatch_user_keybinding(
        &mut self,
        stroke: Stroke,
    ) -> (bool, Vec<Action>) {
        self.user_keybindings.maybe_reload();
        if self.user_keybindings.entries.is_empty() {
            return (false, Vec::new());
        }

        // 先收集匹配本键与当前上下文的移除命令（`-command`）。
        let mut blocked_actions = Vec::new();
        for entry in &self.user_keybindings.entries {
            if entry.remove
                && entry.stroke == stroke
                && entry.when.as_ref().is_none_or(|w| self.eval_when(w))
                && let Some(action) = vscode_to_builtin_action(&entry.command)
            {
                blocked_actions.push(action);
            }
        }

        // VS Code 规则：靠后的正向规则优先级更高，自底向上找第一条满足 `when` 的规则。
        let matched = self
            .user_keybindings
            .entries
            .iter()
            .rev()
            .find(|entry| {
                !entry.remove
                    && entry.stroke == stroke
                    && entry.when.as_ref().is_none_or(|w| self.eval_when(w))
            })
            .map(|e| (e.command.clone(), e.args.clone()));

        let Some((command, args)) = matched else {
            return (false, blocked_actions);
        };

        let handled = self.execute_vscode_keybinding(&command, args.as_ref());
        (handled, blocked_actions)
    }

    /// 求值 VS Code `when` 表达式。
    fn eval_when(&self, expr: &WhenExpr) -> bool {
        match expr {
            WhenExpr::Or(a, b) => self.eval_when(a) || self.eval_when(b),
            WhenExpr::And(a, b) => self.eval_when(a) && self.eval_when(b),
            WhenExpr::Not(a) => !self.eval_when(a),
            WhenExpr::Var(name) => self.when_var(name),
            WhenExpr::Eq(name, val) => self.when_str(name).as_deref() == Some(val.as_str()),
            WhenExpr::Ne(name, val) => self.when_str(name).as_deref() != Some(val.as_str()),
        }
    }

    fn when_str(&self, name: &str) -> Option<String> {
        match name {
            "vim.mode" => self.vim_mode_name().map(str::to_owned),
            _ => None,
        }
    }

    fn when_var(&self, name: &str) -> bool {
        match name {
            "true" => true,
            "false" => false,
            "editorFocus" => self.focus == Focus::Editor,
            "editorTextFocus" | "editableEditorFocus" => {
                self.focus == Focus::Editor
                    && self.editor.active.is_some()
                    && !self.overlays.picker.open
                    && self.overlays.form_dialog.is_none()
                    && self.overlays.plugin_input.is_none()
                    && !self.settings.open
                    && !self.lsp_renaming()
            }
            "editorReadonly" => self
                .editor
                .active()
                .is_some_and(|d| d.readonly_reason().is_some()),
            "terminalFocus" => self.focus == Focus::Terminal,
            "explorerViewletVisible" | "sideBarVisible" => self.sidebar_shown() > 0.0,
            "filesExplorerFocus" => self.focus == Focus::Tree,
            "inQuickOpen" | "inFilesPicker" => self.overlays.picker.open,
            "suggestWidgetVisible" => self.hits.suggest_card.is_some(),
            "renameInputVisible" => self.name_input_holds_focus() || self.lsp_renaming(),
            "inputFocus" => self.is_input_focused(),
            "inDebugRepl" => false,
            "vim.active" => self.vim.is_some(),
            _ if name.starts_with("vim.use<") => true,
            _ => false,
        }
    }

    fn is_input_focused(&self) -> bool {
        self.name_input_holds_focus()
            || self.lsp_renaming()
            || self.overlays.form_dialog.is_some()
            || self.overlays.plugin_input.is_some()
            || matches!(
                self.focus,
                Focus::TreeFilter
                    | Focus::Search
                    | Focus::Replace
                    | Focus::Prompt
                    | Focus::Picker
                    | Focus::SearchDialog
                    | Focus::SearchMask
                    | Focus::GlobalQuery
                    | Focus::GlobalReplace
                    | Focus::GlobalInclude
                    | Focus::GlobalExclude
                    | Focus::CommitMessage
                    | Focus::LogFilter
                    | Focus::LogBranchSearch
                    | Focus::TerminalFind
                    | Focus::TerminalRename
                    | Focus::TabRename
                    | Focus::KeySearch
                    | Focus::SettingsSearch
                    | Focus::PluginSearch
            )
    }

    /// 执行解析出的 VS Code 命令（含 `args` 与 `runCommands`）。
    fn execute_vscode_keybinding(&mut self, command: &str, args: Option<&Json>) -> bool {
        match command {
            "runCommands" => {
                let Some(cmds) = args
                    .and_then(|a| a.as_object())
                    .and_then(|o| o.get("commands"))
                    .and_then(|v| match v {
                        Json::Array(arr) => Some(arr),
                        _ => None,
                    })
                else {
                    return false;
                };
                let mut any = false;
                for item in cmds {
                    match item {
                        Json::String(s) => {
                            any |= self.execute_vscode_keybinding(s, None);
                        }
                        Json::Object(o) => {
                            if let Some(sub) = o.get("command").and_then(Json::as_str) {
                                any |= self.execute_vscode_keybinding(sub, o.get("args"));
                            }
                        }
                        _ => {}
                    }
                }
                any
            }
            // 编辑区 & 全局窗口
            "workbench.action.focusLeftGroup" => self.run_action(Action::PreviousPane),
            "workbench.action.focusRightGroup" => self.run_action(Action::NextPane),
            "workbench.action.toggleSidebarVisibility" => {
                self.toggle_sidebar();
                true
            }
            "workbench.action.quickOpen" => self.run_action(Action::QuickOpen),
            "workbench.action.closeActiveEditor" => self.run_action(Action::CloseTab),
            "editor.action.addSelectionToNextFindMatch" => {
                self.run_action(Action::AddNextOccurrence)
            }
            "editor.action.fontZoomIn" => {
                self.step_font_size_in(false, Some(true));
                true
            }
            "editor.action.fontZoomOut" => {
                self.step_font_size_in(false, Some(false));
                true
            }
            // 终端缩放、分屏、切换与发送序列
            "workbench.action.terminal.fontZoomIn" => {
                self.step_font_size_in(true, Some(true));
                true
            }
            "workbench.action.terminal.fontZoomOut" => {
                self.step_font_size_in(true, Some(false));
                true
            }
            "workbench.action.terminal.fontZoomReset" => {
                self.step_font_size_in(true, None);
                true
            }
            "workbench.action.terminal.split" => {
                self.split_terminal();
                true
            }
            "workbench.action.terminal.new" => {
                self.new_terminal_tab();
                true
            }
            "workbench.action.terminal.focusNextPane" => {
                self.cycle_terminal_pane(true);
                true
            }
            "workbench.action.terminal.focusPreviousPane" => {
                self.cycle_terminal_pane(false);
                true
            }
            "workbench.action.terminal.focusNext" => {
                self.cycle_terminal_tab(true);
                true
            }
            "workbench.action.terminal.focusPrevious" => {
                self.cycle_terminal_tab(false);
                true
            }
            "workbench.action.terminal.sendSequence" => {
                let Some(text) = args
                    .and_then(|a| a.as_object())
                    .and_then(|o| o.get("text"))
                    .and_then(Json::as_str)
                else {
                    return false;
                };
                if let Some(tab) = self.terminal.tab() {
                    let id = tab.id;
                    self.terminal.write_input(id, text.as_bytes());
                    return true;
                }
                false
            }
            // 补全与 QuickOpen
            "selectNextSuggestion" => self.suggest_select_next(),
            "workbench.action.quickOpenSelectNext" => {
                if self.overlays.picker.open {
                    self.picker_move(true);
                    true
                } else {
                    false
                }
            }
            // 文件树导航与操作
            "list.focusDown" => self.tree_move_selection(1),
            "list.focusUp" => self.tree_move_selection(-1),
            "list.select" => {
                if self.overlays.picker.open {
                    self.picker_accept();
                    true
                } else if self.focus == Focus::Tree {
                    self.open_selected(false);
                    true
                } else {
                    false
                }
            }
            "explorer.newFile" => {
                if self.focus == Focus::Tree {
                    self.start_new_entry(false);
                    true
                } else {
                    false
                }
            }
            "explorer.newFolder" => {
                if self.focus == Focus::Tree {
                    self.start_new_entry(true);
                    true
                } else {
                    false
                }
            }
            "deleteFile" => {
                if self.focus == Focus::Tree {
                    let paths = self.tree_targets();
                    if !paths.is_empty() {
                        self.ask_delete_all(paths, false);
                        return true;
                    }
                }
                false
            }
            "renameFile" => {
                if self.focus == Focus::Tree
                    && let Some(path) = self.shortcut_target()
                {
                    self.start_rename(&path);
                    return true;
                }
                false
            }
            "filesExplorer.copy" => {
                if self.focus == Focus::Tree {
                    let paths = self.tree_targets();
                    if !paths.is_empty() {
                        self.copy_entries(&paths);
                        return true;
                    }
                }
                false
            }
            "filesExplorer.paste" => {
                if self.focus == Focus::Tree {
                    self.paste_into_tree();
                    true
                } else {
                    false
                }
            }
            // 光标按指定方向和步数移动
            "cursorMove" => self.run_cursor_move(args),
            other => {
                if let Some(action) = named_action(other) {
                    self.run_action(action)
                } else if let Some(action) = vscode_to_builtin_action(other) {
                    self.run_action(action)
                } else {
                    false
                }
            }
        }
    }

    fn tree_move_selection(&mut self, delta: isize) -> bool {
        if self.focus == Focus::Tree {
            let Some(ws) = &mut self.editor.workspace else {
                return false;
            };
            let count = ws.rows().len();
            if count == 0 {
                return true;
            }
            let cur = ws.selected.unwrap_or(0).min(count - 1);
            let next = if delta >= 0 {
                (cur + delta as usize).min(count - 1)
            } else {
                cur.saturating_sub((-delta) as usize)
            };
            ws.select(Some(next));
            self.scroll_tree_to(next, false);
            self.request_redraw();
            return true;
        }
        false
    }

    fn run_cursor_move(&mut self, args: Option<&Json>) -> bool {
        if self.focus != Focus::Editor {
            return false;
        }
        let obj = args.and_then(|a| a.as_object());
        let to = obj.and_then(|o| o.get("to")).and_then(Json::as_str);
        let value = obj
            .and_then(|o| o.get("value"))
            .and_then(Json::as_number)
            .map(|n| n.max(1.0).round() as usize)
            .unwrap_or(1);
        let cmd = match to {
            Some("down") => Command::MoveDown { extend: false },
            Some("up") => Command::MoveUp { extend: false },
            Some("left") => Command::MoveLeft {
                word: false,
                extend: false,
            },
            Some("right") => Command::MoveRight {
                word: false,
                extend: false,
            },
            _ => return false,
        };
        for _ in 0..value {
            self.run(cmd.clone());
        }
        true
    }
}

fn vscode_to_builtin_action(id: &str) -> Option<Action> {
    keymap::import::ids::from_vscode(id).into_iter().next()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_vscode_keybindings_jsonc_with_comments_and_trailing_commas() {
        let jsonc = r#"[
            {
                "key": "alt+h",
                "command": "workbench.action.focusLeftGroup",
                "when": "editorTextFocus",
            },
            // comment
            {
                "key": "ctrl+=",
                "command": "workbench.action.terminal.fontZoomIn",
                "when": "terminalFocus",
            },
            {
                "key": "ctrl+q",
                "command": "-workbench.action.quickOpenView",
            },
            {
                "key": "alt+c",
                "command": "workbench.action.terminal.sendSequence",
                "args": { "text": "\u0003" },
                "when": "terminalFocus",
            }
        ]"#;
        let entries = parse_keybindings_jsonc(jsonc);
        assert_eq!(entries.len(), 4);
        assert_eq!(entries[0].stroke, Stroke { key: KeyCode::Char('h'), mods: Mods::ALT });
        assert_eq!(entries[1].stroke, Stroke { key: KeyCode::Char('='), mods: Mods::CTRL });
        assert!(entries[2].remove);
        assert_eq!(entries[2].command, "workbench.action.quickOpenView");
        assert_eq!(
            entries[3]
                .args
                .as_ref()
                .and_then(|a| a.as_object())
                .and_then(|o| o.get("text"))
                .and_then(Json::as_str),
            Some("\u{0003}")
        );
    }

    #[test]
    fn parses_when_boolean_expressions() {
        assert!(parse_when("explorerViewletVisible && filesExplorerFocus && !inputFocus && !renameInputVisible").is_some());
        assert!(parse_when("editorTextFocus && vim.active && vim.mode == 'CommandlineInProgress'").is_some());
        assert!(parse_when("!terminalFocus").is_some());
    }
}
