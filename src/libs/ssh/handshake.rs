//! The client side of the two proxy protocols: HTTP `CONNECT` and SOCKS5.
//!
//! Pure byte builders and parsers, plus the handshake over any stream, so
//! everything here is tested without a proxy.

use std::net::IpAddr;

use anyhow::{bail, Result};
use base64::Engine;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

use crate::libs::models::Proxy;

const HEAD_LIMIT: usize = 16 * 1024;

// -- HTTP CONNECT -----------------------------------------------------------

pub(super) fn authority(host: &str, port: u16) -> String {
    if host.contains(':') && !host.starts_with('[') {
        format!("[{host}]:{port}")
    } else {
        format!("{host}:{port}")
    }
}

fn plain(value: &str) -> bool {
    !value.chars().any(|c| c.is_control() || c == ' ')
}

/// The request line and headers. Refuses anything that could inject a header.
pub fn http_connect_request(host: &str, port: u16, auth: Option<(&str, &str)>) -> Result<Vec<u8>> {
    if host.is_empty() || !plain(host) {
        bail!("The destination address is not valid for a proxy");
    }
    let to = authority(host, port);
    let mut text = format!("CONNECT {to} HTTP/1.1\r\nHost: {to}\r\n");
    if let Some((user, password)) = auth {
        let token = base64::engine::general_purpose::STANDARD.encode(format!("{user}:{password}"));
        text.push_str(&format!("Proxy-Authorization: Basic {token}\r\n"));
    }
    text.push_str("Proxy-Connection: Keep-Alive\r\n\r\n");
    Ok(text.into_bytes())
}

/// Reads the status line of the proxy's answer; `Ok` only for 2xx.
pub fn http_connect_status(head: &str) -> Result<()> {
    let line = head.lines().next().unwrap_or("").trim();
    let mut parts = line.splitn(3, ' ');
    let version = parts.next().unwrap_or("");
    let code = parts.next().and_then(|code| code.parse::<u16>().ok());
    let (true, Some(code)) = (version.starts_with("HTTP/"), code) else {
        bail!("The proxy did not answer as an HTTP proxy");
    };
    match code {
        200..=299 => Ok(()),
        407 => bail!("The proxy asked for a user and password, or refused the ones given (407)"),
        403 => bail!("The proxy does not allow connecting to this destination (403)"),
        502..=504 => bail!("The proxy could not reach the destination ({code})"),
        other => bail!("The proxy refused the connection (status {other})"),
    }
}

pub(super) async fn http_connect<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    host: &str,
    port: u16,
    proxy: &Proxy,
) -> Result<()> {
    let auth =
        (!proxy.username.is_empty()).then_some((proxy.username.as_str(), proxy.password.as_str()));
    stream
        .write_all(&http_connect_request(host, port, auth)?)
        .await?;
    // One byte at a time: anything read past the blank line would belong to
    // the SSH conversation that follows and would be lost.
    let mut head = Vec::new();
    while !head.ends_with(b"\r\n\r\n") {
        if head.len() >= HEAD_LIMIT {
            bail!("The proxy's answer is too long to be an HTTP answer");
        }
        let mut byte = [0u8; 1];
        if stream.read(&mut byte).await? == 0 {
            bail!("The proxy closed the connection without answering");
        }
        head.push(byte[0]);
    }
    http_connect_status(&String::from_utf8_lossy(&head))
}

// -- SOCKS5 (RFC 1928, RFC 1929) --------------------------------------------

pub fn socks5_greeting(with_password: bool) -> Vec<u8> {
    if with_password {
        vec![5, 2, 0x00, 0x02]
    } else {
        vec![5, 1, 0x00]
    }
}

/// RFC 1929: version 1, then user and password, each with a length byte.
pub fn socks5_password_request(user: &str, password: &str) -> Result<Vec<u8>> {
    let (user, password) = (user.as_bytes(), password.as_bytes());
    if user.len() > 255 || password.len() > 255 {
        bail!("SOCKS5 accepts a user and a password of at most 255 bytes each");
    }
    let mut out = vec![1, user.len() as u8];
    out.extend_from_slice(user);
    out.push(password.len() as u8);
    out.extend_from_slice(password);
    Ok(out)
}

