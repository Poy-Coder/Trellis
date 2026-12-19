//! Compare two explicitly picked versions in memory. Return only counts and
//! fixed labels. Never execute HTML, parse formulas, follow relationships,
//! extract archive paths on disk or transmit parts, digests or excerpts.
use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read},
};
use zip::ZipArchive;

const MIB: u64 = 1024 * 1024;
const MAX_EXPANDED: u64 = 48 * MIB;
const BAD_ARCHIVE: &str =
    "无法核对内部组件，可能是加密、损坏、非标准或过大的文档。请交给原端核实。";
const BAD_TEXT: &str = "需要 UTF-8 文本，且每份不超过 100,000 行。请交给原端核实。";

fn primary(ext: &str) -> Option<&'static str> {
    match ext {
        "docx" | "docm" => Some("word/document.xml"),
        "xlsx" | "xlsm" => Some("xl/workbook.xml"),
        "pptx" | "pptm" | "ppsx" => Some("ppt/presentation.xml"),
        _ => None,
    }
}
pub(super) fn limit(ext: &str) -> Option<u64> {
    match ext {
        "txt" | "md" | "markdown" | "mdown" | "html" | "htm" | "csv" | "tsv" => Some(4 * MIB),
        _ => primary(ext).map(|_| 16 * MIB),
    }
}

fn lines(bytes: &[u8]) -> Result<BTreeMap<&str, usize>> {
    let text = std::str::from_utf8(bytes).context(BAD_TEXT)?;
    ensure!(!text.contains('\0'), BAD_TEXT);
    let mut result = BTreeMap::new();
    for (i, line) in text.trim_start_matches('\u{feff}').lines().enumerate() {
        ensure!(i < 100_000, BAD_TEXT);
        if !line.trim().is_empty() {
            *result.entry(line).or_insert(0) += 1;
        }
    }
    Ok(result)
}

fn area(name: &str) -> &'static str {
    if name.starts_with("docProps/") {
        return "文档属性";
    }
    if name.ends_with(".rels") || name == "[Content_Types].xml" {
        return "文件关系与类型";
    }
    if name.contains("/media/") {
        return "图片与媒体";
    }
    if name.contains("/embeddings/") {
        return "嵌入对象";
    }
    if name.contains("/charts/") {
        return "图表";
    }
    if name.contains("/comments") || name.contains("/threadedComments/") {
        return "批注";
    }
    if name.ends_with("vbaProject.bin") {
        return "宏项目";
    }
    if name.contains("/theme/") || name.contains("/styles") {
        return "主题与样式";
    }
    if name.starts_with("word/header") || name.starts_with("word/footer") {
        return "页眉页脚";
    }
    if name.starts_with("word/footnotes") || name.starts_with("word/endnotes") {
        return "脚注与尾注";
    }
    if name.starts_with("ppt/slides/") {
        return "幻灯片";
    }
    if name.starts_with("ppt/notesSlides/") {
        return "演讲者备注";
    }
    if name.starts_with("ppt/slideMasters/") || name.starts_with("ppt/slideLayouts/") {
        return "母版与版式";
    }
    if name.starts_with("xl/worksheets/") {
        return "工作表";
    }
    if name.starts_with("xl/pivot") {
        return "数据透视表";
    }
    match name {
        "word/document.xml" => "正文与排版",
        "xl/sharedStrings.xml" => "共享文本",
        "xl/workbook.xml" => "工作簿结构",
        "ppt/presentation.xml" => "演示文稿结构",
        _ => "其他组件",
    }
}

fn parts(main: &str, bytes: &[u8]) -> Result<BTreeMap<String, [u8; 32]>> {
    let mut archive = ZipArchive::new(Cursor::new(bytes))?;
    ensure!(
        archive.len() <= 2048
            && archive.offset() == 0
            && !archive.has_duplicate_names()
            && !archive.has_overlapping_files()?,
        BAD_ARCHIVE
    );
    let mut result = BTreeMap::new();
    let mut left = MAX_EXPANDED;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        ensure!(
            !entry.encrypted() && !entry.is_symlink() && entry.name_raw().len() <= 512,
            BAD_ARCHIVE
        );
        if entry.is_dir() {
            continue;
        }
        let name = entry.name()?.into_owned();
        ensure!(
            entry.is_file()
                && !name.contains(['\\', ':', '\0'])
                && !name.split('/').any(|s| matches!(s, "" | "." | "..")),
            BAD_ARCHIVE
        );
        let size = entry.size();
        ensure!(size <= left, BAD_ARCHIVE);
        let mut digest = Sha256::new();
        // Bound actual output as well as declared sizes, including malformed ZIPs.
        let n = std::io::copy(&mut (&mut entry).take(size + 1), &mut digest)?;
        ensure!(n == size, BAD_ARCHIVE);
        left -= n;
        ensure!(
            result.insert(name, digest.finalize().into()).is_none(),
            BAD_ARCHIVE
        );
    }
    ensure!(
        result.contains_key("[Content_Types].xml") && result.contains_key(main),
        BAD_ARCHIVE
    );
    Ok(result)
}

