//! 编辑区、预览和背景图的外观选项。

/// 何时显示空格和制表符。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum RenderWhitespace {
    /// 不显示。
    None,
    /// 显示制表符和空格，但省略行内孤立的空格。
    Boundary,
    /// 只显示选中文字里的。
    #[default]
    Selection,
    /// 只显示行首的。
    Leading,
    /// 只显示行尾的。
    Trailing,
    /// 全部显示。
    All,
}

impl RenderWhitespace {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [RenderWhitespace; 6] = [
        RenderWhitespace::None,
        RenderWhitespace::Boundary,
        RenderWhitespace::Selection,
        RenderWhitespace::Leading,
        RenderWhitespace::Trailing,
        RenderWhitespace::All,
    ];
}

/// 括号对引导线显示哪些括号对。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BracketGuides {
    /// 不显示。
    #[default]
    Off,
    /// 只显示光标所在的括号对。
    Active,
    /// 显示所有括号对。
    All,
}

impl BracketGuides {
    /// 全部取值，顺序与设置中菜单的顺序一致。
    pub const ALL: [Self; 3] = [Self::Off, Self::Active, Self::All];
}

/// 编辑区光标的形状；开启 Vim 模式时只用于插入模式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorStyle {
    /// 字符之间的竖线。
    #[default]
    Line,
    /// 覆盖光标处字符的实心块。
    Block,
    /// 光标处字符下方的横线。
    Underline,
}

impl CursorStyle {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [CursorStyle; 3] = [
        CursorStyle::Line,
        CursorStyle::Block,
        CursorStyle::Underline,
    ];
}

/// 诊断下划线的形状组合（`editor.diagnosticUnderline`）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum DiagnosticUnderline {
    /// 报错：波浪线；警告：虚线（默认）。
    #[default]
    CurlyDashed,
    /// 报错：加粗波浪线；警告：点线。
    BoldCurlyDotted,
    /// 报错：波浪线；警告：单实线。
    CurlySolid,
}

impl DiagnosticUnderline {
    /// 全部选项。
    pub const ALL: [DiagnosticUnderline; 3] = [
        DiagnosticUnderline::CurlyDashed,
        DiagnosticUnderline::BoldCurlyDotted,
        DiagnosticUnderline::CurlySolid,
    ];

    /// 返回配置文件中的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            DiagnosticUnderline::CurlyDashed => "curly-dashed",
            DiagnosticUnderline::BoldCurlyDotted => "bold-curly-dotted",
            DiagnosticUnderline::CurlySolid => "curly-solid",
        }
    }

    /// 读配置文件中的写法；不认识时返回 `None`。
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "curly-dashed" | "curlyDashed" | "default" => Some(DiagnosticUnderline::CurlyDashed),
            "bold-curly-dotted" | "boldCurlyDotted" => Some(DiagnosticUnderline::BoldCurlyDotted),
            "curly-solid" | "curlySolid" => Some(DiagnosticUnderline::CurlySolid),
            _ => None,
        }
    }
}

/// 光标移动的动画方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SmoothCaret {
    /// 不播放动画，光标直接出现在新位置。
    #[default]
    Off,
    /// 几乎立即落到新位置，再缓缓停住；连续移动时也不显得滞后。
    Snappy,
    /// 沿整段距离平滑移动，远距离跳转时也看得清方向。
    Gliding,
    /// Neovide 风格的四角弹性拉伸拖尾（前端顶点先到、后端顶点滞后）。
    Neovide,
    /// Kitty 风格的彗尾拖尾（光标即时到位，底层多层渐隐彗尾指数衰减收拢）。
    Kitty,
}

impl SmoothCaret {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [SmoothCaret; 5] = [
        SmoothCaret::Off,
        SmoothCaret::Snappy,
        SmoothCaret::Gliding,
        SmoothCaret::Neovide,
        SmoothCaret::Kitty,
    ];

    /// 返回配置文件中的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            SmoothCaret::Off => "off",
            SmoothCaret::Snappy => "snappy",
            SmoothCaret::Gliding => "gliding",
            SmoothCaret::Neovide => "neovide",
            SmoothCaret::Kitty => "kitty",
        }
    }

    /// 读配置文件中的写法；不认识时返回 `None`。
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "off" => Some(SmoothCaret::Off),
            "snappy" => Some(SmoothCaret::Snappy),
            "gliding" => Some(SmoothCaret::Gliding),
            "neovide" | "smear" => Some(SmoothCaret::Neovide),
            "kitty" | "trail" => Some(SmoothCaret::Kitty),
            _ => None,
        }
    }
}

