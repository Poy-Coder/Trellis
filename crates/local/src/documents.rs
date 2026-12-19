//! A file name may identify a document, never permission to change it.
pub fn extension(name: &str) -> Option<String> {
    if name.starts_with(['.', '~']) || name.contains(['/', '\\']) {
        return None;
    }
    let name = name.to_ascii_lowercase();
    let document = |s: &str| {
        matches!(
            s,
            "md" | "markdown"
                | "mdown"
                | "txt"
                | "rtf"
                | "html"
                | "htm"
                | "mhtml"
                | "pdf"
                | "doc"
                | "docx"
                | "docs"
                | "docm"
                | "wps"
                | "odt"
                | "pages"
                | "xls"
                | "xlsx"
                | "xlxs"
                | "xlsm"
                | "xlsb"
                | "csv"
                | "tsv"
                | "ods"
                | "numbers"
                | "et"
                | "ppt"
                | "pptx"
                | "pptm"
                | "pps"
                | "ppsx"
                | "odp"
                | "keynote"
                | "dps"
                | "epub"
        )
    };
    let (stem, ext) = name.rsplit_once('.')?;
    if !stem.is_empty() && document(ext) {
        return Some(ext.into());
    }
    // Only a known backup wrapper may follow the document suffix.
    for marker in [".bak", ".backup", ".old", ".orig", ".备份"] {
        if let Some((main, tail)) = name.rsplit_once(marker) {
            if tail.len() <= 24
                && (tail.is_empty()
                    || (tail.chars().any(|c| c.is_ascii_digit())
                        && tail
                            .chars()
                            .all(|c| c.is_ascii_digit() || "-_ .".contains(c))))
            {
                let (stem, ext) = main.rsplit_once('.')?;
                if !stem.is_empty() && document(ext) {
                    return Some(ext.into());
                }
            }
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn documents_and_backup_wrappers_only() {
        for (name, ext) in [
            ("客户交付.DOCX", "docx"),
            ("周报.MD.bak-20261102", "md"),
            ("表.XLSX.old", "xlsx"),
            ("报告.html", "html"),
            ("汇报.pptx", "pptx"),
            ("预算.xlsm", "xlsm"),
        ] {
            assert_eq!(extension(name).as_deref(), Some(ext))
        }
        for name in [
            "~$预算.xlsx",
            ".secrets.txt",
            "测试.html.exe",
            "a.txt.bak.cmd",
            "draft.ps1.old",
            "/tmp/file.pdf",
            "a.key",
            "a.bak",
            "报告.docx.zip",
        ] {
            assert!(extension(name).is_none());
        }
    }
}
