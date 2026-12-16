//! 主光标的移动动画与 Neovide 风格拖尾/粒子特效。
//!
//! - `Snappy` / `Gliding`：按解析曲线在起止矩形之间插值（包含宽高形变，兼容方块、竖线、下划线）。
//! - `Neovide`：为光标的 4 个顶点分别施加临界阻尼弹簧，沿移动方向靠前的顶点更快到达、靠后的顶点
//!   滞后，形成 Neovide 标志性的弹性拉伸拖尾，并平滑过渡不同 Vim 模式的形状变化。
//! - `CursorVfx`：在光标跃迁路径或落点生成电磁炮（Railgun）、鱼雷（Torpedo）、星尘（Pixiedust）、
//!   音爆（Sonicboom）、涟漪（Ripple）和线框（Wireframe）六种粒子/冲击波特效。

use std::time::{Duration, Instant};

use cpui_render::{Color, Rect};
use winc_config::{CursorAnimationConfig, CursorVfx, SmoothCaret};
use winc_editor::DocumentId;

use super::*;

/// 一次光标移动的时长（毫秒），用于 `Snappy` / `Gliding`。
pub(in crate::app) const CARET_MOVE: Duration = Duration::from_millis(120);

/// 接连的移动依次缩短时长，最少缩到完整时长的这一比例。
const MIN_URGENCY: f32 = 0.2;

/// 接连的移动中每一次的时长乘以这一比例。
const URGENCY_DECAY: f32 = 0.8;

/// 判断两个光标矩形是否画在同一处（逻辑像素）。
const SAME_SPOT: f32 = 0.1;

/// 粒子与特效上限，保证高频移动时帧率稳定。
const MAX_VFX_ITEMS: usize = 96;

/// 主光标所在的文档和位置；它改变时开始一次新的移动。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CaretKey {
    doc: DocumentId,
    pos: usize,
}

/// 光标在屏幕上的位置，以及它所在的文档和位置（见 [`CaretKey`]）。
#[derive(Debug, Clone, Copy)]
pub(crate) struct CaretTarget {
    key: CaretKey,
    rect: Rect,
    /// 视口是否正随这次光标移动平滑滚动（跳转、居中光标）：目标会逐帧移动，移动中的
    /// 光标应跟着它走，而不是直接跳到目标。
    follow_scroll: bool,
}

impl CaretTarget {
    /// 返回文档 `doc` 中位置 `pos`（见 [`CaretKey`]）处的光标矩形 `rect`。
    pub(crate) fn new(doc: DocumentId, pos: usize, rect: Rect, follow_scroll: bool) -> Self {
        Self {
            key: CaretKey { doc, pos },
            rect,
            follow_scroll,
        }
    }
}

/// 本帧要绘制的单个 VFX 图元。
#[derive(Debug, Clone, Copy)]
pub(crate) enum VfxDraw {
    /// 粒子（小方块或菱形），用于 Railgun / Torpedo / Pixiedust。
    Particle {
        x: f32,
        y: f32,
        size: f32,
        color: Color,
        diamond: bool,
    },
    /// 扩散圆环（Ripple）。
    Ring {
        cx: f32,
        cy: f32,
        radius: f32,
        stroke: f32,
        color: Color,
    },
    /// 扩散菱形冲击波（Sonicboom）。
    DiamondRing {
        cx: f32,
        cy: f32,
        rx: f32,
        ry: f32,
        thickness: f32,
        color: Color,
    },
    /// 渐隐四边形线框残影（Wireframe）。
    WireQuad {
        corners: [(f32, f32); 4],
        thickness: f32,
        color: Color,
    },
}

/// 本帧光标绘制所需的完整动画快照。
#[derive(Debug, Clone)]
pub(crate) struct CaretRender {
    /// 当前矩形（非 Neovide 模式下或静止时使用；Kitty 模式下为已到位的光标本体）。
    pub rect: Rect,
    /// 四角拖尾的四个顶点（顺序：左上、右上、右下、左下）。
    pub corners: [(f32, f32); 4],
    /// 是否按 Neovide 四边形多边形绘制弹性拖尾。
    pub smear: bool,
    /// 是否按 Kitty 多层渐隐彗尾绘制底层拖尾。
    pub kitty_trail: bool,
    /// 当前拖尾/移动中的不透明度（0.1..=1.0）。
    pub opacity: f32,
    /// Kitty 彗尾的自定义颜色（为 `None` 时跟随光标色）。
    pub trail_color: Option<Color>,
    /// 光标本体或拖尾是否仍在运动/形变中。
    pub moving: bool,
    /// 本帧叠加绘制的 VFX 粒子与波纹。
    pub vfx: Vec<VfxDraw>,
}

