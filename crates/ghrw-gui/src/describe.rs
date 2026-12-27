//! PR descriptions, made ready for the Markdown widget: GitHub drops
//! comments, reads HTML and keeps line breaks, and the widget does not.
//! The same rules as the macOS app's `Markdown.swift`.

use regex::{Captures, Regex};
use std::sync::LazyLock;

static IMG: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)<img\b[^>]*\bsrc="([^"]+)"[^>]*>"#).unwrap());
static IMAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!\[([^\]]*)\]\(([^)\s]+)[^)]*\)").unwrap());
static TAG: LazyLock<Regex> = LazyLock::new(|| {
    let tags = "a|b|br|center|code|details|div|em|h[1-6]|hr|i|img|kbd|li|ol|p|picture|source|span|strong|sub|summary|sup|table|tbody|td|th|thead|tr|ul|video";
    Regex::new(&format!(r"(?i)</?(?:{tags})\b[^>]*>")).unwrap()
});
static BARE_URL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(^|[^(\[<"'=\w/])(https?://[^\s<>()\[\]、。，．）」]+)"#).unwrap()
});

/// `source` as plain CommonMark. Images become links.
pub fn prepare(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut fence: Option<&str> = None;
    let mut in_comment = false;
    for raw in source.lines() {
        let trimmed = raw.trim();
        if let Some(mark) = fence {
            if trimmed.starts_with(mark) {
                fence = None;
            }
            out.push_str(raw);
            out.push('\n');
            continue;
        }
        let line = without_html(&without_comments(raw, &mut in_comment));
        let text = line.trim();
        if text.is_empty() {
            // A line that held only a comment or tags is not a blank line.
            if trimmed.is_empty() {
                out.push('\n');
            }
            continue;
        }
        if trimmed.starts_with("<details") {
            // Starts a new block on GitHub, even right under a quote.
            out.push('\n');
        }
        fence = ["```", "~~~"].into_iter().find(|m| text.starts_with(m));
        out.push_str(line.trim_end());
        if fence.is_none() && !text.starts_with('|') {
            // GitHub breaks lines in a description where its author did.
            out.push_str("  ");
        }
        out.push('\n');
    }
    out
}

fn without_comments(line: &str, in_comment: &mut bool) -> String {
    let mut rest = line;
    let mut kept = String::new();
    loop {
        if *in_comment {
            let Some((_, after)) = rest.split_once("-->") else {
                return kept;
            };
            *in_comment = false;
            rest = after;
        } else if let Some((before, after)) = rest.split_once("<!--") {
            kept.push_str(before);
            *in_comment = true;
            rest = after;
        } else {
            kept.push_str(rest);
            return kept;
        }
    }
}

/// What is inside backquotes stays as it is.
fn without_html(line: &str) -> String {
    let parts: Vec<&str> = line.split('`').collect();
    let last = parts.len() - 1;
    let cleaned: Vec<String> = parts
        .iter()
        .enumerate()
        // An odd number of backquotes: the last one opens nothing.
        .map(|(i, part)| {
            if i % 2 == 1 && i < last {
                return part.to_string();
            }
            let s = IMG.replace_all(part, "[画像]($1)");
            let s = IMAGE.replace_all(&s, |c: &Captures| match &c[1] {
                "" => format!("[画像]({})", &c[2]),
                alt => format!("[画像: {alt}]({})", &c[2]),
            });
            let s = TAG.replace_all(&s, "");
            BARE_URL.replace_all(&s, "$1<$2>").into_owned()
        })
        .collect();
    cleaned.join("`")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Without the trailing spaces that keep the line breaks.
    fn lines(source: &str) -> Vec<String> {
        prepare(source)
            .lines()
            .map(|l| l.trim_end().to_string())
            .collect()
    }

    #[test]
    fn drops_comments_and_keeps_line_breaks() {
        let source =
            "<!-- テンプレートの説明\nここは出さない -->\n## 背景\n1 行目\n2 行目\n\n- [x] 直した";
        assert_eq!(
            prepare(source),
            "## 背景  \n1 行目  \n2 行目  \n\n- [x] 直した  \n"
        );
    }

    #[test]
    fn keeps_code_as_it_is() {
        let code = "```html\n<b>  <!-- kept -->\nhttps://e.com\n```\n";
        assert_eq!(prepare(code), code);
        assert_eq!(lines("use `<div>` here"), ["use `<div>` here"]);
        assert_eq!(lines("one ` <b>x</b>"), ["one ` x"]);
    }

    #[test]
    fn images_and_tags() {
        assert_eq!(
            lines("![画面](https://e.com/a.png)"),
            ["[画像: 画面](https://e.com/a.png)"]
        );
        assert_eq!(
            lines("![](https://e.com/a.png \"t\")"),
            ["[画像](https://e.com/a.png)"]
        );
        assert_eq!(
            lines(r#"<img width="300" alt="x" src="https://e.com/a.png" />"#),
            ["[画像](https://e.com/a.png)"]
        );
        assert_eq!(
            lines("> 引用\n<details><summary>詳細</summary>\n中身\n</details>"),
            ["> 引用", "", "詳細", "中身"]
        );
    }

    #[test]
    fn bare_urls_become_links() {
        assert_eq!(
            lines("参照: https://e.com/1。以上"),
            ["参照: <https://e.com/1>。以上"]
        );
        assert_eq!(
            lines("https://e.com/1 https://e.com/2"),
            ["<https://e.com/1> <https://e.com/2>"]
        );
        for kept in ["[題](https://e.com/1)", "<https://e.com/1>"] {
            assert_eq!(lines(kept), [kept]);
        }
    }

    #[test]
    fn tables_stay_tables() {
        assert_eq!(
            prepare("| a | b |\r\n|---|---|\r\n| 1 | 2 |"),
            "| a | b |\n|---|---|\n| 1 | 2 |\n"
        );
    }
}
