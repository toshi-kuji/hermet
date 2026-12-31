use hermet::{Markup, Template, Url};

struct Row {
    label: &'static str,
    count: u32,
}
hermet::template!(Row, "testdata/Row.html");

struct Card {
    kind: String,
    id: u32,
    title: String,
    link: Url,
    rows: Markup,
}
hermet::template!(Card, "testdata/Card.html");

#[test]
fn renders_and_escapes() {
    let card = Card {
        kind: "new\" onmouseover=\"x".into(),
        id: 7,
        title: "<script>alert(1)</script> & co".into(),
        link: Url::local("/cards/7?a=1&b=2").unwrap(),
        rows: Markup::each([
            Row {
                label: "<stock>",
                count: 3,
            },
            Row {
                label: "reserved",
                count: 0,
            },
        ]),
    };
    let html = card.to_html();
    // Local classes become per-file names, and inserted values are escaped as is (plan 11.1, D39)
    let card_class = hermet_syntax::local_class_name("testdata/Card.html", "card");
    assert!(
        html.contains(&format!(
            r#"class="{card_class} new&quot; onmouseover=&quot;x" data-id="7""#
        )),
        "{html}"
    );
    assert!(
        html.contains("<h2>&lt;script&gt;alert(1)&lt;/script&gt; &amp; co</h2>"),
        "{html}"
    );
    assert!(
        html.contains(r#"<a href="/cards/7?a=1&amp;b=2">"#),
        "{html}"
    );
    assert!(
        html.contains("<ul><li>&lt;stock&gt;: 3</li><li>reserved: 0</li></ul>"),
        "{html}"
    );
    // A light DOM <style> does not stay in the HTML (the build merges it into the site CSS)
    assert!(!html.contains("<style"), "{html}");
}

#[test]
fn a_link_to_a_place_on_the_same_page() {
    let card = Card {
        kind: String::new(),
        id: 7,
        title: String::new(),
        link: Url::fragment("c-fn:1").unwrap(),
        rows: Markup::each::<Row>([]),
    };
    let html = card.to_html();
    assert!(html.contains(r##"<a href="#c-fn:1">"##), "{html}");
}
