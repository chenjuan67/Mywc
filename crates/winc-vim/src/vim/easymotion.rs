//! EasyMotion：在当前可见行中按字符、词首/词尾或行首生成单/双字符跳转标记并快速跳转。
//!
//! 当 `Shared::easymotion.enabled` 开启时，在普通或可视模式下输入 `<Leader><Leader>` 后接动作键
//! （`s`、`f`、`F`、`t`、`T`、`w`、`b`、`e`、`ge`、`j`、`k`）即可触发 EasyMotion。

use winc_core::Lines;

use super::{Shared, Vim};
use crate::command::Mode;
use crate::host::Host;
use crate::key::{Code, Key, Named};
use crate::text;

/// EasyMotion 默认使用的跳转按键顺序。
pub const DEFAULT_EASYMOTION_KEYS: &str = "asdghklqwertyuiopzxcvbnmfj;";

/// EasyMotion 配置。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EasyMotionConfig {
    /// 是否启用 EasyMotion。
    pub enabled: bool,
    /// 跳转标记使用的按键集合（按优先级排列）。
    pub keys: String,
}

impl Default for EasyMotionConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            keys: DEFAULT_EASYMOTION_KEYS.to_owned(),
        }
    }
}

/// 单个 EasyMotion 跳转标记。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EasyMotionMarker {
    /// 跳转目标在文档中的字符偏移。
    pub pos: usize,
    /// 当前仍需输入的标记文本（1 或 2 个字符）。
    pub label: String,
    /// 该标记是否为双字符标记（用于区分单字符与双字符配色）。
    pub two_char: bool,
}

/// EasyMotion 当前所处的阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EasyMotionPhase {
    /// 等待用户输入要查找的字符（`s` / `f` / `F` / `t` / `T`）。
    AwaitingChar,
    /// 已在屏幕上显示标记，等待用户输入标记按键。
    AwaitingLabel,
}

/// EasyMotion 动作种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    /// 可见区域内任意位置的单字符查找（`s`）。
    CharAnywhere,
    /// 光标之后的单字符查找（`f`）。
    CharForward,
    /// 光标之前的单字符查找（`F`）。
    CharBackward,
    /// 光标之后的单字符前一位（`t`）。
    TillForward,
    /// 光标之前的单字符后一位（`T`）。
    TillBackward,
    /// 光标之后的词首（`w`）。
    WordForward,
    /// 光标之前的词首（`b`）。
    WordBackward,
    /// 光标之后的词尾（`e`）。
    WordEndForward,
    /// 光标之前的词尾（`ge`）。
    WordEndBackward,
    /// 光标之下的行首非空白（`j`）。
    LineDown,
    /// 光标之上的行首非空白（`k`）。
    LineUp,
}

/// 进行中的 EasyMotion 状态。
#[derive(Debug, Clone)]
pub(super) struct State {
    kind: Kind,
    phase: EasyMotionPhase,
    markers: Vec<EasyMotionMarker>,
}

/// 提取去重后的合法跳转按键列表。
fn label_keys(raw: &str) -> Vec<char> {
    let source = if raw.is_empty() {
        DEFAULT_EASYMOTION_KEYS
    } else {
        raw
    };
    let mut keys = Vec::new();
    for c in source.chars() {
        if !c.is_control() && !keys.contains(&c) {
            keys.push(c);
        }
    }
    if keys.is_empty() {
        keys.extend(DEFAULT_EASYMOTION_KEYS.chars());
    }
    keys
}

/// 为按优先级排序的 `targets` 分配单字符或双字符标记。
///
/// 当目标数量不超过可用按键数时，全部使用单字符标记；否则保留尽可能少的前缀键用于双字符标记，
/// 让离光标最近的目标优先获得单字符标记。
fn assign_labels(targets: &[usize], keys: &[char]) -> Vec<EasyMotionMarker> {
    if targets.is_empty() || keys.is_empty() {
        return Vec::new();
    }
    let k = keys.len();
    let n = targets.len();
    if n <= k {
        return targets
            .iter()
            .zip(keys.iter())
            .map(|(&pos, &ch)| EasyMotionMarker {
                pos,
                label: ch.to_string(),
                two_char: false,
            })
            .collect();
    }
    // 计算所需前缀键数量 p：满足 (k - p) + p * k >= n。
    let mut p = 1usize;
    while p < k && (k - p) + p * k < n {
        p += 1;
    }
    let single_count = k - p;
    let mut markers = Vec::with_capacity(n.min(single_count + p * k));
    for (&pos, &ch) in targets.iter().zip(keys.iter().take(single_count)) {
        markers.push(EasyMotionMarker {
            pos,
            label: ch.to_string(),
            two_char: false,
        });
    }
    let mut idx = single_count;
    'outer: for &first in keys.iter().skip(single_count) {
        for &second in keys.iter() {
            let Some(&pos) = targets.get(idx) else {
                break 'outer;
            };
            let mut label = String::with_capacity(first.len_utf8() + second.len_utf8());
            label.push(first);
            label.push(second);
            markers.push(EasyMotionMarker {
                pos,
                label,
                two_char: true,
            });
            idx += 1;
        }
    }
    markers
}

