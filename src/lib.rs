use std::error::Error;

use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

pub mod broker;
pub mod document_links;
#[cfg(feature = "fixture-ui")]
pub mod fixture_browser;
pub mod memory;
pub mod providers;
pub mod request_policy;
pub mod tabs;

#[cfg(all(windows, feature = "fixture-ui"))]
pub mod fixture_ui;

#[cfg(all(windows, feature = "fixture-ui"))]
mod fixture_profile;

#[cfg(windows)]
pub mod window;

pub type Result<T> = std::result::Result<T, Box<dyn Error + Send + Sync>>;
pub const FIXTURE_URL: &str = "https://127.0.0.1:37443/reading";
const MAX_BODY: u64 = 64 * 1024;

#[derive(Debug)]
pub struct Document {
    pub title: String,
    pub lines: Vec<String>,
    pub links: Vec<Link>,
    pub stripped_active_content: bool,
}

#[derive(Debug)]
pub struct Link {
    pub label: String,
    pub destination: Url,
}

/// Issued only after a click in trusted chrome. Consumed even if the fetch fails.
pub struct FixtureApproval(());

impl FixtureApproval {
    pub fn approve_exact_fixture() -> Self {
        Self(())
    }

    pub fn fetch(self, fixture_root_der: &[u8]) -> Result<Document> {
        broker::fetch_fixture(fixture_root_der).map_err(|error| error.reason().into())
    }
}

fn discarded(element: ElementRef<'_>) -> bool {
    element
        .value()
        .attrs()
        .any(|(key, _)| matches!(key, "hidden" | "contenteditable"))
        || matches!(
            element.value().name(),
            "script"
                | "style"
                | "form"
                | "input"
                | "textarea"
                | "select"
                | "button"
                | "iframe"
                | "frame"
                | "noscript"
                | "template"
                | "svg"
                | "math"
                | "object"
                | "embed"
                | "audio"
                | "video"
                | "img"
                | "picture"
                | "link"
                | "base"
        )
}

fn visible(element: ElementRef<'_>) -> bool {
    !std::iter::once(element)
        .chain(element.ancestors().filter_map(ElementRef::wrap))
        .any(discarded)
}

