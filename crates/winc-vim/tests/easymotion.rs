//! EasyMotion、复合映射与用户 VSCodeVim 映射组合的集成测试。

mod common;

use common::{TestHost, feed};
use winc_vim::{
    AppCommand, EasyMotionConfig, EasyMotionPhase, Host, Mapped, Mapping, Mode, Shared, Vim,
    notation,
};

struct Session {
    host: TestHost,
    vim: Vim,
    shared: Shared,
}

impl Session {
    fn new(text: &str) -> Self {
        Self {
            host: TestHost::new(text),
            vim: Vim::default(),
            shared: Shared::default(),
        }
    }

    fn keys(&mut self, keys: &str) {
        feed(&mut self.vim, &mut self.shared, &mut self.host, keys);
    }

    fn caret(&self) -> usize {
        self.vim.caret(&self.host)
    }

    fn text(&self) -> String {
        self.host.text().to_string()
    }
}

fn key_map(mode: Mode, keys: &str, to: &str, remap: bool) -> Mapping {
    Mapping {
        mode,
        keys: notation::parse(keys),
        to: Mapped::Keys(notation::parse(to)),
        remap,
    }
}

#[test]
fn easymotion_char_anywhere_jumps_and_supports_two_char_narrowing() {
    let mut s = Session::new("alpha beta gamma delta\napple apricot avocado\n");
    s.shared.leader = notation::parse("<Space>");
    s.shared.easymotion = EasyMotionConfig {
        enabled: true,
        keys: "jk".to_owned(),
    };
    s.shared.set_mappings(vec![key_map(
        Mode::Normal,
        "<Space>f",
        "<Space><Space>s",
        false,
    )]);

    // 触发 <leader>f -> <leader><leader>s，进入等待目标字符阶段。
    s.keys("<Space>f");
    assert_eq!(s.vim.easymotion_phase(), Some(EasyMotionPhase::AwaitingChar));

    // 查找字母 'a'（多于 2 个，自动生成双字符标记）。
    s.keys("a");
    assert_eq!(
        s.vim.easymotion_phase(),
        Some(EasyMotionPhase::AwaitingLabel)
    );
    let markers = s.vim.easymotion_markers().to_vec();
    assert!(markers.len() >= 3);
    let target_marker = markers.iter().find(|m| m.two_char).expect("应有双字符标记");
    let expected_pos = target_marker.pos;
    let label = target_marker.label.clone();

    // 依次输入双字符标记，应精准跳转并结束 EasyMotion。
    s.keys(&label);
    assert_eq!(s.vim.easymotion_phase(), None);
    assert_eq!(s.caret(), expected_pos);
}

#[test]
fn easymotion_word_motions_in_normal_and_visual_modes() {
    let mut s = Session::new("one two three four\n");
    s.shared.leader = notation::parse("<Space>");
    s.shared.easymotion = EasyMotionConfig {
        enabled: true,
        keys: "jkluiophnmvc,asdfgwer".to_owned(),
    };
    s.shared.set_mappings(vec![
        key_map(Mode::Normal, "<Space>,", "<Space><Space>w", false),
        key_map(Mode::Normal, "<Space>i", "<Space><Space>b", false),
        key_map(Mode::Visual, "<Space>,", "<Space><Space>e", true),
    ]);

    // 普通模式 <leader>, 跳到词首（离光标最近的词 "two" 应得到第一个标记 'j'）。
    s.keys("<Space>,");
    assert_eq!(
        s.vim.easymotion_phase(),
        Some(EasyMotionPhase::AwaitingLabel)
    );
    s.keys("j");
    assert_eq!(s.caret(), 4); // "two" 的首字符

    // 可视模式 v 后按 <leader>, 跳到词尾并扩展选区。
    s.keys("v<Space>,");
    assert_eq!(
        s.vim.easymotion_phase(),
        Some(EasyMotionPhase::AwaitingLabel)
    );
    s.keys("j");
    assert_eq!(s.vim.mode(), Mode::Visual);
    assert!(s.host.selection().to() > 4);
}

#[test]
fn compound_sequence_mapping_runs_keys_then_commands() {
    let mut s = Session::new("hello world\n");
    s.shared.set_mappings(vec![
        Mapping {
            mode: Mode::Normal,
            keys: notation::parse("gd"),
            to: Mapped::Sequence {
                keys: notation::parse("md"),
                commands: vec!["editor.action.revealDefinition".to_owned()],
            },
            remap: false,
        },
        Mapping {
            mode: Mode::Normal,
            keys: notation::parse("<Space>v"),
            to: Mapped::Sequence {
                keys: Vec::new(),
                commands: vec![
                    "workbench.action.splitEditor".to_owned(),
                    "workbench.action.closeSidebar".to_owned(),
                ],
            },
            remap: false,
        },
    ]);

    s.keys("w"); // 光标移到 'w' (offset 6)
    s.keys("gd");
    // 确认标记 'd' 已设在 offset 6，并且触发了 revealDefinition 命令。
    assert_eq!(s.host.mark('d'), Some(6));
    assert_eq!(
        s.host.apps,
        vec![AppCommand::Run("editor.action.revealDefinition".to_owned())]
    );

    s.host.apps.clear();
    s.keys("<Space>v");
    assert_eq!(
        s.host.apps,
        vec![
            AppCommand::Run("workbench.action.splitEditor".to_owned()),
            AppCommand::Run("workbench.action.closeSidebar".to_owned()),
        ]
    );
}

#[test]
fn user_vscode_vim_keybindings_work_end_to_end() {
    let mut s = Session::new("foo bar baz\n");
    s.shared.set_mappings(vec![
        key_map(Mode::Normal, "<Space>9", "ciW()<Esc>P", false),
        key_map(Mode::Normal, "H", "^", false),
        key_map(Mode::Normal, "L", "$", false),
        key_map(Mode::OperatorPending, "H", "^", false),
        key_map(Mode::OperatorPending, "L", "$", false),
        key_map(Mode::Insert, "jk", "<Esc>l", true),
    ]);
    // 1. 包裹当前 WORD：<leader>9 -> ciW()<Esc>P
    s.keys("w<Space>9");
    assert_eq!(s.text(), "foo (bar) baz\n");

    // 2. 操作符等待模式 dL（删除到行尾）
    s.keys("dL");
    assert_eq!(s.text(), "foo (ba\n");

    // 3. 插入模式 jk -> <Esc>l 退出插入模式
    s.keys("Hia");
    s.keys("jk");
    assert_eq!(s.vim.mode(), Mode::Normal);
    assert_eq!(s.text(), "afoo (ba\n");
}
