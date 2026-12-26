//! 文档读取与查看类型判定。

use std::{fs, path::Path};

/// 一个已读取到内存的文档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum LoadedDocument_ {
    /// 作为文本在编辑器中展示。
    Code {
        /// 文件全文。
        text_: String,
        /// 编辑器语法语言；仅 Rust 文件设置为 `rust`。
        language_: Option<String>,
    },
    /// 作为 SVG 文档交给 WebView；保留原始文本。
    Svg {
        /// SVG 文件文本。
        text_: String,
    },
    /// 二进制或非 UTF-8 文件，不预览内容。
    Binary,
}

/// 读取文件并判定展示方式。
pub(super) fn load_document_(path: &Path) -> Result<LoadedDocument_, String> {
    let metadata =
        fs::metadata(path).map_err(|error| format!("无法读取文件 {}：{error}", path.display()))?;
    if !metadata.is_file() {
        return Err(format!("不是文件：{}", path.display()));
    }
    let bytes =
        fs::read(path).map_err(|error| format!("无法读取文件 {}：{error}", path.display()))?;
    if path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("svg"))
    {
        return Ok(LoadedDocument_::Svg {
            text_: String::from_utf8_lossy(&bytes).into_owned(),
        });
    }
    let text = match String::from_utf8(bytes) {
        Ok(text) if !text.contains('\0') => text,
        _ => return Ok(LoadedDocument_::Binary),
    };
    let language = path
        .extension()
        .and_then(|extension| extension.to_str())
        .is_some_and(|extension| extension.eq_ignore_ascii_case("rs"))
        .then(|| "rust".to_owned());
    Ok(LoadedDocument_::Code {
        text_: text,
        language_: language,
    })
}

#[cfg(test)]
mod tests_ {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static NEXT_TEMP_: AtomicU64 = AtomicU64::new(0u64);

    /// 测试目标：按扩展名和内容区分文本、SVG 与二进制文件。
    /// Test goal: distinguish text, SVG and binary files by extension and contents.
    ///
    /// - 手段：在临时目录写入 `.rs`、`.txt`、`.svg` 与含非 UTF-8 字节的文件，逐个调用
    ///   `load_document_`。
    /// - 判定：Rust 文件带 `rust` 语言；普通文本无语言；SVG 返回 `Svg`；非 UTF-8 返回
    ///   `Binary`；缺失文件返回错误。
    /// - Method: write `.rs`, `.txt`, `.svg` and non-UTF-8 files in a temporary directory and
    ///   call `load_document_` for each.
    /// - Verdict: the Rust file has the `rust` language; plain text has none; SVG returns
    ///   `Svg`; non-UTF-8 returns `Binary`; a missing file returns an error.
    #[test]
    fn load_document_classifies_files_() {
        let id = NEXT_TEMP_.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("cqb_navi_document_{}_{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("临时目录应可创建");
        fs::write(dir.join("main.rs"), "fn main() {}\n").expect("应写入 Rust 文件");
        fs::write(dir.join("notes.txt"), "hello").expect("应写入文本文件");
        fs::write(dir.join("graph.svg"), "<svg/>").expect("应写入 SVG 文件");
        fs::write(dir.join("binary.dat"), [0xff, 0xfe, 0x00]).expect("应写入二进制文件");

        assert_eq!(
            load_document_(&dir.join("main.rs")).expect("Rust 文件应可读取"),
            LoadedDocument_::Code {
                text_: "fn main() {}\n".to_owned(),
                language_: Some("rust".to_owned()),
            }
        );
        assert!(matches!(
            load_document_(&dir.join("notes.txt")).expect("文本文件应可读取"),
            LoadedDocument_::Code {
                language_: None,
                ..
            }
        ));
        assert_eq!(
            load_document_(&dir.join("graph.svg")).expect("SVG 应可读取"),
            LoadedDocument_::Svg {
                text_: "<svg/>".to_owned(),
            }
        );
        assert_eq!(
            load_document_(&dir.join("binary.dat")).expect("二进制应可读取"),
            LoadedDocument_::Binary
        );
        assert!(load_document_(&dir.join("missing.rs")).is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
