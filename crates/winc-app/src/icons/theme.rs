//! VS Code 风格的外部 PNG 图标主题加载与按需缓存渲染。
//!
//! 主题目录位于便携版 `data/icon-themes/<name>/` 或用户配置目录 `icon-themes/<name>/`
//! （也支持在 `ui.iconTheme` 中直接填写绝对目录路径），目录内包含标准 VS Code 格式的
//! `icon-theme.json`（其中 `iconPath` 指向预光栅化的 PNG 文件）。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use cpui_render::{Frame, Rect};
use winc_config::Json;
use winc_preview::image::{self, Pixels};

use crate::theme::Palette;

#[derive(Default)]
struct ThemeLookup {
    file: Option<String>,
    folder: Option<String>,
    folder_expanded: Option<String>,
    file_names: HashMap<String, String>,
    file_extensions: HashMap<String, String>,
    language_ids: HashMap<String, String>,
    folder_names: HashMap<String, String>,
    folder_names_expanded: HashMap<String, String>,
}

impl ThemeLookup {
    fn from_object(obj: &std::collections::BTreeMap<String, Json>) -> Self {
        let mut out = Self {
            file: obj.get("file").and_then(Json::as_str).map(str::to_owned),
            folder: obj.get("folder").and_then(Json::as_str).map(str::to_owned),
            folder_expanded: obj
                .get("folderExpanded")
                .and_then(Json::as_str)
                .map(str::to_owned),
            ..Self::default()
        };
        read_lower_map(obj.get("fileNames"), &mut out.file_names);
        read_lower_map(obj.get("fileExtensions"), &mut out.file_extensions);
        read_lower_map(obj.get("languageIds"), &mut out.language_ids);
        read_lower_map(obj.get("folderNames"), &mut out.folder_names);
        read_lower_map(obj.get("folderNamesExpanded"), &mut out.folder_names_expanded);
        out
    }
}

fn read_lower_map(value: Option<&Json>, out: &mut HashMap<String, String>) {
    let Some(obj) = value.and_then(Json::as_object) else {
        return;
    };
    for (k, v) in obj {
        if let Some(id) = v.as_str() {
            out.insert(k.to_ascii_lowercase(), id.to_owned());
        }
    }
}

struct LoadedTheme {
    definitions: HashMap<String, PathBuf>,
    base: ThemeLookup,
    light: Option<ThemeLookup>,
    cache: HashMap<(String, u32), Option<Arc<Pixels>>>,
}

impl LoadedTheme {
    fn load(manifest_path: &Path) -> Option<Self> {
        let base_dir = manifest_path.parent()?;
        let text = std::fs::read_to_string(manifest_path).ok()?;
        let json = Json::parse(&text)?;
        let obj = json.as_object()?;

        let mut definitions = HashMap::new();
        if let Some(defs) = obj.get("iconDefinitions").and_then(Json::as_object) {
            for (id, def) in defs {
                if let Some(rel) = def
                    .as_object()
                    .and_then(|d| d.get("iconPath"))
                    .and_then(Json::as_str)
                {
                    let rel_clean = rel.trim_start_matches("./");
                    definitions.insert(id.clone(), base_dir.join(rel_clean));
                }
            }
        }
        if definitions.is_empty() {
            return None;
        }

        let base = ThemeLookup::from_object(obj);
        let light = obj
            .get("light")
            .and_then(Json::as_object)
            .map(ThemeLookup::from_object);

        Some(Self {
            definitions,
            base,
            light,
            cache: HashMap::new(),
        })
    }