/// 字符分类，用于词首/词尾检测（0 = 空白，1 = 标识符/字母数字，2 = 标点）。
fn char_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

/// 收集可见行中符合 `kind`（及可选目标字符 `needle`）的所有候选跳转位置，并按离光标的距离排序。
fn collect_targets(
    host: &impl Host,
    cursor: usize,
    kind: Kind,
    needle: Option<char>,
    ignore_case: bool,
    smart_case: bool,
) -> Vec<usize> {
    let text = host.text();
    let line_count = text.line_count();
    if line_count == 0 {
        return Vec::new();
    }
    let visible = host.visible_lines();
    let start_line = visible.start.min(line_count - 1);
    let end_line = visible.end.min(line_count).max(start_line + 1);

    let effective_ignore_case =
        ignore_case && !(smart_case && needle.is_some_and(char::is_uppercase));
    let char_matches = |c: char, target: char| -> bool {
        if effective_ignore_case {
            c.to_lowercase().eq(target.to_lowercase())
        } else {
            c == target
        }
    };

    let mut targets = Vec::new();
    let cursor_line = text::line_of(text, cursor);

    match kind {
        Kind::LineDown | Kind::LineUp => {
            for line in start_line..end_line {
                if kind == Kind::LineDown && line <= cursor_line {
                    continue;
                }
                if kind == Kind::LineUp && line >= cursor_line {
                    continue;
                }
                targets.push(text::first_non_blank(text, line));
            }
        }
        Kind::CharAnywhere
        | Kind::CharForward
        | Kind::CharBackward
        | Kind::TillForward
        | Kind::TillBackward => {
            let Some(needle) = needle else {
                return Vec::new();
            };
            for line in start_line..end_line {
                let line_start = text.line_start(line);
                let content: Vec<char> = text.line_content(line).slice().chars().collect();
                for (col, &ch) in content.iter().enumerate() {
                    if !char_matches(ch, needle) {
                        continue;
                    }
                    let match_pos = line_start + col;
                    match kind {
                        Kind::CharAnywhere => {
                            if match_pos != cursor {
                                targets.push(match_pos);
                            }
                        }
                        Kind::CharForward => {
                            if match_pos > cursor {
                                targets.push(match_pos);
                            }
                        }
                        Kind::CharBackward => {
                            if match_pos < cursor {
                                targets.push(match_pos);
                            }
                        }
                        Kind::TillForward => {
                            if match_pos > cursor + 1 && col > 0 {
                                targets.push(match_pos - 1);
                            }
                        }
                        Kind::TillBackward => {
                            if match_pos + 1 < cursor && col + 1 < content.len() {
                                targets.push(match_pos + 1);
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
        Kind::WordForward | Kind::WordBackward => {
            for line in start_line..end_line {
                let line_start = text.line_start(line);
                let content: Vec<char> = text.line_content(line).slice().chars().collect();
                let mut prev_class = 0u8;
                for (col, &ch) in content.iter().enumerate() {
                    let cls = char_class(ch);
                    if cls != 0 && cls != prev_class {
                        let pos = line_start + col;
                        let keep = match kind {
                            Kind::WordForward => pos > cursor,
                            Kind::WordBackward => pos < cursor,
                            _ => false,
                        };
                        if keep {
                            targets.push(pos);
                        }
                    }
                    prev_class = cls;
                }
            }
        }
        Kind::WordEndForward | Kind::WordEndBackward => {
            for line in start_line..end_line {
                let line_start = text.line_start(line);
                let content: Vec<char> = text.line_content(line).slice().chars().collect();
                for (col, &ch) in content.iter().enumerate() {
                    let cls = char_class(ch);
                    if cls == 0 {
                        continue;
                    }
                    let next_cls = content.get(col + 1).map_or(0, |&c| char_class(c));
                    if next_cls != cls {
                        let pos = line_start + col;
                        let keep = match kind {
                            Kind::WordEndForward => pos > cursor,
                            Kind::WordEndBackward => pos < cursor,
                            _ => false,
                        };
                        if keep {
                            targets.push(pos);
                        }
                    }
                }
            }
        }
    }

    targets.sort_by_key(|&pos| (pos.abs_diff(cursor), pos));
    targets.dedup();
    targets
}

impl Vim {
    /// 当前是否处于 EasyMotion 状态；是时返回当前阶段。
    pub fn easymotion_phase(&self) -> Option<EasyMotionPhase> {
        self.easymotion.as_ref().map(|state| state.phase)
    }

    /// 返回当前显示的 EasyMotion 跳转标记列表。
    pub fn easymotion_markers(&self) -> &[EasyMotionMarker] {
        self.easymotion
            .as_ref()
            .map_or(&[], |state| state.markers.as_slice())
    }

    /// 是否正在等待 `<Leader><Leader>` 后的 EasyMotion 动作键。
    pub(super) fn awaits_easymotion_prefix(&self) -> bool {
        !self.em_prefix.is_empty()
    }

    /// 取消进行中的 EasyMotion 状态及前缀缓存。
    pub(super) fn cancel_easymotion(&mut self) {
        self.easymotion = None;
        self.em_prefix.clear();
    }

    /// 启动 EasyMotion 动作 `kind`。
    pub(super) fn start_easymotion(&mut self, shared: &Shared, host: &mut impl Host, kind: Kind) {
        self.em_prefix.clear();
        match kind {
            Kind::CharAnywhere
            | Kind::CharForward
            | Kind::CharBackward
            | Kind::TillForward
            | Kind::TillBackward => {
                self.easymotion = Some(State {
                    kind,
                    phase: EasyMotionPhase::AwaitingChar,
                    markers: Vec::new(),
                });
            }
            _ => {
                let cursor = self.caret(host);
                let targets = collect_targets(
                    host,
                    cursor,
                    kind,
                    None,
                    shared.ignore_case,
                    shared.smart_case,
                );
                let keys = label_keys(&shared.easymotion.keys);
                let markers = assign_labels(&targets, &keys);
                if markers.len() == 1 {
                    let target = markers[0].pos;
                    self.finish_easymotion_jump(host, target);
                } else if !markers.is_empty() {
                    self.easymotion = Some(State {
                        kind,
                        phase: EasyMotionPhase::AwaitingLabel,
                        markers,
                    });
                }
            }
        }
    }

    /// 在 EasyMotion 激活期间处理按键 `key`。
    pub(super) fn easymotion_key(
        &mut self,
        shared: &Shared,
        host: &mut impl Host,
        key: Key,
    ) -> bool {
        let Some(mut state) = self.easymotion.take() else {
            return false;
        };
        if key == Key::named(Named::Esc) || key == Key::ctrl('c') {
            return true;
        }
        let Some(ch) = key.as_char() else {
            // 非字符键取消 EasyMotion。
            return true;
        };
        match state.phase {
            EasyMotionPhase::AwaitingChar => {
                let cursor = self.caret(host);
                let targets = collect_targets(
                    host,
                    cursor,
                    state.kind,
                    Some(ch),
                    shared.ignore_case,
                    shared.smart_case,
                );
                let keys = label_keys(&shared.easymotion.keys);
                let markers = assign_labels(&targets, &keys);
                if markers.len() == 1 {
                    let target = markers[0].pos;
                    self.finish_easymotion_jump(host, target);
                } else if !markers.is_empty() {
                    state.phase = EasyMotionPhase::AwaitingLabel;
                    state.markers = markers;
                    self.easymotion = Some(state);
                }
            }
            EasyMotionPhase::AwaitingLabel => {
                let mut narrowed = Vec::new();
                for marker in state.markers {
                    let mut chars = marker.label.chars();
                    if chars.next() == Some(ch) {
                        let rest: String = chars.collect();
                        if rest.is_empty() {
                            self.finish_easymotion_jump(host, marker.pos);
                            return true;
                        }
                        narrowed.push(EasyMotionMarker {
                            pos: marker.pos,
                            label: rest,
                            two_char: marker.two_char,
                        });
                    }
                }
                if narrowed.len() == 1 {
                    let target = narrowed[0].pos;
                    self.finish_easymotion_jump(host, target);
                } else if !narrowed.is_empty() {
                    state.markers = narrowed;
                    self.easymotion = Some(state);
                }
            }
        }
        true
    }

    /// 执行 EasyMotion 跳转：普通模式下记录跳转并移动光标，可视模式下扩展选区。
    fn finish_easymotion_jump(&mut self, host: &mut impl Host, target: usize) {
        let before = self.caret(host);
        if self.visual.is_none() {
            host.record_jump(before);
        }
        self.settle(host, target);
    }

    /// 尝试在 `key_raw` 中识别 `<Leader><Leader><motion>` 触发序列；已消费按键时返回真。
    pub(super) fn try_easymotion_trigger(
        &mut self,
        shared: &mut Shared,
        host: &mut impl Host,
        key: Key,
    ) -> bool {
        if !shared.easymotion.enabled
            || self.mode == Mode::Insert
            || shared.leader.is_empty()
            || !self.parser.at_start()
            || self.parser.is_operator_pending()
        {
            return false;
        }
        let mut double_leader = Vec::with_capacity(shared.leader.len() * 2);
        double_leader.extend_from_slice(&shared.leader);
        double_leader.extend_from_slice(&shared.leader);
        let dlen = double_leader.len();

        if self.em_prefix.is_empty() {
            if key != double_leader[0] {
                return false;
            }
            self.em_prefix.push(key);
            return true;
        }

        if key == Key::named(Named::Esc) || key == Key::ctrl('c') {
            self.em_prefix.clear();
            return true;
        }

        if self.em_prefix.len() < dlen {
            if key == double_leader[self.em_prefix.len()] {
                self.em_prefix.push(key);
                return true;
            }
            // 前缀不匹配 `<Leader><Leader>`：把已缓存的按键连同当前按键原样交给解析器。
            let mut buffered = std::mem::take(&mut self.em_prefix);
            buffered.push(key);
            for k in buffered {
                self.key_raw_after_em(shared, host, k);
            }
            return true;
        }

        // 已经匹配了 `<Leader><Leader>`，检查动作键。
        if self.em_prefix.len() == dlen {
            let kind = match key.code() {
                Code::Char('s') if key.mods().is_empty() => Some(Kind::CharAnywhere),
                Code::Char('f') if key.mods().is_empty() => Some(Kind::CharForward),
                Code::Char('F') if key.mods().is_empty() => Some(Kind::CharBackward),
                Code::Char('t') if key.mods().is_empty() => Some(Kind::TillForward),
                Code::Char('T') if key.mods().is_empty() => Some(Kind::TillBackward),
                Code::Char('w') if key.mods().is_empty() => Some(Kind::WordForward),
                Code::Char('b') if key.mods().is_empty() => Some(Kind::WordBackward),
                Code::Char('e') if key.mods().is_empty() => Some(Kind::WordEndForward),
                Code::Char('j') if key.mods().is_empty() => Some(Kind::LineDown),
                Code::Char('k') if key.mods().is_empty() => Some(Kind::LineUp),
                Code::Char('g') if key.mods().is_empty() => {
                    self.em_prefix.push(key);
                    return true;
                }
                _ => None,
            };
            if let Some(kind) = kind {
                self.start_easymotion(shared, host, kind);
                return true;
            }
            self.em_prefix.clear();
            return true;
        }

        // `<Leader><Leader>g` 后等待 `e`。
        if key == Key::char('e') {
            self.start_easymotion(shared, host, Kind::WordEndBackward);
        } else {
            self.em_prefix.clear();
        }
        true
    }

    /// 前缀超时时把尚未凑齐 `<Leader><Leader>` 的按键交给普通解析器。
    pub(super) fn easymotion_prefix_timeout(&mut self, shared: &mut Shared, host: &mut impl Host) {
        if self.em_prefix.is_empty() {
            return;
        }
        let dlen = shared.leader.len() * 2;
        if self.em_prefix.len() < dlen {
            let buffered = std::mem::take(&mut self.em_prefix);
            for k in buffered {
                self.key_raw_after_em(shared, host, k);
            }
        }
    }
}