/// 单个顶点的临界阻尼弹簧状态。
#[derive(Debug, Clone, Copy)]
struct CornerSpring {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    /// 角频率（越大到达越快）：前端顶点高、后端顶点低。
    omega: f32,
}

impl CornerSpring {
    fn at(x: f32, y: f32) -> Self {
        Self {
            x,
            y,
            vx: 0.0,
            vy: 0.0,
            omega: 55.0,
        }
    }

    fn shift(&mut self, dx: f32, dy: f32) {
        self.x += dx;
        self.y += dy;
    }

    /// 精确的临界阻尼弹簧步进，帧率无关。
    fn step(&mut self, tx: f32, ty: f32, dt: f32) {
        let w = self.omega;
        let e = (-w * dt).exp();

        let dx = self.x - tx;
        let nx = tx + (dx + (self.vx + w * dx) * dt) * e;
        let nvx = (self.vx - w * (self.vx + w * dx) * dt) * e;

        let dy = self.y - ty;
        let ny = ty + (dy + (self.vy + w * dy) * dt) * e;
        let nvy = (self.vy - w * (self.vy + w * dy) * dt) * e;

        self.x = nx;
        self.y = ny;
        self.vx = nvx;
        self.vy = nvy;
    }

    fn settled(&self, tx: f32, ty: f32) -> bool {
        (self.x - tx).abs() < 0.35
            && (self.y - ty).abs() < 0.35
            && self.vx.abs() < 2.5
            && self.vy.abs() < 2.5
    }
}

/// 活跃中的 VFX 状态。
#[derive(Debug, Clone)]
enum VfxItem {
    Particle {
        x: f32,
        y: f32,
        vx: f32,
        vy: f32,
        gravity: f32,
        drag: f32,
        size: f32,
        rgb: u32,
        alpha: f32,
        age: f32,
        lifetime: f32,
        diamond: bool,
        twinkle: f32,
    },
    Ring {
        cx: f32,
        cy: f32,
        start_r: f32,
        end_r: f32,
        rgb: u32,
        age: f32,
        delay: f32,
        lifetime: f32,
    },
    DiamondRing {
        cx: f32,
        cy: f32,
        start_rx: f32,
        end_rx: f32,
        start_ry: f32,
        end_ry: f32,
        rgb: u32,
        age: f32,
        lifetime: f32,
    },
    WireQuad {
        corners: [(f32, f32); 4],
        rgb: u32,
        age: f32,
        lifetime: f32,
    },
}

impl VfxItem {
    fn shift(&mut self, dx: f32, dy: f32) {
        match self {
            VfxItem::Particle { x, y, .. } => {
                *x += dx;
                *y += dy;
            }
            VfxItem::Ring { cx, cy, .. } | VfxItem::DiamondRing { cx, cy, .. } => {
                *cx += dx;
                *cy += dy;
            }
            VfxItem::WireQuad { corners, .. } => {
                for c in corners {
                    c.0 += dx;
                    c.1 += dy;
                }
            }
        }
    }

    fn step(&mut self, dt: f32) -> bool {
        match self {
            VfxItem::Particle {
                x,
                y,
                vx,
                vy,
                gravity,
                drag,
                age,
                lifetime,
                ..
            } => {
                *age += dt;
                if *age >= *lifetime {
                    return false;
                }
                let damp = (-*drag * dt).exp();
                *vx *= damp;
                *vy = *vy * damp + *gravity * dt;
                *x += *vx * dt;
                *y += *vy * dt;
                true
            }
            VfxItem::Ring {
                age,
                delay,
                lifetime,
                ..
            } => {
                *age += dt;
                *age < *delay + *lifetime
            }
            VfxItem::DiamondRing { age, lifetime, .. } | VfxItem::WireQuad { age, lifetime, .. } => {
                *age += dt;
                *age < *lifetime
            }
        }
    }

