//! The server side of SOCKS5, for dynamic (`-D`) tunnels.
//!
//! Only what a browser and `curl` use: no authentication (method 0x00), the
//! CONNECT command, and the three address types. BIND and UDP ASSOCIATE are
//! answered with the proper reply code instead of a dropped connection: a
//! client that gets no reply retries forever.
//!
//! The parsers read from any `AsyncRead`, so they are tested against plain
//! byte slices and need no socket.

use std::net::{Ipv4Addr, Ipv6Addr};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

const VERSION: u8 = 5;
const NO_AUTHENTICATION: u8 = 0x00;
const NO_ACCEPTABLE_METHOD: u8 = 0xFF;
const CONNECT: u8 = 0x01;

/// Reply codes of RFC 1928, section 6.
pub mod reply {
    pub const SUCCEEDED: u8 = 0x00;
    pub const GENERAL_FAILURE: u8 = 0x01;
    pub const HOST_UNREACHABLE: u8 = 0x04;
    pub const CONNECTION_REFUSED: u8 = 0x05;
    pub const COMMAND_NOT_SUPPORTED: u8 = 0x07;
    pub const ADDRESS_NOT_SUPPORTED: u8 = 0x08;
}

/// Where the client asked to go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Destination {
    V4(Ipv4Addr, u16),
    V6(Ipv6Addr, u16),
    Domain(String, u16),
}

impl Destination {
    /// The host as the server's `direct-tcpip` request wants it.
    pub fn host(&self) -> String {
        match self {
            Destination::V4(address, _) => address.to_string(),
            Destination::V6(address, _) => address.to_string(),
            Destination::Domain(name, _) => name.clone(),
        }
    }

    pub fn port(&self) -> u16 {
        match self {
            Destination::V4(_, port) | Destination::V6(_, port) | Destination::Domain(_, port) => {
                *port
            }
        }
    }
}

/// Why the negotiation did not produce a destination.
#[derive(Debug, PartialEq, Eq)]
pub enum SocksError {
    /// The client closed or stalled before finishing its request.
    Truncated,
    /// Not SOCKS5 at all (a browser configured for SOCKS4, or plain HTTP).
    NotSocks5,
    /// The client offers no method but authentication, which is not served.
    NoAcceptableMethod,
    /// BIND, UDP ASSOCIATE or anything else but CONNECT.
    UnsupportedCommand,
    UnsupportedAddress,
    /// An empty or non-text domain.
    BadDomain,
}

impl SocksError {
    /// What to tell the client, when there is still someone to tell.
    pub fn reply_code(&self) -> u8 {
        match self {
            SocksError::UnsupportedCommand => reply::COMMAND_NOT_SUPPORTED,
            SocksError::UnsupportedAddress => reply::ADDRESS_NOT_SUPPORTED,
            _ => reply::GENERAL_FAILURE,
        }
    }
}

async fn byte<R: AsyncRead + Unpin>(from: &mut R) -> Result<u8, SocksError> {
    from.read_u8().await.map_err(|_| SocksError::Truncated)
}

async fn port<R: AsyncRead + Unpin>(from: &mut R) -> Result<u16, SocksError> {
    from.read_u16().await.map_err(|_| SocksError::Truncated)
}

/// Reads the method list the client offers.
pub async fn read_greeting<R: AsyncRead + Unpin>(from: &mut R) -> Result<Vec<u8>, SocksError> {
    if byte(from).await? != VERSION {
        return Err(SocksError::NotSocks5);
    }
    let count = byte(from).await? as usize;
    let mut methods = vec![0u8; count];
    from.read_exact(&mut methods)
        .await
        .map_err(|_| SocksError::Truncated)?;
    Ok(methods)
}

/// Reads the CONNECT request that follows the greeting.
pub async fn read_request<R: AsyncRead + Unpin>(from: &mut R) -> Result<Destination, SocksError> {
    if byte(from).await? != VERSION {
        return Err(SocksError::NotSocks5);
    }
    let command = byte(from).await?;
    let _reserved = byte(from).await?;
    let kind = byte(from).await?;

    // The address is read before the command is refused: the client has
    // already sent it, and a reply is only sensible once the request is
    // consumed. An unknown address type cannot be consumed, so it is refused
    // at once.
    let destination = match kind {
        0x01 => {
            let mut octets = [0u8; 4];
            from.read_exact(&mut octets)
                .await
                .map_err(|_| SocksError::Truncated)?;
            Destination::V4(Ipv4Addr::from(octets), port(from).await?)
        }
        0x03 => {
            let length = byte(from).await? as usize;
            let mut name = vec![0u8; length];
            from.read_exact(&mut name)
                .await
                .map_err(|_| SocksError::Truncated)?;
            let name = String::from_utf8(name).map_err(|_| SocksError::BadDomain)?;
            let at = port(from).await?;
            if name.is_empty() {
                return Err(SocksError::BadDomain);
            }
            Destination::Domain(name, at)
        }
        0x04 => {
            let mut octets = [0u8; 16];
            from.read_exact(&mut octets)
                .await
                .map_err(|_| SocksError::Truncated)?;
            Destination::V6(Ipv6Addr::from(octets), port(from).await?)
        }
        _ => return Err(SocksError::UnsupportedAddress),
    };

    if command != CONNECT {
        return Err(SocksError::UnsupportedCommand);
    }
    Ok(destination)
}

/// Writes a reply. The bound address is always `0.0.0.0:0`: nothing a client
/// of a tunnel can use, and not worth revealing the local socket.
pub async fn send_reply<W: AsyncWrite + Unpin>(to: &mut W, code: u8) -> std::io::Result<()> {
    to.write_all(&[VERSION, code, 0, 0x01, 0, 0, 0, 0, 0, 0])
        .await?;
    to.flush().await
}

