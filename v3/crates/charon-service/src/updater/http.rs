//! HTTPS for the update agent: GitHub release assets, with the certificate
//! roots that ship inside the binary. A redirect is followed (release assets
//! live behind one); nothing it returns is trusted before the signature and the
//! digest are checked.

use super::Fetch;
use std::io::Read;
use std::sync::Arc;
use std::time::Duration;

pub struct HttpFetch;

impl Fetch for HttpFetch {
    fn get(&self, url: &str, max: u64, timeout: Duration) -> Result<Vec<u8>, String> {
        // ring has no post quantum key exchange, which rustls warns about. The
        // body is checked by signature and digest, so the channel is not the only
        // protection.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let tls = ureq::tls::TlsConfig::builder()
            .unversioned_rustls_crypto_provider(Arc::new(provider))
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .tls_config(tls)
            .timeout_global(Some(timeout))
            .build()
            .into();
        let mut response = agent.get(url).call().map_err(|e| e.to_string())?;
        let mut body = Vec::new();
        response
            .body_mut()
            .as_reader()
            .take(max)
            .read_to_end(&mut body)
            .map_err(|e| e.to_string())?;
        Ok(body)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::net::TcpListener;
    use std::thread;

    /// One answer per connection: the first line of the request decides the reply.
    fn serve() -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut s) = stream else { return };
                thread::spawn(move || {
                    let mut buf = [0u8; 1024];
                    let n = s.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                    let line = head.lines().next().unwrap_or("");
                    let reply: &[u8] = if line.contains("/ok") {
                        b"HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\n0123456789"
                    } else if line.contains("/missing") {
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else if line.contains("/hop") {
                        b"HTTP/1.1 302 Found\r\nLocation: /ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    } else {
                        // Never answers.
                        thread::sleep(Duration::from_secs(10));
                        return;
                    };
                    let _ = s.write_all(reply);
                });
            }
        });
        format!("http://{addr}")
    }

    #[test]
    fn a_body_is_read_a_missing_file_is_an_error_and_a_redirect_is_followed() {
        let base = serve();
        let t = Duration::from_secs(5);
        assert_eq!(
            HttpFetch.get(&format!("{base}/ok"), 100, t).unwrap(),
            b"0123456789"
        );
        assert_eq!(
            HttpFetch.get(&format!("{base}/hop"), 100, t).unwrap(),
            b"0123456789"
        );
        assert!(HttpFetch.get(&format!("{base}/missing"), 100, t).is_err());
    }

    #[test]
    fn a_longer_body_is_cut_at_the_limit() {
        let base = serve();
        let got = HttpFetch
            .get(&format!("{base}/ok"), 4, Duration::from_secs(5))
            .unwrap();
        assert_eq!(got, b"0123");
    }

    #[test]
    fn a_server_that_never_answers_ends_at_the_timeout() {
        let base = serve();
        let started = std::time::Instant::now();
        assert!(
            HttpFetch
                .get(&format!("{base}/hang"), 100, Duration::from_millis(500))
                .is_err()
        );
        assert!(started.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_host_that_does_not_exist_is_an_error() {
        assert!(
            HttpFetch
                .get("http://127.0.0.1:1/x", 10, Duration::from_secs(2))
                .is_err()
        );
    }
}