    fn to_draw(&self) -> Option<VfxDraw> {
        match *self {
            VfxItem::Particle {
                x,
                y,
                size,
                rgb,
                alpha,
                age,
                lifetime,
                diamond,
                twinkle,
                ..
            } => {
                let t = (age / lifetime).clamp(0.0, 1.0);
                let fade = (1.0 - t) * (1.0 - t);
                let flicker = if twinkle > 0.0 {
                    0.65 + 0.35 * (age * twinkle).sin().abs()
                } else {
                    1.0
                };
                let cur_size = size * (1.0 - 0.55 * t);
                let cur_alpha = (alpha * fade * flicker).clamp(0.0, 1.0);
                if cur_alpha < 0.02 || cur_size < 0.5 {
                    return None;
                }
                Some(VfxDraw::Particle {
                    x,
                    y,
                    size: cur_size,
                    color: Color::hex(rgb).alpha(cur_alpha),
                    diamond,
                })
            }
            VfxItem::Ring {
                cx,
                cy,
                start_r,
                end_r,
                rgb,
                age,
                delay,
                lifetime,
            } => {
                if age < delay {
                    return None;
                }
                let t = ((age - delay) / lifetime).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - t).powi(3);
                let radius = start_r + (end_r - start_r) * ease;
                let alpha = (0.78 * (1.0 - t).powi(2)).clamp(0.0, 1.0);
                let stroke = (2.2 * (1.0 - 0.6 * t)).max(0.8);
                if alpha < 0.02 {
                    return None;
                }
                Some(VfxDraw::Ring {
                    cx,
                    cy,
                    radius,
                    stroke,
                    color: Color::hex(rgb).alpha(alpha),
                })
            }
            VfxItem::DiamondRing {
                cx,
                cy,
                start_rx,
                end_rx,
                start_ry,
                end_ry,
                rgb,
                age,
                lifetime,
            } => {
                let t = (age / lifetime).clamp(0.0, 1.0);
                let ease = 1.0 - (1.0 - t).powi(3);
                let rx = start_rx + (end_rx - start_rx) * ease;
                let ry = start_ry + (end_ry - start_ry) * ease;
                let alpha = (0.85 * (1.0 - t).powi(2)).clamp(0.0, 1.0);
                let thickness = (2.6 * (1.0 - 0.65 * t)).max(0.8);
                if alpha < 0.02 {
                    return None;
                }
                Some(VfxDraw::DiamondRing {
                    cx,
                    cy,
                    rx,
                    ry,
                    thickness,
                    color: Color::hex(rgb).alpha(alpha),
                })
            }
            VfxItem::WireQuad {
                corners,
                rgb,
                age,
                lifetime,
            } => {
                let t = (age / lifetime).clamp(0.0, 1.0);
                let alpha = (0.72 * (1.0 - t).powi(2)).clamp(0.0, 1.0);
                if alpha < 0.02 {
                    return None;
                }
                Some(VfxDraw::WireQuad {
                    corners,
                    thickness: 1.5,
                    color: Color::hex(rgb).alpha(alpha),
                })
            }
        }
    }
}

/// 轻量级确定性伪随机数生成器（xorshift32），用于粒子散射，无需外部依赖。
#[derive(Debug, Clone, Copy)]
struct Rng(u32);

impl Rng {
    fn next_u32(&mut self) -> u32 {
        let mut x = self.0;
        if x == 0 {
            x = 0x9e37_79b9;
        }
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }

    /// 返回 `[0.0, 1.0)` 之间的浮点数。
    fn next_f32(&mut self) -> f32 {
        (self.next_u32() & 0x00ff_ffff) as f32 / 16_777_216.0
    }

    /// 返回 `[lo, hi)` 之间的浮点数。
    fn range(&mut self, lo: f32, hi: f32) -> f32 {
        lo + (hi - lo) * self.next_f32()
    }
}

fn rect_corners(r: Rect) -> [(f32, f32); 4] {
    [
        (r.x, r.y),
        (r.x + r.w, r.y),
        (r.x + r.w, r.y + r.h),
        (r.x, r.y + r.h),
    ]
}

fn rect_center(r: Rect) -> (f32, f32) {
    (r.x + r.w * 0.5, r.y + r.h * 0.5)
}

fn color_to_rgb(c: Color) -> u32 {
    let r = (c.r.clamp(0.0, 1.0) * 255.0).round() as u32;
    let g = (c.g.clamp(0.0, 1.0) * 255.0).round() as u32;
    let b = (c.b.clamp(0.0, 1.0) * 255.0).round() as u32;
    (r << 16) | (g << 8) | b
}

/// 主光标的移动动画与特效状态。
#[derive(Debug, Clone)]
pub(crate) struct CaretMotion {
    /// 光标所在的文档和位置。
    key: CaretKey,
    /// 动画起点和当前目标（逻辑像素）。
    from: Rect,
    to: Rect,
    /// `Snappy` / `Gliding` 动画时钟。
    clock: Clock,
    /// 上一次移动开始后的一段完整时长：其间开始的移动算作接连的移动。
    run: Option<Clock>,
    /// 接连移动时缩短的时长比例；隔了一段完整时长后再移动时恢复为 1。
    urgency: f32,
    /// 是否正在移动。
    moving: bool,
    /// Neovide 四角弹性弹簧状态（TL, TR, BR, BL）。
    corners: [CornerSpring; 4],
    /// 上一次物理步进时间戳。
    last_tick: Instant,
    /// 活跃中的粒子与冲击波特效。
    vfx: Vec<VfxItem>,
    /// 粒子随机源。
    rng: Rng,
}

