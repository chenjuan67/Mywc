//! Vim 模式自动切换输入法：离开插入模式时记录当前输入法并切回默认输入法，
//! 重新进入插入模式时恢复之前记录的输入法。
//!
//! 命令在后台线程中异步执行，避免阻塞界面线程；Windows 上使用 `CREATE_NO_WINDOW` 避免闪烁终端窗口。

use std::process::Command;
use std::sync::{Arc, Mutex};

use winc_config::VimAutoSwitchIm;
use winc_vim::Mode;

/// 自动切换输入法的状态。
#[derive(Debug, Default)]
pub(super) struct ImSwitcher {
    /// 上一次观察到的 Vim 模式。
    last_mode: Option<Mode>,
    /// 离开插入模式时记录的输入法标识。
    saved_im: Arc<Mutex<Option<String>>>,
}

impl ImSwitcher {
    /// 当 Vim 模式变为 `mode` 时按配置执行输入法切换。
    pub(super) fn on_mode(&mut self, mode: Mode, config: &VimAutoSwitchIm) {
        let prev = self.last_mode.replace(mode);
        if config.enable != Some(true) {
            return;
        }
        let Some(default_im) = config.default_im.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let Some(switch_tpl) = config.switch_im_cmd.as_deref().filter(|s| !s.is_empty()) else {
            return;
        };
        let leaving_insert = prev == Some(Mode::Insert) && mode != Mode::Insert;
        let entering_insert = prev.is_some_and(|m| m != Mode::Insert) && mode == Mode::Insert;

        if leaving_insert {
            let obtain_cmd = config.obtain_im_cmd.clone();
            let switch_tpl = switch_tpl.to_owned();
            let default_im = default_im.to_owned();
            let saved = Arc::clone(&self.saved_im);
            let _ = std::thread::Builder::new()
                .name("winc-vim-im".to_owned())
                .spawn(move || {
                    let current = obtain_cmd.as_deref().and_then(run_obtain);
                    if let Ok(mut guard) = saved.lock() {
                        *guard = current.clone();
                    }
                    if current.as_deref() != Some(default_im.as_str()) {
                        run_switch(&switch_tpl, &default_im);
                    }
                });
        } else if entering_insert {
            let switch_tpl = switch_tpl.to_owned();
            let default_im = default_im.to_owned();
            let saved = Arc::clone(&self.saved_im);
            let _ = std::thread::Builder::new()
                .name("winc-vim-im".to_owned())
                .spawn(move || {
                    let previous = saved.lock().ok().and_then(|guard| guard.clone());
                    if let Some(im) = previous
                        && !im.is_empty()
                        && im != default_im
                    {
                        run_switch(&switch_tpl, &im);
                    }
                });
        }
    }

    /// 离开文档或关闭 Vim 模式时重置记录的模式。
    pub(super) fn reset(&mut self) {
        self.last_mode = None;
    }
}

/// 把命令行字符串拆分为程序路径与参数列表，支持双引号与 Windows 反斜杠路径。
fn split_command(cmd: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in cmd.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    parts.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        parts.push(current);
    }
    parts
}

/// 配置子进程：Windows 上隐藏控制台窗口。
fn build_command(program: &str, args: &[String]) -> Command {
    let mut cmd = Command::new(program);
    cmd.args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

/// 运行获取当前输入法的命令并返回去空白后的标准输出。
fn run_obtain(cmd_str: &str) -> Option<String> {
    let parts = split_command(cmd_str);
    let (program, args) = parts.split_first()?;
    let output = build_command(program, args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout).trim().to_owned();
    (!text.is_empty()).then_some(text)
}

/// 运行切换输入法的命令，把模板中的 `{im}` 替换为目标标识。
fn run_switch(template: &str, im: &str) {
    let expanded = template.replace("{im}", im);
    let parts = split_command(&expanded);
    if let Some((program, args)) = parts.split_first() {
        let _ = build_command(program, args).output();
    }
}
