use super::super::markdownify::render_textual_body;
use super::super::types::WebFetchFormat;

#[test]
fn html_with_script_style_and_nav_stripped() {
    let html = r#"
        <html>
          <head>
            <style>.danger { color: red; }</style>
            <script>console.log("secret")</script>
          </head>
          <body>
            <nav>top nav</nav>
            <article><h1>Hello</h1><p>World</p></article>
          </body>
        </html>
    "#;
    let out = render_textual_body(
        html.as_bytes(),
        "text/html; charset=utf-8",
        WebFetchFormat::Markdown,
    );
    assert!(out.contains("Hello"));
    assert!(out.contains("World"));
    assert!(!out.contains("console.log"));
    assert!(!out.contains("top nav"));
    assert!(!out.contains("color: red"));
}

#[test]
fn html_with_table_kept() {
    let html = r#"
        <html>
          <body>
            <table>
              <tr><th>Name</th><th>Value</th></tr>
              <tr><td>alpha</td><td>1</td></tr>
            </table>
          </body>
        </html>
    "#;
    let out = render_textual_body(
        html.as_bytes(),
        "text/html; charset=utf-8",
        WebFetchFormat::Markdown,
    );
    assert!(out.contains("alpha"));
    assert!(out.contains("Value"));
}

fn html(body: &str) -> String {
    format!("<html><body>{body}</body></html>")
}

fn render(html: &str, format: WebFetchFormat) -> String {
    render_textual_body(html.as_bytes(), "text/html; charset=utf-8", format)
}

#[test]
fn html_noise_inside_nested_and_tricky_markup_is_dropped() {
    // A regex would stop at the first `</nav>` or at the string inside the script.
    let page = html(
        r#"<nav>outer<nav>inner</nav>still nav</nav>
           <script>var s = "</div>secret";</script>
           <footer><p>foot</p></footer>
           <article><p>kept body</p></article>"#,
    );
    for format in [WebFetchFormat::Markdown, WebFetchFormat::Text] {
        let out = render(&page, format);
        assert!(out.contains("kept body"), "{out}");
        for noise in ["outer", "inner", "still nav", "secret", "foot"] {
            assert!(!out.contains(noise), "{noise} leaked: {out}");
        }
    }
}

#[test]
fn article_markup_survives_in_markdown_and_text() {
    let page = html(
        r#"<article><h1>Title</h1><p>Hello <a href="https://e.com/x">link</a>.</p>
           <ul><li>one</li><li>two</li></ul>
           <pre><code>fn main() {
    body();
}</code></pre></article>"#,
    );

    let md = render(&page, WebFetchFormat::Markdown);
    assert!(md.contains("# Title"), "{md}");
    assert!(md.contains("[link](https://e.com/x)"), "{md}");
    assert!(md.contains("* one") && md.contains("* two"), "{md}");
    assert!(
        md.contains("    body();"),
        "code indentation must survive: {md}"
    );

    let text = render(&page, WebFetchFormat::Text);
    assert!(text.contains("Title") && !text.contains('#'), "{text}");
    assert!(text.contains("link") && !text.contains("]("), "{text}");
    assert!(text.contains("one") && text.contains("two"), "{text}");
}

#[test]
fn data_table_keeps_rows_and_columns_without_alignment_padding() {
    let page = html(
        r#"<table><tr><th>Name</th><th>Value</th></tr>
           <tr><td>a much longer name in this cell</td><td>1</td></tr>
           <tr><td>b</td><td>2</td></tr></table>"#,
    );
    let md = render(&page, WebFetchFormat::Markdown);
    assert!(md.contains("| Name | Value |"), "{md}");
    assert!(
        md.contains("| a much longer name in this cell | 1 |"),
        "{md}"
    );
    assert!(
        md.contains("| b | 2 |"),
        "short cells must not be padded: {md}"
    );
    assert!(
        !md.contains("  "),
        "no run of padding spaces expected: {md:?}"
    );
}

/// Regression for html2md 0.2.17: each nesting level re-padded the level below,
/// so a 45 KB newspaper page became 72 MB of spaces.
#[test]
fn deeply_nested_layout_tables_emit_each_cell_once_and_do_not_grow() {
    const DEPTH: usize = 8;
    let mut inner = "marker-0".to_string();
    for level in 1..=DEPTH {
        inner = format!(
            "<table><tr><td>marker-{level}</td><td>{inner}</td></tr>\
             <tr><td>a deliberately long sibling cell at level {level}</td><td>x</td></tr></table>"
        );
    }
    let page = html(&inner);

    for format in [WebFetchFormat::Markdown, WebFetchFormat::Text] {
        let out = render(&page, format);
        let mut last = None;
        for level in (0..=DEPTH).rev() {
            let marker = format!("marker-{level}");
            assert_eq!(out.matches(&marker).count(), 1, "{marker} in {out}");
            let at = out.find(&marker);
            assert!(at > last, "{marker} out of reading order: {out}");
            last = at;
        }
        assert!(
            out.len() < page.len(),
            "output {} B must stay below input {} B",
            out.len(),
            page.len()
        );
    }
}

/// Offline check against real pages (not run in CI):
/// `TOMCAT_WEB_FETCH_SAMPLES=<dir of .htm/.html> cargo test --lib real_page_samples -- --ignored --nocapture`.
/// Writes `<name>.md` next to each page and prints size and timing.
#[test]
#[ignore = "needs TOMCAT_WEB_FETCH_SAMPLES pointing at local HTML pages"]
fn real_page_samples_convert_without_blowup() {
    let dir = std::env::var_os("TOMCAT_WEB_FETCH_SAMPLES").expect("set TOMCAT_WEB_FETCH_SAMPLES");
    let mut pages: Vec<_> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| matches!(p.extension().and_then(|e| e.to_str()), Some("htm" | "html")))
        .collect();
    pages.sort();
    assert!(!pages.is_empty(), "no .htm/.html files in {dir:?}");
    for page in pages {
        let body = std::fs::read(&page).unwrap();
        let started = std::time::Instant::now();
        let out = render_textual_body(&body, "text/html", WebFetchFormat::Markdown);
        let elapsed = started.elapsed();
        println!(
            "{} input={}B output={}B elapsed={:.3}s",
            page.display(),
            body.len(),
            out.len(),
            elapsed.as_secs_f64()
        );
        std::fs::write(page.with_extension("md"), &out).unwrap();
        assert!(out.len() < body.len(), "{} grew", page.display());
    }
}

#[test]
fn markdown_format_text_mode_strips_basic_markup() {
    let markdown = "# Title\n\n- item\n\n[link](https://example.com)";
    let out = render_textual_body(markdown.as_bytes(), "text/markdown", WebFetchFormat::Text);
    assert!(out.contains("Title"));
    assert!(out.contains("item"));
    assert!(out.contains("link"));
    assert!(!out.contains("[link]("));
}

#[test]
fn json_content_is_returned_verbatim() {
    let json = "{\r\n  \"title\": \"demo\"\r\n\r\n}\r\n";
    let out = render_textual_body(
        json.as_bytes(),
        "application/json",
        WebFetchFormat::Markdown,
    );
    assert_eq!(out, json);
}

#[test]
fn xml_content_is_returned_verbatim_for_plus_xml_types() {
    let xml = "<feed>\r\n\r\n  <title>demo</title>\r\n</feed>\r\n";
    let out = render_textual_body(xml.as_bytes(), "application/atom+xml", WebFetchFormat::Text);
    assert_eq!(out, xml);
}