impl CaretMotion {
    /// 返回停在 `target` 处的状态。
    fn at(target: CaretTarget) -> Self {
        let c = rect_corners(target.rect);
        Self {
            key: target.key,
            from: target.rect,
            to: target.rect,
            clock: Clock::new(CARET_MOVE),
            run: None,
            urgency: 1.0,
            moving: false,
            corners: [
                CornerSpring::at(c[0].0, c[0].1),
                CornerSpring::at(c[1].0, c[1].1),
                CornerSpring::at(c[2].0, c[2].1),
                CornerSpring::at(c[3].0, c[3].1),
            ],
            last_tick: Instant::now(),
            vfx: Vec::new(),
            rng: Rng(0x517c_c1b7 ^ (target.key.pos as u32).wrapping_mul(2654435761)),
        }
    }

    /// 是否仍在播放光标移动或粒子特效。
    pub(super) fn moving(&self) -> bool {
        self.moving || !self.vfx.is_empty()
    }

    /// 按本帧的光标目标推进，返回包含四角拖尾与特效的绘制快照。
    fn advance_frame(
        &mut self,
        target: CaretTarget,
        style: SmoothCaret,
        vfx: CursorVfx,
        anim: &CursorAnimationConfig,
        cell_width: f32,
        caret_color: Color,
    ) -> CaretRender {
        let now = Instant::now();
        let dt = now
            .saturating_duration_since(self.last_tick)
            .as_secs_f32()
            .clamp(0.001, 0.05);
        self.last_tick = now;

        let doc_changed = self.key.doc != target.key.doc;
        let key_changed = self.key != target.key;
        let rect_changed = !same_rect(self.to, target.rect);

        if doc_changed {
            *self = CaretMotion::at(target);
            return self.snapshot(style, anim);
        }

        if !key_changed {
            if rect_changed {
                if self.moving && target.follow_scroll {
                    // 跳转的平滑滚动带着目标走：保持进度跟过去。
                    self.to = target.rect;
                } else if same_size(self.to, target.rect) {
                    // 滚轮滚动或视口整体偏移：平移当前状态与粒子，不触发新动画。
                    let dx = target.rect.x - self.to.x;
                    let dy = target.rect.y - self.to.y;
                    self.from.x += dx;
                    self.from.y += dy;
                    self.to = target.rect;
                    for c in &mut self.corners {
                        c.shift(dx, dy);
                    }
                    for item in &mut self.vfx {
                        item.shift(dx, dy);
                    }
                } else {
                    // 光标位置没变但形状变了（例如 Vim 切换 Normal/Insert/Replace 模式）：平滑形变！
                    self.begin_move(target, style, CursorVfx::Off, anim, cell_width, caret_color);
                }
            }
        } else {
            self.begin_move(target, style, vfx, anim, cell_width, caret_color);
        }

        // 推进物理与粒子。
        self.step_motion(style, dt);
        self.step_vfx(dt);

        self.snapshot(style, anim)
    }