/// The whole handshake: greeting, then request. A refusal is answered here;
/// success leaves the reply to the caller, who knows whether the far end
/// opened.
pub async fn negotiate<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut S,
) -> Result<Destination, SocksError> {
    let methods = read_greeting(stream).await?;
    if !methods.contains(&NO_AUTHENTICATION) {
        let _ = stream.write_all(&[VERSION, NO_ACCEPTABLE_METHOD]).await;
        return Err(SocksError::NoAcceptableMethod);
    }
    stream
        .write_all(&[VERSION, NO_AUTHENTICATION])
        .await
        .map_err(|_| SocksError::Truncated)?;

    match read_request(stream).await {
        Ok(destination) => Ok(destination),
        Err(error) => {
            if error != SocksError::Truncated && error != SocksError::NotSocks5 {
                let _ = send_reply(stream, error.reply_code()).await;
            }
            Err(error)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_domain_connect_request_is_read() {
        let mut bytes: &[u8] = b"\x05\x01\x00\x03\x0bexample.com\x01\xbb";
        let found = read_request(&mut bytes).await;
        assert_eq!(found, Ok(Destination::Domain("example.com".into(), 443)));
    }

    #[tokio::test]
    async fn an_ipv4_connect_request_is_read() {
        let mut bytes: &[u8] = &[5, 1, 0, 1, 10, 0, 0, 7, 0x1f, 0x90];
        let found = read_request(&mut bytes).await.unwrap();
        assert_eq!(found, Destination::V4(Ipv4Addr::new(10, 0, 0, 7), 8080));
        assert_eq!(found.host(), "10.0.0.7");
        assert_eq!(found.port(), 8080);
    }

    #[tokio::test]
    async fn an_ipv6_connect_request_is_read() {
        let mut bytes = vec![5, 1, 0, 4];
        bytes.extend_from_slice(&Ipv6Addr::LOCALHOST.octets());
        bytes.extend_from_slice(&[0, 22]);
        let found = read_request(&mut bytes.as_slice()).await;
        assert_eq!(found, Ok(Destination::V6(Ipv6Addr::LOCALHOST, 22)));
    }

    #[tokio::test]
    async fn a_truncated_request_is_not_a_destination() {
        let mut bytes: &[u8] = b"\x05\x01\x00\x03\x0bexample";
        assert_eq!(read_request(&mut bytes).await, Err(SocksError::Truncated));
        let mut empty: &[u8] = b"";
        assert_eq!(read_request(&mut empty).await, Err(SocksError::Truncated));
    }

    #[tokio::test]
    async fn bind_and_udp_associate_are_refused_with_a_code() {
        for command in [0x02u8, 0x03] {
            let mut bytes: &[u8] = &[5, command, 0, 1, 1, 2, 3, 4, 0, 80];
            let error = read_request(&mut bytes).await.unwrap_err();
            assert_eq!(error, SocksError::UnsupportedCommand);
            assert_eq!(error.reply_code(), reply::COMMAND_NOT_SUPPORTED);
        }
    }

    #[tokio::test]
    async fn an_unknown_address_type_is_refused_with_a_code() {
        let mut bytes: &[u8] = &[5, 1, 0, 9, 1, 2];
        let error = read_request(&mut bytes).await.unwrap_err();
        assert_eq!(error.reply_code(), reply::ADDRESS_NOT_SUPPORTED);
    }

    #[tokio::test]
    async fn an_empty_domain_is_refused() {
        let mut bytes: &[u8] = &[5, 1, 0, 3, 0, 0, 80];
        assert_eq!(read_request(&mut bytes).await, Err(SocksError::BadDomain));
    }

    #[tokio::test]
    async fn socks4_is_not_socks5() {
        let mut bytes: &[u8] = &[4, 1, 0, 80, 1, 2, 3, 4, 0];
        assert_eq!(read_greeting(&mut bytes).await, Err(SocksError::NotSocks5));
    }

    #[tokio::test]
    async fn the_greeting_lists_the_methods() {
        let mut bytes: &[u8] = &[5, 2, 0x02, 0x00];
        assert_eq!(read_greeting(&mut bytes).await, Ok(vec![0x02, 0x00]));
    }

    /// The full handshake over a real pair of pipes: the client sees the
    /// method choice, and a refused command gets its reply instead of silence.
    #[tokio::test]
    async fn the_handshake_answers_a_refused_command() {
        let (mut client, mut server) = tokio::io::duplex(256);
        let serving = tokio::spawn(async move { negotiate(&mut server).await });

        client.write_all(&[5, 1, 0]).await.unwrap();
        let mut choice = [0u8; 2];
        client.read_exact(&mut choice).await.unwrap();
        assert_eq!(choice, [5, 0]);

        client
            .write_all(&[5, 3, 0, 1, 1, 2, 3, 4, 0, 80])
            .await
            .unwrap();
        let mut answer = [0u8; 10];
        client.read_exact(&mut answer).await.unwrap();
        assert_eq!(answer[..2], [5, reply::COMMAND_NOT_SUPPORTED]);
        assert_eq!(serving.await.unwrap(), Err(SocksError::UnsupportedCommand));
    }

    #[tokio::test]
    async fn a_client_that_needs_authentication_is_told_no() {
        let (mut client, mut server) = tokio::io::duplex(64);
        let serving = tokio::spawn(async move { negotiate(&mut server).await });
        client.write_all(&[5, 1, 0x02]).await.unwrap();
        let mut choice = [0u8; 2];
        client.read_exact(&mut choice).await.unwrap();
        assert_eq!(choice, [5, 0xFF]);
        assert_eq!(serving.await.unwrap(), Err(SocksError::NoAcceptableMethod));
    }
}
