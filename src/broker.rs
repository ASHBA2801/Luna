//! Single-document HTTPS transport. The published shell has no public entry point.
use std::{
    io::Read,
    net::{IpAddr, SocketAddr, ToSocketAddrs},
    sync::Arc,
    time::{Duration, Instant},
};

use reqwest::{Certificate, StatusCode, blocking::Client, header};
use url::Host;

use crate::{
    Document, MAX_BODY,
    request_policy::{Approval, Destination, PolicyError, Scope},
};

#[derive(Debug, PartialEq, Eq)]
pub enum FetchError {
    Consent(PolicyError),
    Destination,
    Resolution,
    Peer,
    Transport,
    Redirect,
    Status,
    UnsupportedContent,
    BodyTooLarge,
}

impl FetchError {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Consent(_) => "This request needs current approval",
            Self::Destination | Self::Peer => {
                "The destination is outside the public network policy"
            }
            Self::Resolution => "The destination could not be resolved",
            Self::Transport => "The HTTPS request failed",
            Self::Redirect => "The server returned an unusable redirect",
            Self::Status => "The server did not return a document",
            Self::UnsupportedContent => "Only uncompressed UTF-8 HTML can be opened",
            Self::BodyTooLarge => "The document exceeds the reading limit",
        }
    }
}

pub enum Outcome {
    Document(Document),
    Redirect(Destination),
}

/// Keep the resolver separate from the connection. The connection gets one
/// numeric address, while TLS authenticates the approved URL's original host.
pub fn fetch(
    approval: &mut Approval,
    destination: &Destination,
    scope: Scope,
    roots: &[Certificate],
) -> Result<Outcome, FetchError> {
    approval
        .check(destination, scope, Instant::now())
        .map_err(FetchError::Consent)?;
    let peer = resolve_public(destination)?;
    let client = pinned_client(destination, peer, roots)?;
    approval
        .consume(destination, scope, Instant::now())
        .map_err(FetchError::Consent)?;
    fetch_pinned(&client, destination, peer)
}

fn resolve_public(destination: &Destination) -> Result<SocketAddr, FetchError> {
    let url = destination.url();
    let port = url.port_or_known_default().ok_or(FetchError::Destination)?;
    let addresses = match url.host().ok_or(FetchError::Destination)? {
        Host::Ipv4(address) => return public_peer([SocketAddr::new(address.into(), port)]),
        Host::Ipv6(address) => return public_peer([SocketAddr::new(address.into(), port)]),
        Host::Domain(host) => {
            let name = host.trim_end_matches('.');
            if !name.contains('.') || name.ends_with(".localhost") || name.ends_with(".local") {
                return Err(FetchError::Destination);
            }
            (format!("{name}."), port)
                .to_socket_addrs()
                .map_err(|_| FetchError::Resolution)?
        }
    };
    public_peer(addresses)
}

fn public_peer(addresses: impl IntoIterator<Item = SocketAddr>) -> Result<SocketAddr, FetchError> {
    let mut addresses = addresses.into_iter();
    let first = addresses.next().ok_or(FetchError::Resolution)?;
    if !public_ip(first.ip()) || addresses.any(|address| !public_ip(address.ip())) {
        return Err(FetchError::Destination);
    }
    Ok(first)
}

fn public_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(ip) => !matches!(
            ip.octets(),
            [0 | 10 | 127 | 224..=255, ..]
                | [100, 64..=127, ..]
                | [169, 254, ..]
                | [172, 16..=31, ..]
                | [192, 0, 0 | 2, _]
                | [192, 88, 99, _]
                | [192, 168, ..]
                | [198, 18 | 19, ..]
                | [198, 51, 100, _]
                | [203, 0, 113, _]
        ),
        IpAddr::V6(ip) => match ip.segments() {
            [0x2001, 0..=0x1ff | 0xdb8, ..] | [0x2002 | 0x3fff, ..] => false,
            [0x2000..=0x3fff, ..] => true,
            _ => false,
        },
    }
}