pub(super) fn summary(ext: &str, a: &[u8], b: &[u8]) -> Result<Value> {
    let max = limit(ext).context("不支持此格式")?;
    ensure!(a.len() as u64 <= max && b.len() as u64 <= max, "文件过大");
    if a == b {
        return Ok(json!({"kind":"same"}));
    }
    if let Some(main) = primary(ext) {
        let left = parts(main, a).map_err(|_| anyhow::anyhow!(BAD_ARCHIVE))?;
        let right = parts(main, b).map_err(|_| anyhow::anyhow!(BAD_ARCHIVE))?;
        let mut groups = BTreeMap::<&str, [usize; 3]>::new();
        let names: BTreeSet<_> = left.keys().chain(right.keys()).collect();
        for name in names {
            let index = match (left.get(name), right.get(name)) {
                (Some(x), Some(y)) if x != y => 0,
                (Some(_), None) => 1,
                (None, Some(_)) => 2,
                _ => continue,
            };
            groups.entry(area(name)).or_default()[index] += 1;
        }
        let areas:Vec<_>=groups.into_iter().map(|(name,[changed,left,right])| {
            json!({"name":name,"changed":changed,"left":left,"right":right})
        }).collect();
        Ok(json!({"kind":"office","areas":areas}))
    } else {
        let left = lines(a)?;
        let right = lines(b)?;
        let common: usize = left
            .iter()
            .map(|(k, n)| right.get(k).copied().unwrap_or(0).min(*n))
            .sum();
        let count = |m: &BTreeMap<&str, usize>| m.values().sum::<usize>() - common;
        Ok(json!({"kind":"text","left":count(&left),"right":count(&right),"shared":common}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use zip::{write::SimpleFileOptions, ZipWriter};

    fn example(parts: &[(&str, &[u8])]) -> Vec<u8> {
        let mut w = ZipWriter::new(Cursor::new(Vec::new()));
        for (name, bytes) in parts {
            w.start_file(*name, SimpleFileOptions::default()).unwrap();
            w.write_all(bytes).unwrap();
        }
        w.finish().unwrap().into_inner()
    }
    #[test]
    fn plain_and_html_show_only_nonempty_line_counts() {
        let a = "\u{feff}A\r\nB\r\nB\r\n\r\n<script>text</script>";
        let b = "B\nA\nAnswer";
        for ext in ["md", "html", "csv", "txt"] {
            assert_eq!(
                summary(ext, a.as_bytes(), b.as_bytes()).unwrap(),
                json!({"kind":"text","left":2,"right":1,"shared":2})
            );
            assert_eq!(
                summary(ext, b.as_bytes(), b.as_bytes()).unwrap(),
                json!({"kind":"same"})
            );
        }
        assert!(summary("md", b"a", b"\xff").is_err());
        assert!(summary("html", b"a", b"b\0c").is_err());
        assert!(summary("csv", b"a", "row\n".repeat(100_001).as_bytes()).is_err());
        assert!(summary("txt", &vec![b'a'; 4_194_305], b"b").is_err());
        assert!(summary("pdf", b"a", b"b").is_err());
    }
    #[test]
    fn no_office_content_or_file_names_are_returned() {
        let types = ("[Content_Types].xml", b"types".as_slice());
        let body = ("word/document.xml", b"unchanged".as_slice());
        let props = ("docProps/core.xml", b"sample".as_slice());
        let a = example(&[types, body, props]);
        let b = example(&[types, body, ("docProps/core.xml", b"edited author")]);
        assert_eq!(
            summary("docx", &a, &b).unwrap(),
            json!({"kind":"office","areas":[{"name":"文档属性","changed":1,"left":0,"right":0}]})
        );
        let c = example(&[
            types,
            body,
            props,
            ("word/media/private-image.png", b"private"),
        ]);
        assert_eq!(
            summary("docx", &a, &c).unwrap(),
            json!({"kind":"office","areas":[{"name":"图片与媒体","changed":0,"left":0,"right":1}]})
        );
        let d = example(&[body, props, types]);
        assert_eq!(
            summary("docx", &a, &d).unwrap(),
            json!({"kind":"office","areas":[]})
        );
        let mut encrypted = a.clone();
        encrypted[6] |= 1;
        let offset = encrypted
            .windows(4)
            .position(|w| w == b"PK\x01\x02")
            .unwrap();
        encrypted[offset + 8] |= 1;
        for bad in [
            b"garbled".to_vec(),
            example(&[types, ("xl/workbook.xml", b"x")]),
            example(&[types, body, ("../moved", b"x")]),
            encrypted,
        ] {
            assert_eq!(
                summary("docx", &a, &bad).unwrap_err().to_string(),
                BAD_ARCHIVE
            );
        }
    }
}