    fn begin_move(
        &mut self,
        target: CaretTarget,
        style: SmoothCaret,
        vfx: CursorVfx,
        anim: &CursorAnimationConfig,
        cell_width: f32,
        caret_color: Color,
    ) {
        let prev_rect = self.current_rect(style);
        let prev_corners = self.corner_points();

        let base_move = Duration::from_millis(u64::from(anim.duration_ms()));
        let urgency = match self.run.filter(|run| !run.done()) {
            Some(_) => (self.urgency * URGENCY_DECAY).max(MIN_URGENCY),
            None => 1.0,
        };
        self.key = target.key;
        self.to = target.rect;
        self.run = Some(Clock::new(base_move));
        self.urgency = urgency;

        if same_rect(prev_rect, target.rect) {
            self.from = target.rect;
            self.moving = false;
            return;
        }

        self.from = prev_rect;
        self.clock = Clock::new(base_move.mul_f32(urgency));
        self.moving = style != SmoothCaret::Off;

        // 为四角拖尾分配各顶点的角频率/衰减率：前沿更快、后沿滞后。
        let (old_cx, old_cy) = rect_center(prev_rect);
        let (new_cx, new_cy) = rect_center(target.rect);
        let dx = new_cx - old_cx;
        let dy = new_cy - old_cy;
        let dist = dx.hypot(dy);

        match style {
            SmoothCaret::Neovide => {
                let target_corners = rect_corners(target.rect);
                if dist > 0.5 {
                    let dir_x = dx / dist;
                    let dir_y = dy / dist;
                    let lead = anim.neovide_lead_ms() as f32 / 1000.0;
                    let trail = (anim.neovide_trail_ms() as f32 / 1000.0).max(lead);
                    // 连续快速移动时略微提速，避免高速按住方向键时拖尾过长。
                    let speed_scale = 1.0 + (1.0 - urgency) * 0.45;
                    for (i, corner) in self.corners.iter_mut().enumerate() {
                        let ox = target_corners[i].0 - new_cx;
                        let oy = target_corners[i].1 - new_cy;
                        let olen = ox.hypot(oy).max(0.001);
                        let align = (ox / olen) * dir_x + (oy / olen) * dir_y;
                        let lag_t = (1.0 - align) * 0.5; // 0 = 最前沿, 1 = 最后沿
                        let duration = (lead + lag_t * (trail - lead)) / speed_scale;
                        corner.omega = 4.6 / duration.max(0.015);
                    }
                } else {
                    // 原地模式切换形变（Block <-> Line <-> Underline）。
                    for corner in &mut self.corners {
                        corner.omega = 4.6 / 0.085;
                    }
                }
            }
            SmoothCaret::Kitty => {
                let min_dist = anim.kitty_threshold() as f32 * cell_width.max(4.0);
                if dist < min_dist || dist <= 0.5 {
                    let tc = rect_corners(target.rect);
                    for (i, corner) in self.corners.iter_mut().enumerate() {
                        corner.x = tc[i].0;
                        corner.y = tc[i].1;
                        corner.vx = 0.0;
                        corner.vy = 0.0;
                    }
                    self.from = target.rect;
                    self.moving = false;
                } else {
                    let target_corners = rect_corners(target.rect);
                    let dir_x = dx / dist;
                    let dir_y = dy / dist;
                    let fast = anim.kitty_fast_ms() as f32 / 1000.0;
                    let slow = (anim.kitty_slow_ms() as f32 / 1000.0).max(fast);
                    for (i, corner) in self.corners.iter_mut().enumerate() {
                        let ox = target_corners[i].0 - new_cx;
                        let oy = target_corners[i].1 - new_cy;
                        let olen = ox.hypot(oy).max(0.001);
                        // 离新光标近的角（前沿）衰减更快，远的角（后沿）慢速收拢拉出彗尾。
                        let align = (ox / olen) * dir_x + (oy / olen) * dir_y;
                        let lag_t = (1.0 - align) * 0.5;
                        let duration = fast + lag_t * (slow - fast);
                        corner.omega = 3.6 / duration.max(0.015);
                        corner.vx = 0.0;
                        corner.vy = 0.0;
                    }
                }
            }
            SmoothCaret::Off | SmoothCaret::Snappy | SmoothCaret::Gliding => {
                // 非拖尾模式保持四角同步到当前矩形，以便随时无缝切换。
                let c = rect_corners(prev_rect);
                for (i, corner) in self.corners.iter_mut().enumerate() {
                    corner.x = c[i].0;
                    corner.y = c[i].1;
                    corner.vx = 0.0;
                    corner.vy = 0.0;
                }
            }
        }

        // 生成 Neovide 风格粒子 / 冲击波特效。
        if vfx != CursorVfx::Off && dist > 6.0 {
            self.spawn_vfx(vfx, prev_rect, target.rect, prev_corners, dist, caret_color);
        }
    }

    fn step_motion(&mut self, style: SmoothCaret, dt: f32) {
        if !self.moving {
            let tc = rect_corners(self.to);
            for (i, c) in self.corners.iter_mut().enumerate() {
                c.x = tc[i].0;
                c.y = tc[i].1;
                c.vx = 0.0;
                c.vy = 0.0;
            }
            return;
        }

        match style {
            SmoothCaret::Off => {
                self.moving = false;
                self.from = self.to;
            }
            SmoothCaret::Neovide => {
                let tc = rect_corners(self.to);
                let mut all_settled = true;
                for (i, c) in self.corners.iter_mut().enumerate() {
                    c.step(tc[i].0, tc[i].1, dt);
                    if !c.settled(tc[i].0, tc[i].1) {
                        all_settled = false;
                    }
                }
                if all_settled {
                    for (i, c) in self.corners.iter_mut().enumerate() {
                        c.x = tc[i].0;
                        c.y = tc[i].1;
                        c.vx = 0.0;
                        c.vy = 0.0;
                    }
                    self.from = self.to;
                    self.moving = false;
                }
            }
            SmoothCaret::Kitty => {
                let tc = rect_corners(self.to);
                let mut all_settled = true;
                for (i, c) in self.corners.iter_mut().enumerate() {
                    let factor = 1.0 - (-c.omega * dt).exp();
                    c.x += (tc[i].0 - c.x) * factor;
                    c.y += (tc[i].1 - c.y) * factor;
                    c.vx = 0.0;
                    c.vy = 0.0;
                    if (c.x - tc[i].0).abs() >= 0.35 || (c.y - tc[i].1).abs() >= 0.35 {
                        all_settled = false;
                    }
                }
                if all_settled {
                    for (i, c) in self.corners.iter_mut().enumerate() {
                        c.x = tc[i].0;
                        c.y = tc[i].1;
                    }
                    self.from = self.to;
                    self.moving = false;
                }
            }
            SmoothCaret::Snappy | SmoothCaret::Gliding => {
                if self.clock.done() {
                    self.moving = false;
                    self.from = self.to;
                }
                let r = self.current_rect(style);
                let c = rect_corners(r);
                for (i, corner) in self.corners.iter_mut().enumerate() {
                    corner.x = c[i].0;
                    corner.y = c[i].1;
                    corner.vx = 0.0;
                    corner.vy = 0.0;
                }
            }
        }
    }