/// CONNECT with the destination as an address when it is one, else as a name
/// for the proxy to resolve (so a name that only the proxy's network knows
/// still works).
pub fn socks5_connect_request(host: &str, port: u16) -> Result<Vec<u8>> {
    let mut out = vec![5, 1, 0];
    match host.parse::<IpAddr>() {
        Ok(IpAddr::V4(ip)) => {
            out.push(1);
            out.extend_from_slice(&ip.octets());
        }
        Ok(IpAddr::V6(ip)) => {
            out.push(4);
            out.extend_from_slice(&ip.octets());
        }
        Err(_) => {
            if host.is_empty() || host.len() > 255 {
                bail!("The destination address is not valid for a proxy");
            }
            out.push(3);
            out.push(host.len() as u8);
            out.extend_from_slice(host.as_bytes());
        }
    }
    out.extend_from_slice(&port.to_be_bytes());
    Ok(out)
}

/// What a reply code means, in words a person can act on.
pub fn socks5_reply_text(code: u8) -> &'static str {
    match code {
        1 => "The SOCKS5 proxy failed on its own side",
        2 => "The SOCKS5 proxy's rules do not allow this connection",
        3 => "The SOCKS5 proxy has no route to the destination's network",
        4 => "The SOCKS5 proxy could not reach the destination host",
        5 => "The destination refused the connection: the port is closed",
        6 => "The SOCKS5 proxy gave up waiting for the destination",
        7 => "The SOCKS5 proxy does not support this kind of request",
        8 => "The SOCKS5 proxy does not support this kind of address",
        _ => "The SOCKS5 proxy refused the connection",
    }
}