    fn resolve_file(&self, file_name: &str, is_light: bool) -> Option<&str> {
        let lower = file_name.to_ascii_lowercase();

        // 1. 精确文件名匹配（浅色主题优先查 light 覆写）。
        if is_light
            && let Some(light) = &self.light
            && let Some(id) = light.file_names.get(&lower)
        {
            return Some(id.as_str());
        }
        if let Some(id) = self.base.file_names.get(&lower) {
            return Some(id.as_str());
        }

        // 2. 多段扩展名匹配（从最长后缀到最短后缀，例如 foo.test.d.ts -> test.d.ts / d.ts / ts）。
        let mut rest = lower.as_str();
        while let Some((_, tail)) = rest.split_once('.') {
            if tail.is_empty() {
                break;
            }
            if is_light
                && let Some(light) = &self.light
                && let Some(id) = light.file_extensions.get(tail)
            {
                return Some(id.as_str());
            }
            if let Some(id) = self.base.file_extensions.get(tail) {
                return Some(id.as_str());
            }
            rest = tail;
        }

        // 3. languageIds 匹配：VS Code 主题将主流语言（.py/.cpp/.rs/.ts/.js 等）放在 languageIds 中。
        if let Some(lid) = filename_to_language_id(&lower)
            && let Some(id) = self.lookup_language_id(lid, is_light)
        {
            return Some(id);
        }
        let mut rest = lower.as_str();
        while let Some((_, tail)) = rest.split_once('.') {
            if tail.is_empty() {
                break;
            }
            if let Some(id) = self.lookup_language_id(tail, is_light) {
                return Some(id);
            }
            if let Some(lid) = extension_to_language_id(tail)
                && let Some(id) = self.lookup_language_id(lid, is_light)
            {
                return Some(id);
            }
            rest = tail;
        }

        // 4. 默认文件图标。
        if is_light
            && let Some(light) = &self.light
            && let Some(id) = light.file.as_deref()
        {
            return Some(id);
        }
        self.base.file.as_deref()
    }

    fn lookup_language_id(&self, lid: &str, is_light: bool) -> Option<&str> {
        if is_light
            && let Some(light) = &self.light
            && let Some(id) = light.language_ids.get(lid)
        {
            return Some(id.as_str());
        }
        self.base.language_ids.get(lid).map(String::as_str)
    }

    fn resolve_folder(&self, folder_name: &str, expanded: bool, is_light: bool) -> Option<&str> {
        let lower = folder_name.to_ascii_lowercase();

        if expanded {
            if is_light
                && let Some(light) = &self.light
                && let Some(id) = light.folder_names_expanded.get(&lower)
            {
                return Some(id.as_str());
            }
            if let Some(id) = self.base.folder_names_expanded.get(&lower) {
                return Some(id.as_str());
            }
        }

        if is_light
            && let Some(light) = &self.light
            && let Some(id) = light.folder_names.get(&lower)
        {
            return Some(id.as_str());
        }
        if let Some(id) = self.base.folder_names.get(&lower) {
            return Some(id.as_str());
        }

        if expanded {
            if is_light
                && let Some(light) = &self.light
                && let Some(id) = light.folder_expanded.as_deref()
            {
                return Some(id);
            }
            if let Some(id) = self.base.folder_expanded.as_deref() {
                return Some(id);
            }
        }

        if is_light
            && let Some(light) = &self.light
            && let Some(id) = light.folder.as_deref()
        {
            return Some(id);
        }
        self.base.folder.as_deref()
    }

    fn bitmap(&mut self, icon_id: &str, px_size: u32) -> Option<Arc<Pixels>> {
        let key = (icon_id.to_owned(), px_size);
        if let Some(cached) = self.cache.get(&key) {
            return cached.clone();
        }
        let loaded = self
            .definitions
            .get(icon_id)
            .and_then(|path| std::fs::read(path).ok())
            .and_then(|bytes| image::decode_bytes(&bytes).ok())
            .map(|px| {
                if px.width == px_size && px.height == px_size {
                    Arc::new(px)
                } else {
                    Arc::new(image::resize(&px, px_size, px_size))
                }
            });
        self.cache.insert(key, loaded.clone());
        loaded
    }
}

#[derive(Default)]
struct IconThemeState {
    name: Option<String>,
    loaded: Option<LoadedTheme>,
}

static STATE: OnceLock<Mutex<IconThemeState>> = OnceLock::new();

fn state() -> &'static Mutex<IconThemeState> {
    STATE.get_or_init(|| Mutex::new(IconThemeState::default()))
}

fn find_manifest(name: &str) -> Option<PathBuf> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.eq_ignore_ascii_case("default")
        || trimmed.eq_ignore_ascii_case("off")
        || trimmed.eq_ignore_ascii_case("none")
    {
        return None;
    }

    let direct = Path::new(trimmed);
    if direct.is_file() {
        return Some(direct.to_path_buf());
    }
    if direct.is_dir() {
        let m = direct.join("icon-theme.json");
        if m.is_file() {
            return Some(m);
        }
    }

    if let Some(dir) = winc_config::files::icon_themes_dir() {
        let m = dir.join(trimmed).join("icon-theme.json");
        if m.is_file() {
            return Some(m);
        }
    }
    None
}

