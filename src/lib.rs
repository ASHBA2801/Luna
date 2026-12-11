use std::error::Error;
use std::io::Read;
use std::time::Duration;

use scraper::{ElementRef, Html, Node, Selector};
use url::Url;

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
        let cert = reqwest::Certificate::from_der(fixture_root_der)?;
        let client = reqwest::blocking::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .tls_built_in_root_certs(false)
            .add_root_certificate(cert)
            .timeout(Duration::from_secs(5))
            .build()?;
        let mut response = client
            .get(FIXTURE_URL)
            .header("Accept", "text/html")
            .send()?;
        if response.status() != reqwest::StatusCode::OK
            || response.remote_addr() != Some("127.0.0.1:37443".parse()?)
            || response.headers().contains_key("content-encoding")
            || !response
                .headers()
                .get("content-type")
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| value.split(';').next() == Some("text/html"))
        {
            return Err(
                "Expected an uncompressed HTML response from the exact fixture peer".into(),
            );
        }
        let mut body = Vec::new();
        response
            .by_ref()
            .take(MAX_BODY + 1)
            .read_to_end(&mut body)?;
        if body.len() as u64 > MAX_BODY {
            return Err("Fixture document exceeded 64 KiB".into());
        }
        Document::parse_bounded(std::str::from_utf8(&body)?, &Url::parse(FIXTURE_URL)?)
    }
}

fn visible(element: ElementRef<'_>) -> bool {
    std::iter::once(element)
        .chain(element.ancestors().filter_map(ElementRef::wrap))
        .all(|ancestor| {
            !ancestor
                .value()
                .attrs()
                .any(|(key, _)| matches!(key, "hidden" | "contenteditable"))
                && !matches!(
                    ancestor.value().name(),
                    "script"
                        | "style"
                        | "form"
                        | "textarea"
                        | "select"
                        | "button"
                        | "iframe"
                        | "noscript"
                        | "template"
                        | "svg"
                        | "object"
                        | "audio"
                        | "video"
                )
        })
}

fn plain(value: &str) -> String {
    value.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Document {
    /// Reject oversized input before allocating a parser tree. This is also used
    /// for the fixture; public response and decompression limits remain future work.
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
                let destination = base.join(element.value().attr("href")?).ok()?;
                if destination.scheme() != "https"
                    || !destination.username().is_empty()
                    || destination.password().is_some()
                {
                    return None;
                }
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
            .collect();
        Ok(Self {
            title,
            lines,
            links,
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