    fn step_vfx(&mut self, dt: f32) {
        self.vfx.retain_mut(|item| item.step(dt));
    }

    fn spawn_vfx(
        &mut self,
        vfx: CursorVfx,
        from: Rect,
        to: Rect,
        prev_corners: [(f32, f32); 4],
        dist: f32,
        caret_color: Color,
    ) {
        let (x0, y0) = rect_center(from);
        let (x1, y1) = rect_center(to);
        let dx = x1 - x0;
        let dy = y1 - y0;
        let dir_x = dx / dist;
        let dir_y = dy / dist;
        let perp_x = -dir_y;
        let perp_y = dir_x;
        let caret_rgb = color_to_rgb(caret_color);

        match vfx {
            CursorVfx::Off => {}
            CursorVfx::Railgun => {
                let count = ((dist / 14.0).round() as usize).clamp(8, 22);
                let palette = [0xffd700, 0xff9f1c, 0xff6b35, 0xff4d29, 0xfff3b0];
                for i in 0..count {
                    let frac = (i as f32 + self.rng.next_f32()) / count as f32;
                    let spread = self.rng.range(-to.h * 0.35, to.h * 0.35);
                    let px = x0 + dx * frac + perp_x * spread;
                    let py = y0 + dy * frac + perp_y * spread;
                    let back_speed = self.rng.range(18.0, 75.0);
                    let side_speed = self.rng.range(-48.0, 48.0);
                    let rgb = palette[(self.rng.next_u32() as usize) % palette.len()];
                    let size = self.rng.range(2.2, 4.4);
                    let lifetime = self.rng.range(0.18, 0.36);
                    self.push_vfx(VfxItem::Particle {
                        x: px,
                        y: py,
                        vx: -dir_x * back_speed + perp_x * side_speed,
                        vy: -dir_y * back_speed + perp_y * side_speed,
                        gravity: 55.0,
                        drag: 4.5,
                        size,
                        rgb,
                        alpha: 0.92,
                        age: 0.0,
                        lifetime,
                        diamond: true,
                        twinkle: 0.0,
                    });
                }
            }
            CursorVfx::Torpedo => {
                let count = ((dist / 16.0).round() as usize).clamp(7, 18);
                let palette = [0x38bdf8, 0x7dd3fc, 0x0ea5e9, 0xe0f2fe, caret_rgb];
                for i in 0..count {
                    let frac = (i as f32 + self.rng.next_f32()) / count as f32;
                    let spread = self.rng.range(-to.h * 0.25, to.h * 0.25);
                    let px = x0 + dx * frac + perp_x * spread;
                    let py = y0 + dy * frac + perp_y * spread;
                    let jet = self.rng.range(45.0, 120.0);
                    let side = self.rng.range(-22.0, 22.0);
                    let rgb = palette[(self.rng.next_u32() as usize) % palette.len()];
                    let size = self.rng.range(2.0, 3.8);
                    let lifetime = self.rng.range(0.16, 0.32);
                    self.push_vfx(VfxItem::Particle {
                        x: px,
                        y: py,
                        vx: -dir_x * jet + perp_x * side,
                        vy: -dir_y * jet + perp_y * side,
                        gravity: 0.0,
                        drag: 5.2,
                        size,
                        rgb,
                        alpha: 0.85,
                        age: 0.0,
                        lifetime,
                        diamond: false,
                        twinkle: 0.0,
                    });
                }
            }
            CursorVfx::Pixiedust => {
                let count = ((dist / 13.0).round() as usize).clamp(8, 22);
                let palette = [0xffd700, 0xff79c6, 0x8be9fd, 0xbd93f9, 0x50fa7b, 0xffffff];
                for i in 0..count {
                    let frac = (i as f32 + self.rng.next_f32()) / count as f32;
                    let spread = self.rng.range(-to.h * 0.45, to.h * 0.45);
                    let px = x0 + dx * frac + perp_x * spread;
                    let py = y0 + dy * frac + perp_y * spread;
                    let rgb = palette[(self.rng.next_u32() as usize) % palette.len()];
                    let vx = self.rng.range(-24.0, 24.0);
                    let vy = self.rng.range(-18.0, 14.0);
                    let size = self.rng.range(1.8, 3.6);
                    let lifetime = self.rng.range(0.28, 0.52);
                    let twinkle = self.rng.range(18.0, 34.0);
                    self.push_vfx(VfxItem::Particle {
                        x: px,
                        y: py,
                        vx,
                        vy,
                        gravity: 32.0,
                        drag: 2.2,
                        size,
                        rgb,
                        alpha: 0.9,
                        age: 0.0,
                        lifetime,
                        diamond: true,
                        twinkle,
                    });
                }
            }
            CursorVfx::Sonicboom => {
                let base = to.h.max(12.0);
                self.push_vfx(VfxItem::DiamondRing {
                    cx: x1,
                    cy: y1,
                    start_rx: to.w.max(4.0) * 0.6,
                    end_rx: base * 1.45,
                    start_ry: base * 0.45,
                    end_ry: base * 1.25,
                    rgb: caret_rgb,
                    age: 0.0,
                    lifetime: 0.26,
                });
            }
            CursorVfx::Ripple => {
                let base = to.h.max(12.0);
                self.push_vfx(VfxItem::Ring {
                    cx: x1,
                    cy: y1,
                    start_r: 3.0,
                    end_r: base * 1.35,
                    rgb: caret_rgb,
                    age: 0.0,
                    delay: 0.0,
                    lifetime: 0.34,
                });
                if dist > base * 1.2 {
                    self.push_vfx(VfxItem::Ring {
                        cx: x1,
                        cy: y1,
                        start_r: 2.0,
                        end_r: base * 1.05,
                        rgb: caret_rgb,
                        age: 0.0,
                        delay: 0.07,
                        lifetime: 0.32,
                    });
                }
            }
            CursorVfx::Wireframe => {
                let tc = rect_corners(to);
                let steps = if dist > to.h * 2.0 { 3 } else { 2 };
                for s in 0..steps {
                    let frac = s as f32 / steps as f32;
                    let mut quad = [(0.0, 0.0); 4];
                    for i in 0..4 {
                        quad[i] = (
                            prev_corners[i].0 + (tc[i].0 - prev_corners[i].0) * frac,
                            prev_corners[i].1 + (tc[i].1 - prev_corners[i].1) * frac,
                        );
                    }
                    self.push_vfx(VfxItem::WireQuad {
                        corners: quad,
                        rgb: caret_rgb,
                        age: 0.0,
                        lifetime: 0.22 + frac * 0.08,
                    });
                }
            }
        }
    }