pub(super) async fn socks5_connect<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
    host: &str,
    port: u16,
    proxy: &Proxy,
) -> Result<()> {
    let with_password = !proxy.username.is_empty();
    stream.write_all(&socks5_greeting(with_password)).await?;
    let mut chosen = [0u8; 2];
    stream.read_exact(&mut chosen).await?;
    if chosen[0] != 5 {
        bail!("The proxy did not answer as a SOCKS5 proxy");
    }
    match chosen[1] {
        0x00 => {}
        0x02 if with_password => {
            stream
                .write_all(&socks5_password_request(&proxy.username, &proxy.password)?)
                .await?;
            let mut verdict = [0u8; 2];
            stream.read_exact(&mut verdict).await?;
            if verdict[1] != 0 {
                bail!("The SOCKS5 proxy refused the user and password");
            }
        }
        0x02 => bail!("The SOCKS5 proxy asks for a user and password, and none is set"),
        0xFF => bail!("The SOCKS5 proxy accepts none of the ways of signing in offered"),
        _ => bail!("The SOCKS5 proxy chose a way of signing in that is not supported"),
    }
    stream
        .write_all(&socks5_connect_request(host, port)?)
        .await?;
    let mut head = [0u8; 4];
    stream.read_exact(&mut head).await?;
    if head[0] != 5 {
        bail!("The proxy did not answer as a SOCKS5 proxy");
    }
    if head[1] != 0 {
        bail!("{}", socks5_reply_text(head[1]));
    }
    // The bound address that follows is of no use, but must be consumed.
    let rest = match head[3] {
        1 => 4 + 2,
        4 => 16 + 2,
        3 => {
            let mut length = [0u8; 1];
            stream.read_exact(&mut length).await?;
            length[0] as usize + 2
        }
        _ => bail!("The SOCKS5 proxy's answer is malformed"),
    };
    let mut skip = vec![0u8; rest];
    stream.read_exact(&mut skip).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::libs::models::ProxyKind;

    #[test]
    fn the_http_request_names_the_destination() {
        let text =
            String::from_utf8(http_connect_request("example.com", 22, None).unwrap()).unwrap();
        assert!(text.starts_with("CONNECT example.com:22 HTTP/1.1\r\n"));
        assert!(text.ends_with("\r\n\r\n"));
        assert!(!text.contains("Proxy-Authorization"));
    }

    #[test]
    fn the_http_request_carries_basic_credentials_and_brackets_ipv6() {
        let bytes = http_connect_request("::1", 22, Some(("user", "pass"))).unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(text.contains("CONNECT [::1]:22 "));
        assert!(text.contains("Proxy-Authorization: Basic dXNlcjpwYXNz\r\n"));
    }

    #[test]
    fn an_address_that_could_inject_a_header_is_refused() {
        assert!(http_connect_request("a\r\nX: y", 22, None).is_err());
    }

    #[test]
    fn the_http_answer_is_judged_by_its_status() {
        assert!(http_connect_status("HTTP/1.1 200 Connection established\r\n\r\n").is_ok());
        assert!(http_connect_status("HTTP/1.0 200 OK\r\n\r\n").is_ok());
        let denied = http_connect_status("HTTP/1.1 407 Proxy Authentication Required\r\n\r\n");
        assert!(denied.unwrap_err().to_string().contains("407"));
        let other = http_connect_status("HTTP/1.1 500 Oops\r\n\r\n");
        assert!(other.unwrap_err().to_string().contains("500"));
    }

    #[test]
    fn a_malformed_status_line_is_not_taken_for_success() {
        assert!(http_connect_status("").is_err());
        assert!(http_connect_status("SSH-2.0-OpenSSH_9.6\r\n").is_err());
        assert!(http_connect_status("HTTP/1.1 abc OK\r\n\r\n").is_err());
    }

    #[test]
    fn the_socks5_greeting_offers_only_what_it_can_use() {
        assert_eq!(socks5_greeting(false), [5, 1, 0]);
        assert_eq!(socks5_greeting(true), [5, 2, 0, 2]);
    }

    #[test]
    fn the_socks5_password_request_follows_rfc_1929() {
        let bytes = socks5_password_request("ab", "xyz").unwrap();
        assert_eq!(bytes, [1, 2, b'a', b'b', 3, b'x', b'y', b'z']);
        assert!(socks5_password_request(&"u".repeat(256), "p").is_err());
    }

    #[test]
    fn the_socks5_connect_request_uses_the_right_address_type() {
        assert_eq!(
            socks5_connect_request("10.0.0.1", 22).unwrap(),
            [5, 1, 0, 1, 10, 0, 0, 1, 0, 22]
        );
        let name = socks5_connect_request("a.io", 443).unwrap();
        assert_eq!(&name[..5], [5, 1, 0, 3, 4]);
        assert_eq!(&name[5..], [b'a', b'.', b'i', b'o', 1, 187]);
        assert_eq!(socks5_connect_request("::1", 22).unwrap()[3], 4);
    }

    #[tokio::test]
    async fn the_socks5_client_walks_the_whole_handshake() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let proxy = Proxy {
            kind: ProxyKind::Socks5,
            username: "u".into(),
            password: "p".into(),
            ..Proxy::default()
        };
        let serving = tokio::spawn(async move {
            let mut buffer = [0u8; 4];
            server.read_exact(&mut buffer).await.unwrap();
            assert_eq!(buffer, [5, 2, 0, 2]);
            server.write_all(&[5, 2]).await.unwrap();
            let mut auth = [0u8; 5];
            server.read_exact(&mut auth).await.unwrap();
            assert_eq!(auth, [1, 1, b'u', 1, b'p']);
            server.write_all(&[1, 0]).await.unwrap();
            let mut request = [0u8; 10];
            server.read_exact(&mut request).await.unwrap();
            assert_eq!(request, [5, 1, 0, 1, 10, 0, 0, 1, 0, 22]);
            server
                .write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
        });
        socks5_connect(&mut client, "10.0.0.1", 22, &proxy)
            .await
            .unwrap();
        serving.await.unwrap();
    }

    #[tokio::test]
    async fn a_socks5_refusal_names_what_to_do() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        let serving = tokio::spawn(async move {
            let mut buffer = [0u8; 3];
            server.read_exact(&mut buffer).await.unwrap();
            server.write_all(&[5, 0]).await.unwrap();
            let mut request = [0u8; 10];
            server.read_exact(&mut request).await.unwrap();
            server
                .write_all(&[5, 5, 0, 1, 0, 0, 0, 0, 0, 0])
                .await
                .unwrap();
        });
        let error = socks5_connect(&mut client, "10.0.0.1", 22, &Proxy::default())
            .await
            .unwrap_err();
        assert!(error.to_string().contains("port is closed"));
        serving.await.unwrap();
    }

    #[tokio::test]
    async fn the_http_client_stops_exactly_at_the_end_of_the_headers() {
        let (mut client, mut server) = tokio::io::duplex(1024);
        server
            .write_all(b"HTTP/1.1 200 OK\r\nX: y\r\n\r\nSSH-2.0-x\r\n")
            .await
            .unwrap();
        http_connect(&mut client, "h", 22, &Proxy::default())
            .await
            .unwrap();
        let mut rest = [0u8; 9];
        client.read_exact(&mut rest).await.unwrap();
        assert_eq!(&rest, b"SSH-2.0-x");
    }
}