fn has_active_markup(element: ElementRef<'_>) -> bool {
    discarded(element)
        || element.value().attrs().any(|(key, value)| {
            key.starts_with("on")
                || matches!(key, "src" | "srcset" | "style" | "ping" | "autofocus")
                || (key == "http-equiv" && value.eq_ignore_ascii_case("refresh"))
        })
}
fn plain(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Document {
    /// Reject oversized input before allocating a parser tree. This is also used
    /// for the fixture; the broker rejects encoded response bodies.
    pub fn parse_bounded(source: &str, base: &Url) -> Result<Self> {
        if source.len() as u64 > MAX_BODY {
            return Err("Document exceeded 64 KiB parser input limit".into());
        }
        let html = Html::parse_document(source);
        let title = html
            .select(&Selector::parse("head title").unwrap())
            .next()
            .map(|element| plain(&element.text().collect::<String>()))
            .unwrap_or_default();
        let body = html
            .select(&Selector::parse("body").unwrap())
            .next()
            .unwrap();
        let lines = body
            .descendants()
            .filter_map(|node| match node.value() {
                Node::Text(value)
                    if node
                        .parent()
                        .and_then(ElementRef::wrap)
                        .is_some_and(visible) =>
                {
                    Some(plain(value))
                }
                _ => None,
            })
            .filter(|line| !line.is_empty())
            .collect();
        let links = body
            .select(&Selector::parse("a[href]").unwrap())
            .filter(|element| visible(*element))
            .filter_map(|element| {
                let href = element.value().attr("href")?;
                let resolved = base.join(href).ok()?;
                let destination = request_policy::Destination::parse(resolved.as_str())
                    .ok()?
                    .url()
                    .clone();
                let label = element
                    .descendants()
                    .filter_map(|node| match node.value() {
                        Node::Text(value)
                            if node
                                .parent()
                                .and_then(ElementRef::wrap)
                                .is_some_and(visible) =>
                        {
                            Some(value.text.as_ref())
                        }
                        _ => None,
                    })
                    .collect::<String>();
                let label = plain(&label);
                (!label.is_empty()).then_some(Link { label, destination })
            })
            .take(256)
            .collect();
        Ok(Self {
            title,
            lines,
            links,
            stripped_active_content: html
                .tree
                .nodes()
                .filter_map(ElementRef::wrap)
                .any(has_active_markup),
        })
    }

    pub fn native_text(&self) -> String {
        let links = self
            .links
            .iter()
            .map(|link| format!("{} Ã¢â‚¬â€ {}", link.label, link.destination))
            .collect::<Vec<_>>();
        format!(
            "{}\r\n\r\n{}\r\n\r\n{}",
            self.title,
            self.lines.join("\r\n"),
            links.join("\r\n")
        )
    }

    pub fn inert_html(&self) -> String {
        let mut html = String::from(
            "<!doctype html><meta charset=utf-8><meta http-equiv=Content-Security-Policy content=\"default-src 'none'; base-uri 'none'; form-action 'none'\"><title>Luna fixture</title><h1>",
        );
        escape_html(&self.title, &mut html);
        html.push_str("</h1>");
        for line in &self.lines {
            html.push_str("<p>");
            escape_html(line, &mut html);
            html.push_str("</p>");
        }
        html.push_str("<ul>");
        for link in &self.links {
            html.push_str("<li>");
            escape_html(&link.label, &mut html);
            html.push_str("</li>");
        }
        html.push_str("</ul>");
        html
    }
}

fn escape_html(value: &str, output: &mut String) {
    for character in value.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            _ => output.push(character),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixture_is_reduced_to_inert_records() {
        let document = Document::parse_bounded(
            include_str!("../fixtures/reading.html"),
            &Url::parse(FIXTURE_URL).unwrap(),
        )
        .unwrap();
        let html = document.inert_html();
        assert_eq!(document.title, "Luna <protected> fixture");
        assert!(document.stripped_active_content);
        assert_eq!(document.links.len(), 1);
        assert_eq!(
            document.links[0].destination.as_str(),
            "https://127.0.0.1:37443/next"
        );
        assert!(html.contains("&lt;protected&gt;"));
        assert!(html.contains("Reviewed link"));
        for forbidden in [
            "discard-me",
            "src=",
            "href=",
            "https://",
            "<script",
            "<iframe",
            "http-equiv=refresh",
        ] {
            assert!(!html.contains(forbidden), "unexpected {forbidden}");
        }
    }

    #[test]
    fn rejects_large_inputs_and_discards_active_or_editable_content() {
        let base = Url::parse("https://example.com/").unwrap();
        assert!(Document::parse_bounded(&"x".repeat(MAX_BODY as usize + 1), &base).is_err());
        let document = Document::parse_bounded(
            r#"<title>&lt;safe&gt;</title><p>visible &amp; safe</p><div contenteditable>private edit</div><form>form text</form><script>evil()</script><iframe src="https://tracker.test">frame</iframe><a href="https://user:pw@example.com/">bad</a><a href="/ok?q=1">good</a>"#,
            &base,
        ).unwrap();
        let rendered = document.inert_html();
        assert!(rendered.contains("&lt;safe&gt;"));
        assert!(rendered.contains("visible &amp; safe"));
        assert!(document.stripped_active_content);
        assert_eq!(document.links.len(), 1);
        assert_eq!(
            document.links[0].destination.as_str(),
            "https://example.com/ok?q=1"
        );
        for forbidden in [
            "private edit",
            "form text",
            "evil()",
            "tracker.test",
            "href=",
            "src=",
        ] {
            assert!(!rendered.contains(forbidden), "unexpected {forbidden}");
        }
    }
}