struct PinnedResolver {
    host: String,
    peer: SocketAddr,
}

impl reqwest::dns::Resolve for PinnedResolver {
    fn resolve(&self, name: reqwest::dns::Name) -> reqwest::dns::Resolving {
        let result = if name.as_str() == self.host {
            Ok(Box::new(std::iter::once(self.peer)) as reqwest::dns::Addrs)
        } else {
            Err(std::io::Error::other("Unapproved DNS lookup").into())
        };
        Box::pin(async move { result })
    }
}

fn pinned_client(
    destination: &Destination,
    peer: SocketAddr,
    roots: &[Certificate],
) -> Result<Client, FetchError> {
    let mut builder = Client::builder()
        .use_rustls_tls()
        .https_only(true)
        .no_proxy()
        .dns_resolver(Arc::new(PinnedResolver {
            host: destination.url().host_str().unwrap_or_default().to_owned(),
            peer,
        }))
        .http1_only()
        .redirect(reqwest::redirect::Policy::none())
        .retry(reqwest::retry::never())
        .no_gzip()
        .no_brotli()
        .no_deflate()
        .no_zstd()
        .tls_built_in_root_certs(false)
        .timeout(Duration::from_secs(5));
    for root in roots {
        builder = builder.add_root_certificate(root.clone());
    }
    builder.build().map_err(|_| FetchError::Transport)
}

fn fetch_pinned(
    client: &Client,
    destination: &Destination,
    peer: SocketAddr,
) -> Result<Outcome, FetchError> {
    let mut response = client
        .get(destination.as_str())
        .header(header::ACCEPT, "text/html")
        .send()
        .map_err(|_| FetchError::Transport)?;
    if response.remote_addr() != Some(peer) {
        return Err(FetchError::Peer);
    }
    if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
        let mut locations = response.headers().get_all(header::LOCATION).iter();
        let location = locations.next().and_then(|value| value.to_str().ok());
        return redirect(destination, location, locations.next().is_some()).map(Outcome::Redirect);
    }
    if response.status() != StatusCode::OK {
        return Err(FetchError::Status);
    }
    let headers = response.headers();
    let mut types = headers.get_all(header::CONTENT_TYPE).iter();
    let html = types
        .next()
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        .is_some_and(|value| value.trim().eq_ignore_ascii_case("text/html"));
    if !html || types.next().is_some() || headers.contains_key(header::CONTENT_ENCODING) {
        return Err(FetchError::UnsupportedContent);
    }
    if response
        .content_length()
        .is_some_and(|size| size > MAX_BODY)
    {
        return Err(FetchError::BodyTooLarge);
    }
    let mut body = Vec::new();
    response
        .by_ref()
        .take(MAX_BODY + 1)
        .read_to_end(&mut body)
        .map_err(|_| FetchError::Transport)?;
    if body.len() as u64 > MAX_BODY {
        return Err(FetchError::BodyTooLarge);
    }
    let source = std::str::from_utf8(&body).map_err(|_| FetchError::UnsupportedContent)?;
    Document::parse_bounded(source, destination.url())
        .map(Outcome::Document)
        .map_err(|_| FetchError::UnsupportedContent)
}

fn redirect(
    destination: &Destination,
    location: Option<&str>,
    duplicate: bool,
) -> Result<Destination, FetchError> {
    let location = location.filter(|value| !value.trim().is_empty() && !duplicate);
    let target = location
        .and_then(|value| destination.url().join(value).ok())
        .and_then(|url| Destination::parse(url.as_str()).ok())
        .filter(|target| target != destination);
    target.ok_or(FetchError::Redirect)
}

