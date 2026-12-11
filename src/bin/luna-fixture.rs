#[cfg(windows)]
fn main() -> luna_phase_zero::Result<()> {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::time::Duration;

    let cert_path = std::env::args_os()
        .nth(1)
        .ok_or("Provide a new path for the fixture certificate")?;
    let listener = TcpListener::bind("127.0.0.1:37443")?;
    let rcgen::CertifiedKey { cert, signing_key } =
        rcgen::generate_simple_self_signed(vec!["127.0.0.1".into()])?;
    let key = rustls::pki_types::PrivatePkcs8KeyDer::from(signing_key.serialize_der());
    let config = Arc::new(
        rustls::ServerConfig::builder()
            .with_no_client_auth()
            .with_single_cert(vec![cert.der().clone()], key.into())?,
    );
    std::fs::OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(cert_path)?
        .write_all(cert.der())?;
    println!("Ready on {}", luna_phase_zero::FIXTURE_URL);

    for stream in listener.incoming() {
        let result = (|| -> luna_phase_zero::Result<()> {
            let socket = stream?;
            socket.set_read_timeout(Some(Duration::from_secs(2)))?;
            socket.set_write_timeout(Some(Duration::from_secs(2)))?;
            let mut tls =
                rustls::StreamOwned::new(rustls::ServerConnection::new(config.clone())?, socket);
            let mut request = String::new();
            let mut reader = BufReader::new((&mut tls).take(8192));
            loop {
                let before = request.len();
                if reader.read_line(&mut request)? == 0 {
                    return Err("Incomplete fixture request".into());
                }
                if &request[before..] == "\r\n" {
                    break;
                }
            }
            let mut lines = request.lines();
            let request_line = lines.next().unwrap_or_default();
            let mut headers = lines.filter_map(|line| line.split_once(':'));
            let unexpected_header = headers.any(|(name, _)| {
                !["host", "accept"]
                    .iter()
                    .any(|allowed| name.eq_ignore_ascii_case(allowed))
            });
            let approved = request_line == "GET /reading HTTP/1.1" && !unexpected_header;
            println!(
                "request={request_line:?} unexpected_header={unexpected_header} allowed={approved}"
            );
            let (status, body) = if approved {
                ("200 OK", include_str!("../../fixtures/reading.html"))
            } else {
                ("404 Not Found", "Unexpected fixture request")
            };
            write!(
                tls,
                "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nSet-Cookie: phase0=synthetic\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )?;
            tls.flush()?;
            Ok(())
        })();
        if let Err(error) = result {
            eprintln!("Fixture connection failed: {error}");
        }
    }
    Ok(())
}

#[cfg(not(windows))]
fn main() {
    eprintln!("This fixture is part of Luna's Windows spike.");
}
