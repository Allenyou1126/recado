use recado_markdown::{Format, Renderer};
use serde_json::json;

#[test]
fn single_newlines_match_hard_breaks_but_blank_lines_start_paragraphs() {
    let r = Renderer::new(4096);
    let body = "第一行\n第二行\r\n**第三行**\r\n`第四行`\n\n第五行\n";
    assert_eq!(r.render(body, Format::Markdown).unwrap(), body);
    for format in [Format::Mdast, Format::Hast, Format::Html] {
        assert_eq!(
            r.render(body, format).unwrap(),
            r.render(
                "第一行  \n第二行  \n**第三行**  \n`第四行`\n\n第五行",
                format
            )
            .unwrap()
        );
    }
    assert_eq!(
        r.render("甲\n乙\n\n丙", Format::Html).unwrap(),
        "<p>甲<br>\n乙</p>\n<p>丙</p>"
    );
}

#[test]
fn line_breaks_preserve_inline_formatting_quotes_and_tight_lists() {
    let r = Renderer::new(0);
    assert_eq!(
        r.render("> **甲\n> 乙**\n\n- 一\n  二\n- 三", Format::Html)
            .unwrap(),
        "<blockquote>\n<p><strong>甲<br>\n乙</strong></p>\n</blockquote>\n<ul>\n<li>一<br>\n二</li>\n<li>三</li>\n</ul>"
    );
}

#[test]
fn single_newlines_do_not_rewrite_explicit_breaks_code_math_or_tables() {
    let r = Renderer::new(0);
    let body =
        "甲  \n乙\\\n丙\n丁\n\n```\n一\n二\n```\n\n$$\nx\ny\n$$\n\n| a | b |\n| - | - |\n| c | d |";
    let html = r.render(body, Format::Html).unwrap();
    let html = html.as_str().unwrap();
    assert!(html.starts_with("<p>甲<br>\n乙<br>\n丙<br>\n丁</p>"));
    assert!(html.contains("<pre><code>一\n二\n</code></pre>"));
    assert!(html.contains("math-display\">x\ny</code>"));
    assert!(html.contains("<td>c</td>"));
    assert_eq!(r.render("a&#10;b", Format::Html).unwrap(), "<p>a\nb</p>");
}

#[test]
fn generated_breaks_count_towards_the_tree_limit() {
    let r = Renderer::new(0);
    assert!(r.render(&"a\n".repeat(2500), Format::Html).is_err());
}

#[test]
fn raw_is_untrusted_and_safe_outputs_cannot_create_untrusted_elements() {
    let r = Renderer::new(1024);
    let body = "<script>alert(1)</script>\n\n[bad](javascript:alert) ![img](http://insecure.test/x) [ok](https://example.org)";
    assert_eq!(r.render(body, Format::Markdown).unwrap(), body);
    let md = r.render(body, Format::Mdast).unwrap();
    assert_eq!(md["children"][0]["type"], "html");
    assert!(!md.to_string().contains("position"));
    let h = r.render(body, Format::Hast).unwrap();
    assert_eq!(
        h["children"][0],
        json!({"type":"text","value":"<script>alert(1)</script>"})
    );
    assert!(!h.to_string().contains("javascript:"));
    let html = r.render(body, Format::Html).unwrap();
    let html = html.as_str().unwrap();
    assert!(html.contains("&lt;script&gt;"));
    assert!(html.contains("rel=\"nofollow ugc noopener noreferrer\""));
    assert!(!html.contains("<img") && !html.contains("javascript:"));
}

#[test]
fn references_and_attributes_are_sanitized_after_resolution() {
    let r = Renderer::new(0);
    let src = "[unsafe][x] ![a\"b](https://img.test/i)\n\n[x]: jAvAsCrIpT&#58;attack";
    let value = r.render(src, Format::Html).unwrap();
    let html = value.as_str().unwrap();
    assert!(!html.contains("href="));
    assert!(html.contains("alt=\"a&quot;b\""));
    assert!(html.contains("src=\"https://img.test/i\""));
}

#[test]
fn limits_and_byte_bounded_cache() {
    let r = Renderer::new(4096);
    assert!(r.render(&"中".repeat(10001), Format::Html).is_err());
    assert!(
        r.render(&format!("{}x", "> ".repeat(80)), Format::Hast)
            .is_err()
    );
    assert_eq!(r.render("abc", Format::Html).unwrap(), "<p>abc</p>");
    assert_eq!(r.render("abc", Format::Markdown).unwrap(), "abc");
    for i in 0..200 {
        r.render(&format!("#{i}"), Format::Hast).unwrap();
    }
    assert!((1..=4096).contains(&r.cached_bytes()));
    assert!(
        !r.render("[^1]\n\n[^1]: xx", Format::Mdast)
            .unwrap()
            .to_string()
            .contains("footnote")
    );
}