    fn push_vfx(&mut self, item: VfxItem) {
        if self.vfx.len() >= MAX_VFX_ITEMS {
            self.vfx.remove(0);
        }
        self.vfx.push(item);
    }

    fn corner_points(&self) -> [(f32, f32); 4] {
        [
            (self.corners[0].x, self.corners[0].y),
            (self.corners[1].x, self.corners[1].y),
            (self.corners[2].x, self.corners[2].y),
            (self.corners[3].x, self.corners[3].y),
        ]
    }

    fn current_rect(&self, style: SmoothCaret) -> Rect {
        match style {
            SmoothCaret::Off | SmoothCaret::Kitty => self.to,
            SmoothCaret::Neovide => {
                if !self.moving {
                    return self.to;
                }
                let min_x = self.corners.iter().map(|c| c.x).fold(f32::INFINITY, f32::min);
                let max_x = self.corners.iter().map(|c| c.x).fold(f32::NEG_INFINITY, f32::max);
                let min_y = self.corners.iter().map(|c| c.y).fold(f32::INFINITY, f32::min);
                let max_y = self.corners.iter().map(|c| c.y).fold(f32::NEG_INFINITY, f32::max);
                Rect::new(min_x, min_y, (max_x - min_x).max(1.0), (max_y - min_y).max(1.0))
            }
            SmoothCaret::Snappy | SmoothCaret::Gliding => {
                let t = ease(style, self.clock.linear());
                Rect::new(
                    self.from.x + (self.to.x - self.from.x) * t,
                    self.from.y + (self.to.y - self.from.y) * t,
                    self.from.w + (self.to.w - self.from.w) * t,
                    self.from.h + (self.to.h - self.from.h) * t,
                )
            }
        }
    }

