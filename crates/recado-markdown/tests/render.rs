use recado_markdown::{Format, Renderer};
use serde_json::json;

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