/// 根据 `ui.iconTheme` 切换当前文件/目录图标主题；为 `None`、空或 `"default"` 时恢复内置线条图标。
pub fn set_icon_theme(name: Option<&str>) {
    let normalized = name
        .map(str::trim)
        .filter(|s| {
            !s.is_empty()
                && !s.eq_ignore_ascii_case("default")
                && !s.eq_ignore_ascii_case("off")
                && !s.eq_ignore_ascii_case("none")
        })
        .map(str::to_owned);

    let mut guard = state()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if guard.name == normalized && (normalized.is_none() || guard.loaded.is_some()) {
        return;
    }
    guard.name = normalized.clone();
    guard.loaded = normalized
        .as_deref()
        .and_then(find_manifest)
        .and_then(|path| LoadedTheme::load(&path));
}

fn palette_is_light(p: &Palette) -> bool {
    let c = p.editor_bg;
    let luma = 0.2126 * f32::from(c.r) + 0.7152 * f32::from(c.g) + 0.0722 * f32::from(c.b);
    luma > 140.0
}

/// 尝试使用当前图标主题绘制文件图标；未启用主题或未命中时返回 `false`，交由调用方回退到内置图标。
pub fn draw_themed_file(
    frame: &mut Frame<'_>,
    p: &Palette,
    (x, cy): (f32, f32),
    file_name: &str,
    clip: Rect,
) -> bool {
    draw_themed_file_sized(frame, p, (x, cy), file_name, 15.0, clip)
}

/// 指定逻辑尺寸绘制主题文件图标；未启用主题或未命中时返回 `false`。
pub fn draw_themed_file_sized(
    frame: &mut Frame<'_>,
    p: &Palette,
    (x, cy): (f32, f32),
    file_name: &str,
    logical: f32,
    clip: Rect,
) -> bool {
    let scale = frame.scale().max(1.0);
    let px_size = (logical * scale).round().clamp(12.0, 48.0) as u32;
    let is_light = palette_is_light(p);

    let bitmap = {
        let mut guard = state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(theme) = guard.loaded.as_mut() else {
            return false;
        };
        let Some(id) = theme.resolve_file(file_name, is_light).map(str::to_owned) else {
            return false;
        };
        theme.bitmap(&id, px_size)
    };

    let Some(px) = bitmap else {
        return false;
    };
    let left = (x - (logical - super::FILE_WIDTH) * 0.5).round();
    let top = (cy - logical * 0.5).round();
    frame.pixels((left, top), px.width, px.height, &px.rgba, clip);
    true
}

/// 尝试使用当前图标主题绘制目录图标；未启用主题或未命中时返回 `false`，交由调用方回退到内置图标。
pub fn draw_themed_folder(
    frame: &mut Frame<'_>,
    p: &Palette,
    (x, cy): (f32, f32),
    folder_name: &str,
    expanded: bool,
    clip: Rect,
) -> bool {
    draw_themed_folder_sized(frame, p, (x, cy), folder_name, expanded, 15.0, clip)
}

/// 指定逻辑尺寸绘制主题目录图标；未启用主题或未命中时返回 `false`。
pub fn draw_themed_folder_sized(
    frame: &mut Frame<'_>,
    p: &Palette,
    (x, cy): (f32, f32),
    folder_name: &str,
    expanded: bool,
    logical: f32,
    clip: Rect,
) -> bool {
    let scale = frame.scale().max(1.0);
    let px_size = (logical * scale).round().clamp(12.0, 48.0) as u32;
    let is_light = palette_is_light(p);

    let bitmap = {
        let mut guard = state()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let Some(theme) = guard.loaded.as_mut() else {
            return false;
        };
        let Some(id) = theme
            .resolve_folder(folder_name, expanded, is_light)
            .map(str::to_owned)
        else {
            return false;
        };
        theme.bitmap(&id, px_size)
    };

    let Some(px) = bitmap else {
        return false;
    };
    let left = (x - (logical - 14.0) * 0.5).round();
    let top = (cy - logical * 0.5).round();
    frame.pixels((left, top), px.width, px.height, &px.rgba, clip);
    true
}

fn filename_to_language_id(lower_name: &str) -> Option<&'static str> {
    match lower_name {
        "dockerfile" | "containerfile" => Some("docker"),
        "makefile" | "gnumakefile" => Some("makefile"),
        "cmakelists.txt" => Some("cmake"),
        "gemfile" | "rakefile" | "vagrantfile" | "podfile" | "fastfile" => Some("ruby"),
        ".bashrc" | ".bash_profile" | ".zshrc" | ".zprofile" | ".profile" => Some("shellscript"),
        _ => None,
    }
}