    fn snapshot(&self, style: SmoothCaret, anim: &CursorAnimationConfig) -> CaretRender {
        let opacity = match style {
            SmoothCaret::Neovide => anim.neovide_opacity(),
            SmoothCaret::Kitty => anim.kitty_opacity(),
            _ => 1.0,
        };
        let trail_color = (style == SmoothCaret::Kitty)
            .then(|| {
                anim.kitty
                    .color
                    .as_deref()
                    .and_then(CursorAnimationConfig::parse_hex_color)
                    .map(Color::hex)
            })
            .flatten();
        CaretRender {
            rect: self.current_rect(style),
            corners: self.corner_points(),
            smear: style == SmoothCaret::Neovide && self.moving,
            kitty_trail: style == SmoothCaret::Kitty && self.moving,
            opacity,
            trail_color,
            moving: self.moving,
            vfx: self.vfx.iter().filter_map(VfxItem::to_draw).collect(),
        }
    }

    /// 动画已经结束时把非弹性动画停在目标处（Neovide 弹簧与 VFX 由帧循环自行收敛）。
    pub(super) fn settle(&mut self) {
        if self.moving && self.vfx.is_empty() && self.clock.done() {
            // 仅对固定时长曲线生效；Neovide 的弹簧在 `step_motion` 中收敛。
            let tc = rect_corners(self.to);
            if self.corners.iter().enumerate().all(|(i, c)| c.settled(tc[i].0, tc[i].1)) {
                self.moving = false;
                self.from = self.to;
            }
        }
    }
}

/// 返回时间曲线在 `progress`（0 到 1）处的进度。
pub(in crate::app) fn ease(style: SmoothCaret, progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    let eased = match style {
        SmoothCaret::Off | SmoothCaret::Kitty => 1.0,
        SmoothCaret::Snappy | SmoothCaret::Neovide => {
            let root = t.cbrt();
            3.0 * root - 3.0 * root * root + t
        }
        SmoothCaret::Gliding => t * ((((-5.4 * t + 17.6) * t - 20.6) * t + 9.0) * t + 0.4),
    };
    eased.clamp(0.0, 1.0)
}

fn same_rect(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= SAME_SPOT
        && (a.y - b.y).abs() <= SAME_SPOT
        && (a.w - b.w).abs() <= SAME_SPOT
        && (a.h - b.h).abs() <= SAME_SPOT
}

fn same_size(a: Rect, b: Rect) -> bool {
    (a.w - b.w).abs() <= SAME_SPOT && (a.h - b.h).abs() <= SAME_SPOT
}

impl App {
    /// 返回光标移动的动画方式；`editor.smoothCaretMovement` 没写时不播放动画。
    pub(crate) fn smooth_caret(&self) -> SmoothCaret {
        self.config.smooth_caret_movement.unwrap_or_default()
    }

    /// 返回 Neovide 风格的光标特效；`editor.cursorVfx` 没写时关闭。
    pub(crate) fn cursor_vfx(&self) -> CursorVfx {
        self.config.cursor_vfx.unwrap_or_default()
    }

    /// 是否开启了光标移动动画或光标粒子特效。
    pub(crate) fn caret_effects_enabled(&self) -> bool {
        self.smooth_caret() != SmoothCaret::Off || self.cursor_vfx() != CursorVfx::Off
    }

    /// 兼容旧调用方（如 Markdown 预览）：推进移动动画并返回本帧光标矩形。
    pub(crate) fn advance_caret(&mut self, target: CaretTarget) -> Rect {
        self.advance_caret_frame(target).rect
    }

    /// 推进主光标动画与 VFX，返回本帧完整渲染数据。
    pub(crate) fn advance_caret_frame(&mut self, target: CaretTarget) -> CaretRender {
        let style = self.smooth_caret();
        let vfx = self.cursor_vfx();
        if style == SmoothCaret::Off && vfx == CursorVfx::Off {
            self.motion.caret_motion = None;
            return CaretRender {
                rect: target.rect,
                corners: rect_corners(target.rect),
                smear: false,
                kitty_trail: false,
                opacity: 1.0,
                trail_color: None,
                moving: false,
                vfx: Vec::new(),
            };
        }
        let caret_color = self.palette.caret;
        let anim = &self.config.cursor_animation;
        let cell_width = self.metrics.cell;
        let Some(motion) = &mut self.motion.caret_motion else {
            let m = CaretMotion::at(target);
            let snap = m.snapshot(style, anim);
            self.motion.caret_motion = Some(m);
            return snap;
        };
        motion.advance_frame(target, style, vfx, anim, cell_width, caret_color)
    }

    /// 本帧没有画出主光标：清除移动动画，下一次移动直接出现在新位置。
    pub(crate) fn caret_hidden(&mut self) {
        self.motion.caret_motion = None;
    }
}
