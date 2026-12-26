//! 为 WebView 提供的 SVG/资源 URL 与自定义协议处理。

use std::{
    collections::BTreeMap,
    fs,
    path::{Component, Path, PathBuf},
    sync::{
        Mutex, MutexGuard, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use nsh_core::web_resource::{WebResource, WebResourceRequest};
use percent_encoding::{NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};

/// WebView 使用的自定义协议名。
pub(super) const SCHEME_: &str = "cqbnavi";

/// 注入 SVG 视口页面的缩放/平移脚本。
///
/// Ctrl+滚轮缩放光标所在位置，中键拖动平移，Ctrl+0 复位。脚本只作用于
/// 视口页面中的内联 SVG，不改变 SVG 内的点击、链接或脚本交互。
pub(super) const VIEWER_JS_: &str = r#"
(() => {
  const root = document.querySelector('#cqb-viewport > svg');
  if (!root) return;
  if (window.__cqbNaviViewer) return;
  window.__cqbNaviViewer = true;

  let scale = 1;
  let tx = 0;
  let ty = 0;

  const apply = () => {
    root.style.transformOrigin = '0 0';
    root.style.transform = `translate(${tx}px, ${ty}px) scale(${scale})`;
  };

  const clamp = value => Math.min(20, Math.max(0.05, value));
  const zoomAt = (px, py, factor) => {
    const next = clamp(scale * factor);
    if (next === scale) return;
    tx = px - (px - tx) * (next / scale);
    ty = py - (py - ty) * (next / scale);
    scale = next;
    apply();
  };

  window.addEventListener('wheel', event => {
    if (!event.ctrlKey && !event.metaKey) return;
    event.preventDefault();
    zoomAt(event.clientX, event.clientY, Math.exp(-event.deltaY * 0.002));
  }, { passive: false, capture: true });

  window.addEventListener('keydown', event => {
    if (!(event.ctrlKey || event.metaKey)) return;
    if (event.key === '0') {
      event.preventDefault();
      scale = 1;
      tx = 0;
      ty = 0;
      apply();
    } else if (event.key === '+' || event.key === '=') {
      event.preventDefault();
      zoomAt(window.innerWidth / 2, window.innerHeight / 2, 1.2);
    } else if (event.key === '-') {
      event.preventDefault();
      zoomAt(window.innerWidth / 2, window.innerHeight / 2, 1 / 1.2);
    }
  }, true);

  let panning = false;
  let lastX = 0;
  let lastY = 0;
  window.addEventListener('mousedown', event => {
    if (event.button !== 1) return;
    event.preventDefault();
    panning = true;
    lastX = event.clientX;
    lastY = event.clientY;
  }, true);
  window.addEventListener('mousemove', event => {
    if (!panning) return;
    tx += event.clientX - lastX;
    ty += event.clientY - lastY;
    lastX = event.clientX;
    lastY = event.clientY;
    apply();
    event.preventDefault();
  }, true);
  window.addEventListener('mouseup', event => {
    if (event.button !== 1) return;
    panning = false;
    event.preventDefault();
  }, true);

  apply();
})();
"#;

/// 构造承载内联 SVG 的通用视口 HTML。
///
/// `base_url` 用于解析 SVG 内部的相对资源引用；SVG 源码中 XML 声明与 DOCTYPE
/// 之外的根 `<svg>` 元素会原样内联到 HTML。SVG 内 `<script>`/`<style>` 的
/// CDATA 包装会被去掉，因为 HTML 解析器不会在 HTML 的脚本文本里处理 CDATA。
pub(super) fn viewer_html_(svg_text: &str, base_url: Option<&str>) -> String {
    let Some(svg) = extract_svg_(svg_text) else {
        return viewer_error_html_();
    };
    let svg = svg.replace("<![CDATA[", "").replace("]]>", "");
    let mut html = String::with_capacity(svg.len() + 700);
    html.push_str("<!doctype html><html><head><meta charset=\"utf-8\">");
    if let Some(base_url) = base_url {
        html.push_str("<base href=\"");
        html.push_str(&escape_attr_(base_url));
        html.push_str("\">");
    }
    html.push_str(
        "<style>html,body{margin:0;padding:0;width:100%;height:100%;overflow:hidden;background:#fff}\
         body{position:relative;color:#495057;font-family:sans-serif}\
         #cqb-viewport{position:absolute;inset:0;overflow:hidden}\
         #cqb-viewport>svg{display:block;width:100%;height:100%}\
         #cqb-viewport>p{margin:24px}</style></head><body><div id=\"cqb-viewport\">",
    );
    html.push_str(&svg);
    html.push_str("</div></body></html>");
    html
}

/// 无法从文件文本中提取 SVG 根元素时显示的页面。
fn viewer_error_html_() -> String {
    "<!doctype html><html><head><meta charset=\"utf-8\"><style>html,body{margin:0;padding:0;width:100%;height:100%;overflow:hidden;background:#fff}body{color:#495057;font-family:sans-serif}#cqb-viewport{position:absolute;inset:0;padding:24px}</style></head><body><div id=\"cqb-viewport\"><p>无法解析 SVG：未找到 &lt;svg&gt; 根元素。</p></div></body></html>".to_owned()
}

/// 从 SVG 文件文本中提取根 `<svg>` 元素。
fn extract_svg_(source: &str) -> Option<&str> {
    let start = source.find("<svg")?;
    let closing = source[start..].rfind("</svg>")?;
    let end = start + closing + "</svg>".len();
    Some(&source[start..end])
}

/// HTML 属性值转义。
fn escape_attr_(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 自定义协议下的工作区注册表。
#[derive(Default)]
struct Registry_ {
    /// 工作区根目录到 URL host token。
    by_path_: BTreeMap<PathBuf, String>,
    /// URL host token 到工作区根目录。
    by_token_: BTreeMap<String, PathBuf>,
    /// 下一个 token 的序号。
    next_: u64,
}

/// 进程内的协议注册表。
static REGISTRY_: OnceLock<Mutex<Registry_>> = OnceLock::new();

/// 进程内唯一的请求计数，供测试与调试。
#[allow(dead_code)]
static REQUESTS_: AtomicU64 = AtomicU64::new(0u64);

/// 取得协议注册表；锁被污染时恢复内部状态。
fn registry_() -> MutexGuard<'static, Registry_> {
    REGISTRY_
        .get_or_init(|| Mutex::new(Registry_::default()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// 注册工作区并返回其 URL host token。
pub(super) fn register_workspace_(workspace: &Path) -> String {
    let canonical = fs::canonicalize(workspace).unwrap_or_else(|_| workspace.to_path_buf());
    let mut registry_ = registry_();
    if let Some(token) = registry_.by_path_.get(&canonical) {
        return token.clone();
    }
    registry_.next_ += 1;
    let token = format!("w{:x}", registry_.next_);
    registry_.by_path_.insert(canonical.clone(), token.clone());
    registry_.by_token_.insert(token.clone(), canonical);
    token
}

/// 构造一个文件的 WebView URL。
pub(super) fn svg_url_(workspace: &Path, file: &Path) -> Result<String, String> {
    let relative = file.strip_prefix(workspace).map_err(|_| {
        format!(
            "文件 {} 不在工作区 {} 内",
            file.display(),
            workspace.display()
        )
    })?;
    let mut encoded = Vec::new();
    for component in relative.components() {
        match component {
            Component::Normal(part) => {
                let part = part
                    .to_str()
                    .ok_or_else(|| format!("路径不是 UTF-8：{}", file.display()))?;
                encoded.push(utf8_percent_encode(part, NON_ALPHANUMERIC).to_string());
            }
            Component::CurDir => {}
            _ => return Err(format!("路径含有不支持的组成：{}", file.display())),
        }
    }
    if encoded.is_empty() {
        return Err(format!("文件路径为空：{}", file.display()));
    }
    let token = register_workspace_(workspace);
    Ok(format!("{SCHEME_}://{token}/{}", encoded.join("/")))
}

/// 解析自定义协议 URL，返回 host token 与百分号解码后的相对路径。
fn parse_request_(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix(&format!("{SCHEME_}://"))?;
    let (host, path) = rest.split_once('/')?;
    let path = path.split(['?', '#']).next().unwrap_or(path);
    let relative = percent_decode_str(path).decode_utf8().ok()?.into_owned();
    if relative.is_empty() {
        return None;
    }
    Some((host.to_ascii_lowercase(), relative))
}

/// 把相对路径解析为工作区内存在的文件，拒绝逃逸工作区的路径。
fn resolve_asset_(root: &Path, relative: &str) -> Result<PathBuf, String> {
    let relative = PathBuf::from(relative);
    if relative.is_absolute() {
        return Err("资源路径不能是绝对路径".into());
    }
    if relative.components().any(|component| {
        matches!(
            component,
            Component::Normal(part) if part == ".git" || part == ".cqb"
        )
    }) {
        return Err("资源路径不能指向 .git 或 .cqb".into());
    }
    let root = fs::canonicalize(root)
        .map_err(|error| format!("无法规范化工作区 {}：{error}", root.display()))?;
    let candidate = root.join(relative);
    let candidate = fs::canonicalize(&candidate)
        .map_err(|error| format!("无法读取资源 {}：{error}", candidate.display()))?;
    if !candidate.starts_with(&root) {
        return Err("资源路径逃逸工作区".into());
    }
    if !candidate.is_file() {
        return Err("资源不是文件".into());
    }
    Ok(candidate)
}

/// 按扩展名推断响应 MIME 类型。
fn mime_type_(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .as_deref()
    {
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("css") => "text/css",
        Some("js") => "text/javascript",
        Some("json") => "application/json",
        Some("html" | "htm") => "text/html",
        Some("xml") => "application/xml",
        Some("woff") => "font/woff",
        Some("woff2") => "font/woff2",
        Some("ttf") => "font/ttf",
        Some("otf") => "font/otf",
        Some("txt") => "text/plain",
        _ => "application/octet-stream",
    }
}

/// 处理一次自定义协议请求。
pub(super) fn serve_(request: WebResourceRequest) {
    if request.method() != "GET" {
        request.fail();
        return;
    }
    let Some((token, relative)) = parse_request_(request.url()) else {
        request.fail();
        return;
    };
    let root = registry_().by_token_.get(&token).cloned();
    let Some(root) = root else {
        request.fail();
        return;
    };
    REQUESTS_.fetch_add(1, Ordering::Relaxed);
    std::thread::spawn(move || {
        if request.is_cancelled() {
            return;
        }
        let path = match resolve_asset_(&root, &relative) {
            Ok(path) => path,
            Err(_) => {
                request.fail();
                return;
            }
        };
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                request.fail();
                return;
            }
        };
        request.respond(WebResource::new(mime_type_(&path), bytes));
    });
}

#[cfg(test)]
mod tests_ {
    use std::sync::atomic::AtomicU64 as TestAtomicU64;

    use super::*;

    static NEXT_TEMP_: TestAtomicU64 = TestAtomicU64::new(0u64);

    /// 测试目标：自定义协议 URL 能编码路径并按协议解析回工作区相对路径。
    /// Test goal: custom-scheme URLs encode paths and parse back into workspace-relative paths.
    ///
    /// - 手段：创建临时工作区和含空格的文件，生成 URL 后调用解析函数。
    /// - 判定：URL 包含自定义协议；解析出的相对路径还原为原始文件相对路径。
    /// - Method: create a temporary workspace with a file whose name has a space, generate the
    ///   URL and parse it.
    /// - Verdict: the URL uses the custom scheme and the parsed relative path restores the
    ///   original path.
    #[test]
    fn svg_url_round_trips_space_in_path_() {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let workspace =
            std::env::temp_dir().join(format!("cqb_navi_svg_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&workspace);
        fs::create_dir_all(workspace.join("dir with space")).expect("应创建目录");
        let file = workspace.join("dir with space").join("graph one.svg");
        fs::write(&file, "<svg/>").expect("应写入 SVG");
        let url = svg_url_(&workspace, &file).expect("应生成 URL");
        assert!(url.starts_with("cqbnavi://"));
        assert!(url.contains("graph%20one"));
        let (_, relative) = parse_request_(&url).expect("应能解析 URL");
        assert_eq!(relative, "dir with space/graph one.svg");
        assert!(resolve_asset_(&workspace, &relative).is_ok());
        let _ = fs::remove_dir_all(&workspace);
    }

    /// 测试目标：资源解析拒绝目录逃逸与 `.git`/`.cqb` 内部路径。
    /// Test goal: resource resolution rejects directory escapes and `.git`/`.cqb` internals.
    ///
    /// - 手段：创建临时工作区与外部文件，分别解析正常路径、`../` 路径和 `.git` 路径。
    /// - 判定：正常路径成功；逃逸路径与内部目录路径失败。
    /// - Method: create a temporary workspace and an outside file, then resolve a normal path,
    ///   a `../` path and a `.git` path.
    /// - Verdict: the normal path succeeds; escaping and internal paths fail.
    #[test]
    fn resolve_asset_rejects_escapes_and_internal_dirs_() {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("cqb_navi_asset_{}_{id}", std::process::id()));
        let workspace = base.join("workspace");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(workspace.join(".git")).expect("应创建 .git");
        fs::write(workspace.join("ok.svg"), "<svg/>").expect("应写入 SVG");
        fs::write(base.join("outside.svg"), "<svg/>").expect("应写入外部 SVG");
        fs::write(workspace.join(".git").join("config"), "x").expect("应写入 git config");
        assert!(resolve_asset_(&workspace, "ok.svg").is_ok());
        assert!(resolve_asset_(&workspace, "../outside.svg").is_err());
        assert!(resolve_asset_(&workspace, ".git/config").is_err());
        let _ = fs::remove_dir_all(&base);
    }

    /// 测试目标：视口 HTML 只嵌入 SVG 根元素，支持基础路径并去掉 XML 包装与 CDATA。
    /// Test goal: the viewport HTML embeds only the SVG root, includes the base URL and strips
    /// XML wrappers and CDATA.
    ///
    /// - 手段：用带 XML 声明、DOCTYPE、脚本和样式 CDATA 的 SVG 调用 `viewer_html_`。
    /// - 判定：输出包含内联 SVG 与转义后的 `<base>`，不含 XML 声明、DOCTYPE 或 CDATA 标记。
    /// - Method: call `viewer_html_` with SVG text containing an XML declaration, DOCTYPE,
    ///   script and style CDATA.
    /// - Verdict: the output contains the inline SVG and escaped `<base>`, and no XML
    ///   declaration, DOCTYPE or CDATA markers.
    #[test]
    fn viewer_html_embeds_svg_and_base_() {
        let svg = "<?xml version=\"1.0\"?>\n<!DOCTYPE svg PUBLIC \"-//W3C//DTD SVG 1.1//EN\" \
            \"http://www.w3.org/Graphics/SVG/1.1/DTD/svg11.dtd\">\n\
            <svg xmlns=\"http://www.w3.org/2000/svg\"><style><![CDATA[.x{}]]></style>\
            <script><![CDATA[go()]]></script></svg>";
        let html = viewer_html_(svg, Some("cqbnavi://w1/demo.svg?x=1&y=2"));
        assert!(html.starts_with("<!doctype html>"));
        assert!(html.contains("<base href=\"cqbnavi://w1/demo.svg?x=1&amp;y=2\">"));
        assert!(html.contains("<svg xmlns=\"http://www.w3.org/2000/svg\">"));
        assert!(html.contains(".x{}"));
        assert!(html.contains("go()"));
        assert!(!html.contains("<?xml"));
        assert!(!html.contains("<!DOCTYPE svg"));
        assert!(!html.contains("<![CDATA["));
        assert!(!html.contains("]]>"));
    }

    /// 测试目标：缺少 SVG 根元素时显示可读错误页。
    /// Test goal: missing SVG root markup produces a readable error page.
    ///
    /// - 手段：把非 SVG 文本交给 `viewer_html_`。
    /// - 判定：输出包含中文错误提示且仍带视口容器。
    /// - Method: pass non-SVG text to `viewer_html_`.
    /// - Verdict: the output contains the Chinese error message and the viewport container.
    #[test]
    fn viewer_html_reports_missing_svg_() {
        let html = viewer_html_("not an svg document", None);
        assert!(html.contains("无法解析 SVG"));
        assert!(html.contains("id=\"cqb-viewport\""));
    }
}