/// Neovide 四角弹性拖尾参数（`editor.cursorAnimation.neovide`）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct NeovideCaretConfig {
    /// 前沿顶点到达时长（毫秒，20..=120，默认 52）。
    pub lead_ms: Option<u32>,
    /// 后沿顶点到达时长（毫秒，60..=350，默认 145）。
    pub trail_ms: Option<u32>,
    /// 移动中的不透明度（0.2..=1.0，默认 0.82）。
    pub opacity: Option<f32>,
}

impl NeovideCaretConfig {
    pub fn is_empty(&self) -> bool {
        self.lead_ms.is_none() && self.trail_ms.is_none() && self.opacity.is_none()
    }
}

/// Kitty 式彗尾拖尾参数（`editor.cursorAnimation.kitty`）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct KittyCaretConfig {
    /// 前沿（快角）指数衰减时长（毫秒，20..=180，默认 60）。
    pub fast_ms: Option<u32>,
    /// 后沿（慢角）指数衰减时长（毫秒，80..=500，默认 220）。
    pub slow_ms: Option<u32>,
    /// 启动阈值（字符列数，0..=10，默认 2）。
    pub threshold: Option<u32>,
    /// 彗尾不透明度（0.1..=1.0，默认 0.55）。
    pub opacity: Option<f32>,
    /// 彗尾颜色（`#RRGGBB`，留空则跟随光标颜色）。
    pub color: Option<String>,
}

impl KittyCaretConfig {
    pub fn is_empty(&self) -> bool {
        self.fast_ms.is_none()
            && self.slow_ms.is_none()
            && self.threshold.is_none()
            && self.opacity.is_none()
            && self.color.as_deref().is_none_or(|s| s.trim().is_empty())
    }
}

/// 光标移动动画参数（`editor.cursorAnimation`）。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct CursorAnimationConfig {
    /// `Snappy` / `Gliding` 的移动时长（毫秒，40..=300，默认 120）。
    pub duration: Option<u32>,
    /// `Neovide` 模式参数。
    pub neovide: NeovideCaretConfig,
    /// `Kitty` 模式参数。
    pub kitty: KittyCaretConfig,
}

impl CursorAnimationConfig {
    pub const DURATION_DEFAULT: u32 = 120;
    pub const DURATION_RANGE: std::ops::RangeInclusive<f32> = 40.0..=300.0;

    pub const NEOVIDE_LEAD_DEFAULT: u32 = 52;
    pub const NEOVIDE_LEAD_RANGE: std::ops::RangeInclusive<f32> = 20.0..=120.0;
    pub const NEOVIDE_TRAIL_DEFAULT: u32 = 145;
    pub const NEOVIDE_TRAIL_RANGE: std::ops::RangeInclusive<f32> = 60.0..=350.0;
    pub const NEOVIDE_OPACITY_DEFAULT: f32 = 0.82;
    pub const NEOVIDE_OPACITY_PCT_RANGE: std::ops::RangeInclusive<f32> = 20.0..=100.0;

    pub const KITTY_FAST_DEFAULT: u32 = 60;
    pub const KITTY_FAST_RANGE: std::ops::RangeInclusive<f32> = 20.0..=180.0;
    pub const KITTY_SLOW_DEFAULT: u32 = 220;
    pub const KITTY_SLOW_RANGE: std::ops::RangeInclusive<f32> = 80.0..=500.0;
    pub const KITTY_THRESHOLD_DEFAULT: u32 = 2;
    pub const KITTY_THRESHOLD_RANGE: std::ops::RangeInclusive<f32> = 0.0..=10.0;
    pub const KITTY_OPACITY_DEFAULT: f32 = 0.55;
    pub const KITTY_OPACITY_PCT_RANGE: std::ops::RangeInclusive<f32> = 10.0..=100.0;

    pub fn is_empty(&self) -> bool {
        self.duration.is_none() && self.neovide.is_empty() && self.kitty.is_empty()
    }

    pub fn duration_ms(&self) -> u32 {
        self.duration.unwrap_or(Self::DURATION_DEFAULT).clamp(40, 300)
    }

    pub fn neovide_lead_ms(&self) -> u32 {
        self.neovide.lead_ms.unwrap_or(Self::NEOVIDE_LEAD_DEFAULT).clamp(20, 120)
    }

    pub fn neovide_trail_ms(&self) -> u32 {
        self.neovide.trail_ms.unwrap_or(Self::NEOVIDE_TRAIL_DEFAULT).clamp(60, 350)
    }

    pub fn neovide_opacity(&self) -> f32 {
        self.neovide.opacity.unwrap_or(Self::NEOVIDE_OPACITY_DEFAULT).clamp(0.2, 1.0)
    }

    pub fn kitty_fast_ms(&self) -> u32 {
        self.kitty.fast_ms.unwrap_or(Self::KITTY_FAST_DEFAULT).clamp(20, 180)
    }

    pub fn kitty_slow_ms(&self) -> u32 {
        self.kitty.slow_ms.unwrap_or(Self::KITTY_SLOW_DEFAULT).clamp(80, 500)
    }