pub(crate) fn fetch_fixture(root: &[u8]) -> Result<Document, FetchError> {
    let destination = Destination::parse(crate::FIXTURE_URL).expect("fixed fixture URL");
    let peer = SocketAddr::from(([127, 0, 0, 1], 37443));
    let root = Certificate::from_der(root).map_err(|_| FetchError::Transport)?;
    let client = pinned_client(&destination, peer, &[root])?;
    match fetch_pinned(&client, &destination, peer)? {
        Outcome::Document(document) => Ok(document),
        Outcome::Redirect(_) => Err(FetchError::Redirect),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blocks_special_and_mixed_resolution_answers() {
        for addr in [
            "0.0.0.0",
            "10.0.0.1",
            "100.64.0.1",
            "127.0.0.1",
            "169.254.1.2",
            "172.16.0.1",
            "192.0.0.9",
            "192.168.1.1",
            "198.18.0.1",
            "203.0.113.1",
            "224.1.0.1",
            "::",
            "::1",
            "::ffff:8.8.8.8",
            "64:ff9b::808:808",
            "2001:db8::1",
            "2002::1",
            "3fff::1",
            "fc00::1",
            "fe80::1",
            "ff00::1",
        ] {
            assert!(!public_ip(addr.parse().unwrap()), "{addr}");
        }
        assert!(public_ip("8.8.8.8".parse().unwrap()));
        assert!(public_ip("2606:4700::1111".parse().unwrap()));
        assert_eq!(
            public_peer([
                "8.8.8.8:443".parse().unwrap(),
                "127.0.0.1:443".parse().unwrap()
            ]),
            Err(FetchError::Destination)
        );
    }

    #[test]
    fn redirect_reports_exact_targets_without_reusing_the_original_grant() {
        let from = Destination::parse("https://site.test/read").unwrap();
        let scope = Scope {
            tab: 1,
            run: Some(1),
        };
        for (location, expected) in [
            ("/next?q=one#local", "https://site.test/next?q=one"),
            (
                "https://other.test/read?q=two",
                "https://other.test/read?q=two",
            ),
        ] {
            let target = redirect(&from, Some(location), false).unwrap();
            assert_eq!(target.as_str(), expected);
            let now = Instant::now();
            let mut approval =
                Approval::new(from.clone(), scope, Duration::from_secs(1), now).unwrap();
            assert_eq!(
                approval.consume(&target, scope, now),
                Err(PolicyError::Mismatch)
            );
        }
        for invalid in [
            None,
            Some(""),
            Some("#local"),
            Some("http://site.test/"),
            Some("https://user@site.test/"),
        ] {
            assert_eq!(redirect(&from, invalid, false), Err(FetchError::Redirect));
        }
        assert_eq!(
            redirect(&from, Some("/valid"), true),
            Err(FetchError::Redirect)
        );
    }

    #[test]
    fn rejects_unapproved_or_private_requests_before_transport() {
        let destination = Destination::parse("https://127.0.0.1/").unwrap();
        let scope = Scope { tab: 2, run: None };
        let now = Instant::now();
        let mut approval =
            Approval::new(destination.clone(), scope, Duration::from_secs(10), now).unwrap();
        assert!(matches!(
            fetch(&mut approval, &destination, scope, &[]),
            Err(FetchError::Destination)
        ));
        approval.cancel();
        assert!(matches!(
            fetch(&mut approval, &destination, scope, &[]),
            Err(FetchError::Consent(PolicyError::Cancelled))
        ));
    }
}

#[cfg(all(test, windows))]
mod tls_tests {
    use super::*;
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
        thread,
    };

    #[test]
    fn synthetic_tls_origins_receive_only_approved_requests_and_no_state() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let peer = listener.local_addr().unwrap();
        let names = ["one.luna.test", "two.luna.test", "unrelated.test"];
        let rcgen::CertifiedKey { cert, signing_key } = rcgen::generate_simple_self_signed(
            names.iter().map(ToString::to_string).collect::<Vec<_>>(),
        )
        .unwrap();
        let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der());
        let config = Arc::new(
            rustls::ServerConfig::builder()
                .with_no_client_auth()
                .with_single_cert(vec![cert.der().clone()], key.into())
                .unwrap(),
        );
        let root = Certificate::from_der(cert.der()).unwrap();
        let sibling = format!("https://two.luna.test:{}/final?q=fixture", peer.port());
        let redirect_response = format!(
            "HTTP/1.1 302 Found\r\nLocation: {sibling}#local\r\nSet-Cookie: redirect=marker; Domain=luna.test\r\nETag: \"redirect-marker\"\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        );
        let standard_response = |body: &str, extra: &str| {
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\n{extra}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
        };
        let responses = [
            redirect_response,
            standard_response("<p>same origin</p>", "Set-Cookie: read=marker\r\n"),
            standard_response(
                "<p>sibling</p><img src='/tracker'>",
                "ETag: \"sibling-marker\"\r\n",
            ),
            standard_response("<p>unrelated</p>", ""),
            standard_response("<p>compressed marker</p>", "Content-Encoding: gzip\r\n"),
            format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n{:x}\r\n{}\r\n0\r\n\r\n",
                MAX_BODY + 1,
                "a".repeat(MAX_BODY as usize + 1)
            ),
        ];
        let server = thread::spawn(move || {
            let mut requests = Vec::new();
            for response in responses {
                let (socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                socket
                    .set_write_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut tls = rustls::StreamOwned::new(
                    rustls::ServerConnection::new(config.clone()).unwrap(),
                    socket,
                );
                let mut reader = BufReader::new(&mut tls);
                let mut request = Vec::new();
                loop {
                    let mut line = String::new();
                    assert_ne!(reader.read_line(&mut line).unwrap(), 0);
                    if line == "\r\n" {
                        break;
                    }
                    request.push(line.trim_end().to_owned());
                }
                requests.push(request);
                tls.write_all(response.as_bytes()).unwrap();
                tls.flush().unwrap();
            }
            requests
        });

        let destination = |host: &str, path: &str| {
            Destination::parse(&format!("https://{host}:{}{path}", peer.port())).unwrap()
        };
        let start = destination(names[0], "/start");
        let same_origin = destination(names[0], "/same");
        let client = pinned_client(&start, peer, std::slice::from_ref(&root)).unwrap();
        let Outcome::Redirect(target) = fetch_pinned(&client, &start, peer).unwrap() else {
            panic!("Expected a redirect to return to the caller");
        };
        assert_eq!(target.as_str(), sibling);
        assert!(matches!(
            fetch_pinned(&client, &same_origin, peer),
            Ok(Outcome::Document(_))
        ));
        let other = destination(names[2], "/read");
        // An explicit fixture dispatch for the returned target uses a separate
        // pinned client. There is no resolver or cache shared across origins.
        for url in [&target, &other] {
            let client = pinned_client(url, peer, std::slice::from_ref(&root)).unwrap();
            let Outcome::Document(document) = fetch_pinned(&client, url, peer).unwrap() else {
                panic!("Expected an approved HTML document");
            };
            assert_eq!(document.stripped_active_content, url == &target);
        }
        assert!(matches!(
            fetch_pinned(&client, &destination(names[0], "/encoded"), peer),
            Err(FetchError::UnsupportedContent)
        ));
        assert!(matches!(
            fetch_pinned(&client, &destination(names[0], "/large"), peer),
            Err(FetchError::BodyTooLarge)
        ));

        let requests = server.join().unwrap();
        let paths = [
            "/start",
            "/same",
            "/final?q=fixture",
            "/read",
            "/encoded",
            "/large",
        ];
        let hosts = [names[0], names[0], names[1], names[2], names[0], names[0]];
        for ((request, path), host) in requests.iter().zip(paths).zip(hosts) {
            assert_eq!(request[0], format!("GET {path} HTTP/1.1"));
            assert_eq!(request.len(), 3);
            assert!(request.contains(&"accept: text/html".into()));
            assert!(request.contains(&format!("host: {host}:{}", peer.port())));
        }
    }
}