fn extension_to_language_id(ext: &str) -> Option<&'static str> {
    match ext {
        "py" | "pyw" | "pyi" | "pyc" => Some("python"),
        "cc" | "cxx" | "c++" | "hpp" | "hh" | "hxx" | "h++" | "inl" | "ipp" => Some("cpp"),
        "rs" => Some("rust"),
        "js" | "mjs" | "cjs" => Some("javascript"),
        "jsx" => Some("javascriptreact"),
        "ts" | "mts" | "cts" => Some("typescript"),
        "tsx" => Some("typescriptreact"),
        "htm" | "xhtml" => Some("html"),
        "yml" => Some("yaml"),
        "md" | "mkd" => Some("markdown"),
        "sh" | "bash" | "zsh" | "ksh" => Some("shellscript"),
        "ps1" | "psm1" | "psd1" => Some("powershell"),
        "cmd" => Some("bat"),
        "kt" | "kts" => Some("kotlin"),
        "cs" | "csx" => Some("csharp"),
        "fs" | "fsi" | "fsx" => Some("fsharp"),
        "rb" | "erb" => Some("ruby"),
        "pl" | "pm" => Some("perl"),
        "jl" => Some("julia"),
        "m" => Some("objective-c"),
        "mm" => Some("objective-cpp"),
        "gql" => Some("graphql"),
        "ex" | "exs" => Some("elixir"),
        "erl" | "hrl" => Some("erlang"),
        "hs" | "lhs" => Some("haskell"),
        "ml" | "mli" => Some("ocaml"),
        "clj" | "cljs" | "cljc" | "edn" => Some("clojure"),
        "sol" => Some("solidity"),
        "rst" => Some("restructuredtext"),
        "bib" => Some("bibtex"),
        "cfg" | "conf" => Some("ini"),
        "txt" => Some("plaintext"),
        "log" => Some("log"),
        "asm" | "s" => Some("asm"),
        "tf" | "tfvars" => Some("terraform"),
        "ps" => Some("postscript"),
        "tex" => Some("latex"),
        "sv" | "svh" => Some("systemverilog"),
        "vhd" | "vhdl" => Some("vhdl"),
        "cu" | "cuh" => Some("cuda-cpp"),
        "glsl" | "vert" | "frag" => Some("glsl"),
        "wgsl" => Some("wgsl"),
        "hlsl" => Some("hlsl"),
        "nix" => Some("nix"),
        "nu" => Some("nushell"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolves_language_ids_for_common_extensions() {
        let manifest = Path::new("/working_dir/c_66b74c9ff3e7de86/artifacts/file_generation/ttl=63d/intermediate/vscode-icons/pack/icon-theme.json");
        if !manifest.is_file() {
            return;
        }
        let theme = LoadedTheme::load(manifest).expect("load vscode-icons manifest");
        assert_eq!(theme.resolve_file("main.py", false), Some("_f_python"));
        assert_eq!(theme.resolve_file("main.cpp", false), Some("_f_cpp"));
        assert_eq!(theme.resolve_file("main.cc", false), Some("_f_cpp"));
        assert_eq!(theme.resolve_file("main.c", false), Some("_f_c"));
        assert_eq!(theme.resolve_file("header.hpp", false), Some("_f_cppheader"));
        assert_eq!(theme.resolve_file("lib.rs", false), Some("_f_rust"));
        assert_eq!(theme.resolve_file("app.ts", false), Some("_f_typescript"));
        assert_eq!(theme.resolve_file("app.tsx", false), Some("_f_reactts"));
        assert_eq!(theme.resolve_file("app.js", false), Some("_f_js"));
        assert_eq!(theme.resolve_file("app.jsx", false), Some("_f_reactjs"));
        assert_eq!(theme.resolve_file("main.go", false), Some("_f_go"));
        assert_eq!(theme.resolve_file("README.md", false), Some("_f_markdown"));
        assert_eq!(theme.resolve_file("run.sh", false), Some("_f_shell"));
        assert_eq!(theme.resolve_file("config.yml", false), Some("_f_yaml"));
        assert_eq!(theme.resolve_file("Cargo.toml", false), Some("_f_cargo"));
    }
}