    pub fn kitty_threshold(&self) -> u32 {
        self.kitty.threshold.unwrap_or(Self::KITTY_THRESHOLD_DEFAULT).clamp(0, 10)
    }

    pub fn kitty_opacity(&self) -> f32 {
        self.kitty.opacity.unwrap_or(Self::KITTY_OPACITY_DEFAULT).clamp(0.1, 1.0)
    }

    /// 解析 `#RRGGBB` 或 `RRGGBB` 十六进制颜色。
    pub fn parse_hex_color(raw: &str) -> Option<u32> {
        let s = raw.trim().strip_prefix('#').unwrap_or(raw.trim());
        if s.len() != 6 {
            return None;
        }
        u32::from_str_radix(s, 16).ok()
    }
}

/// Neovide 风格的光标粒子与视觉特效。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CursorVfx {
    /// 不显示光标特效。
    #[default]
    Off,
    /// 电磁炮：沿轨迹迸发金橙色火花余烬。
    Railgun,
    /// 鱼雷：沿反方向喷射青白色流光尾迹。
    Torpedo,
    /// 星尘：沿路径飘散闪烁的彩色微粒。
    Pixiedust,
    /// 音爆：落点处扩散锐利的菱形冲击波。
    Sonicboom,
    /// 涟漪：落点处扩散柔和的同心圆波纹。
    Ripple,
    /// 线框：沿路径留下渐隐的霓虹四边形线框残影。
    Wireframe,
}

impl CursorVfx {
    /// 全部选项，顺序与设置及右键菜单的顺序一致。
    pub const ALL: [CursorVfx; 7] = [
        CursorVfx::Off,
        CursorVfx::Railgun,
        CursorVfx::Torpedo,
        CursorVfx::Pixiedust,
        CursorVfx::Sonicboom,
        CursorVfx::Ripple,
        CursorVfx::Wireframe,
    ];

    /// 返回配置文件中的写法。
    pub fn as_str(self) -> &'static str {
        match self {
            CursorVfx::Off => "off",
            CursorVfx::Railgun => "railgun",
            CursorVfx::Torpedo => "torpedo",
            CursorVfx::Pixiedust => "pixiedust",
            CursorVfx::Sonicboom => "sonicboom",
            CursorVfx::Ripple => "ripple",
            CursorVfx::Wireframe => "wireframe",
        }
    }

    /// 读配置文件中的写法；不认识时返回 `None`。
    pub fn from_value(value: &str) -> Option<Self> {
        match value {
            "off" | "" => Some(CursorVfx::Off),
            "railgun" => Some(CursorVfx::Railgun),
            "torpedo" => Some(CursorVfx::Torpedo),
            "pixiedust" => Some(CursorVfx::Pixiedust),
            "sonicboom" => Some(CursorVfx::Sonicboom),
            "ripple" => Some(CursorVfx::Ripple),
            "wireframe" => Some(CursorVfx::Wireframe),
            _ => None,
        }
    }
}

/// Markdown 预览正文的最大宽度：更宽的预览中正文居中、两侧留白。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TextWidth {
    /// 适合连续阅读的宽度。
    #[default]
    Standard,
    /// 比标准宽，适合宽表格和代码较多的文档。
    Wide,
    /// 铺满预览区域。
    Full,
}

impl TextWidth {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [TextWidth; 3] = [TextWidth::Standard, TextWidth::Wide, TextWidth::Full];
}

/// 分栏时预览所在的位置：左右分栏时在右侧或左侧，上下分栏时在下方或上方。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SplitPosition {
    /// 右侧。
    #[default]
    Right,
    /// 左侧。
    Left,
    /// 下方。
    Bottom,
    /// 上方。
    Top,
}

impl SplitPosition {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [SplitPosition; 4] = [Self::Right, Self::Left, Self::Bottom, Self::Top];

    /// 是否上下分栏。
    pub fn vertical(self) -> bool {
        matches!(self, Self::Bottom | Self::Top)
    }

    /// 预览是否在前（左侧或上方），源代码在后。
    pub fn preview_first(self) -> bool {
        matches!(self, Self::Left | Self::Top)
    }
}

/// 背景图在窗口中的显示方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BackgroundFit {
    /// 等比缩放并裁剪，铺满窗口。
    #[default]
    Fill,
    /// 等比缩放到整张可见。
    Fit,
    /// 拉伸到窗口的大小。
    Stretch,
    /// 按原始大小平铺。
    Tile,
}

impl BackgroundFit {
    /// 全部选项，顺序与设置中菜单的顺序一致。
    pub const ALL: [BackgroundFit; 4] = [
        BackgroundFit::Fill,
        BackgroundFit::Fit,
        BackgroundFit::Stretch,
        BackgroundFit::Tile,
    ];
}
