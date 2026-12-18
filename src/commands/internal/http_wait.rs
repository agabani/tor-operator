use std::{future::Future, process::ExitCode, str::FromStr, time::Duration};

use clap::Args;
use hyper::Uri;
use tokio::{
    io::{
        AsyncBufReadExt as _, AsyncRead, AsyncReadExt as _, AsyncWrite, AsyncWriteExt as _,
        BufReader,
    },
    net::TcpStream,
    time::Instant,
};

#[derive(Args, Debug)]
pub struct HttpWaitArgs {
    /// URL to request, as `http://HOST[:PORT][/PATH]`
    pub url: Url,

    /// Proxy to request it through, as `socks5h://HOST:PORT` or `http://HOST:PORT`
    #[arg(long)]
    pub proxy: Proxy,

    /// Seconds to keep trying before exiting 1 with the last error
    #[arg(long, default_value_t = 270)]
    pub timeout: u64,
}

pub async fn run(args: &HttpWaitArgs) -> ExitCode {
    let mut reason = None;

    let result = wait(
        Duration::from_secs(args.timeout),
        Duration::from_secs(5),
        || get(&args.proxy, &args.url),
        |error| {
            let error = error.to_string();
            if reason.as_ref() != Some(&error) {
                tracing::info!(url =% args.url, error =% error, "http wait waiting");
                eprintln!("{error}");
                reason = Some(error);
            }
        },
    )
    .await;

    match result {
        Ok(status_line) => {
            tracing::info!(url =% args.url, status_line =% status_line, "http wait passed");
            println!("{} answered {status_line}", args.url);
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(url =% args.url, error =% error, "http wait failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[derive(Debug)]
pub enum Error {
    /// The proxy could not be reached.
    ProxyConnect {
        proxy: String,
        error: std::io::Error,
    },

    /// The proxy answered in a way this client does not understand.
    ProxyProtocol { proxy: String, detail: String },

    /// The connection broke or the answer was not HTTP.
    Request { url: String, detail: String },

    /// The SOCKS proxy could not open a connection to the host.
    Socks { target: String, code: u8 },

    /// The URL answered with a status other than 2xx.
    Status { url: String, status_line: String },

    /// No attempt succeeded in time.
    TimedOut {
        last: Option<Box<Error>>,
        timeout: Duration,
    },

    /// The HTTP proxy could not open a tunnel to the host.
    Tunnel { target: String, status_line: String },
}

impl std::error::Error for Error {}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::ProxyConnect { proxy, error } => {
                write!(f, "could not connect to the proxy at {proxy}: {error}")
            }
            Self::ProxyProtocol { proxy, detail } => {
                write!(f, "the proxy at {proxy} answered unexpectedly: {detail}")
            }
            Self::Request { url, detail } => write!(f, "request to {url} failed: {detail}"),
            Self::Socks { target, code } => write!(
                f,
                "the proxy could not reach {target}: {} (SOCKS reply {code:#04x})",
                socks_reply_meaning(*code)
            ),
            Self::Status { url, status_line } => write!(f, "{url} answered {status_line}"),
            Self::TimedOut { last, timeout } => match last {
                Some(last) => write!(
                    f,
                    "no answer within {} seconds; last error: {last}",
                    timeout.as_secs()
                ),
                None => write!(f, "no answer within {} seconds", timeout.as_secs()),
            },
            Self::Tunnel {
                target,
                status_line,
            } => write!(
                f,
                "the proxy could not open a tunnel to {target}: {status_line}"
            ),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proxy {
    /// An HTTP proxy, asked to open a tunnel with `CONNECT`.
    HttpTunnel(String),

    /// A SOCKS5 proxy, which resolves the host name itself.
    Socks5h(String),
}

impl Proxy {
    fn address(&self) -> &str {
        match self {
            Self::HttpTunnel(address) | Self::Socks5h(address) => address,
        }
    }
}

impl FromStr for Proxy {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const EXPECTED: &str = "expected socks5h://HOST:PORT or http://HOST:PORT";

        let uri: Uri = s.parse().map_err(|_| EXPECTED.to_string())?;
        let Some(authority) = uri.authority() else {
            return Err(EXPECTED.to_string());
        };
        if authority.port_u16().is_none() || !matches_root(&uri) {
            return Err(EXPECTED.to_string());
        }

        let address = authority.as_str().to_string();
        match uri.scheme_str() {
            Some("http") => Ok(Self::HttpTunnel(address)),
            Some("socks5h") => Ok(Self::Socks5h(address)),
            _ => Err(EXPECTED.to_string()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Url {
    host: String,
    path: String,
    port: u16,
}

impl Url {
    fn authority(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }

    fn host_header(&self) -> String {
        if self.port == 80 {
            return self.host.clone();
        }
        self.authority()
    }
}

impl std::fmt::Display for Url {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "http://{}{}", self.host_header(), self.path)
    }
}

impl FromStr for Url {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        const EXPECTED: &str = "expected http://HOST[:PORT][/PATH]";

        let uri: Uri = s.parse().map_err(|_| EXPECTED.to_string())?;
        if uri.scheme_str() != Some("http") {
            return Err(EXPECTED.to_string());
        }
        let Some(host) = uri.host() else {
            return Err(EXPECTED.to_string());
        };

        Ok(Self {
            host: host.to_string(),
            path: uri
                .path_and_query()
                .map_or_else(|| "/".to_string(), ToString::to_string),
            port: uri.port_u16().unwrap_or(80),
        })
    }
}

/// Requests the URL through the proxy, returning the status line of a 2xx
/// answer.
///
/// # Errors
///
/// Returns an error naming the step that failed: the proxy, the tunnel or
/// SOCKS connection, or the request.
pub async fn get(proxy: &Proxy, url: &Url) -> Result<String, Error> {
    let stream =
        TcpStream::connect(proxy.address())
            .await
            .map_err(|error| Error::ProxyConnect {
                proxy: proxy.address().to_string(),
                error,
            })?;

    get_through(stream, proxy, url).await
}

async fn get_through<S: AsyncRead + AsyncWrite + Unpin>(
    stream: S,
    proxy: &Proxy,
    url: &Url,
) -> Result<String, Error> {
    let mut stream = BufReader::new(stream);

    match proxy {
        Proxy::HttpTunnel(address) => http_tunnel(&mut stream, address, url).await?,
        Proxy::Socks5h(address) => socks5h(&mut stream, address, url).await?,
    }

    let request_failed = |detail: String| Error::Request {
        url: url.to_string(),
        detail,
    };

    let request = format!(
        "GET {} HTTP/1.1\r\nHost: {}\r\nUser-Agent: tor-operator\r\nConnection: close\r\n\r\n",
        url.path,
        url.host_header()
    );
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| request_failed(error.to_string()))?;

    let status_line = read_head(&mut stream).await.map_err(request_failed)?;
    if !is_success(&status_line) {
        return Err(Error::Status {
            url: url.to_string(),
            status_line,
        });
    }

    Ok(status_line)
}

async fn http_tunnel<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufReader<S>,
    proxy: &str,
    url: &Url,
) -> Result<(), Error> {
    let protocol_error = |detail: String| Error::ProxyProtocol {
        proxy: proxy.to_string(),
        detail,
    };

    let target = url.authority();
    let request = format!("CONNECT {target} HTTP/1.1\r\nHost: {target}\r\n\r\n");
    stream
        .write_all(request.as_bytes())
        .await
        .map_err(|error| protocol_error(error.to_string()))?;

    let status_line = read_head(stream).await.map_err(protocol_error)?;
    if !is_success(&status_line) {
        return Err(Error::Tunnel {
            target,
            status_line,
        });
    }

    Ok(())
}

async fn socks5h<S: AsyncRead + AsyncWrite + Unpin>(
    stream: &mut BufReader<S>,
    proxy: &str,
    url: &Url,
) -> Result<(), Error> {
    let protocol_error = |detail: String| Error::ProxyProtocol {
        proxy: proxy.to_string(),
        detail,
    };
    let io_error = |error: std::io::Error| protocol_error(error.to_string());

    let host = url.host.as_bytes();
    let Ok(host_length) = u8::try_from(host.len()) else {
        return Err(protocol_error(
            "host name longer than 255 bytes".to_string(),
        ));
    };

    // Greeting: version 5, one method, no authentication.
    stream
        .write_all(&[0x05, 0x01, 0x00])
        .await
        .map_err(io_error)?;
    let mut choice = [0; 2];
    stream.read_exact(&mut choice).await.map_err(io_error)?;
    if choice != [0x05, 0x00] {
        return Err(protocol_error(format!(
            "no SOCKS5 method without authentication ({choice:02x?})"
        )));
    }

    // Request: CONNECT to a domain name, which the proxy resolves.
    let mut request = vec![0x05, 0x01, 0x00, 0x03, host_length];
    request.extend_from_slice(host);
    request.extend_from_slice(&url.port.to_be_bytes());
    stream.write_all(&request).await.map_err(io_error)?;

    let mut reply = [0; 4];
    stream.read_exact(&mut reply).await.map_err(io_error)?;
    if reply[0] != 0x05 {
        return Err(protocol_error(format!("not a SOCKS5 reply ({reply:02x?})")));
    }
    if reply[1] != 0x00 {
        return Err(Error::Socks {
            target: url.authority(),
            code: reply[1],
        });
    }

    // The bound address, which is not needed, then the bound port.
    let address_length = match reply[3] {
        0x01 => 4,
        0x03 => usize::from(stream.read_u8().await.map_err(io_error)?),
        0x04 => 16,
        address_type => {
            return Err(protocol_error(format!(
                "unknown SOCKS5 address type {address_type:#04x}"
            )));
        }
    };
    let mut bound = vec![0; address_length + 2];
    stream.read_exact(&mut bound).await.map_err(io_error)?;

    Ok(())
}

/// Runs `attempt` every `interval` until it succeeds or `timeout` has passed,
/// calling `on_error` with each failure.
///
/// # Errors
///
/// Returns [`Error::TimedOut`], with the last failure, when no attempt
/// succeeded in time.
pub async fn wait<A, F>(
    timeout: Duration,
    interval: Duration,
    mut attempt: A,
    mut on_error: impl FnMut(&Error),
) -> Result<String, Error>
where
    A: FnMut() -> F,
    F: Future<Output = Result<String, Error>>,
{
    let deadline = Instant::now() + timeout;
    let mut last = None;

    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        match tokio::time::timeout(remaining, attempt()).await {
            Ok(Ok(status_line)) => return Ok(status_line),
            Ok(Err(error)) => {
                on_error(&error);
                last = Some(Box::new(error));
            }
            Err(_) => return Err(Error::TimedOut { last, timeout }),
        }

        if Instant::now() + interval >= deadline {
            return Err(Error::TimedOut { last, timeout });
        }
        tokio::time::sleep(interval).await;
    }
}

fn is_success(status_line: &str) -> bool {
    status_line
        .split_whitespace()
        .nth(1)
        .and_then(|code| code.parse::<u16>().ok())
        .is_some_and(|code| (200..300).contains(&code))
}

fn matches_root(uri: &Uri) -> bool {
    uri.path_and_query()
        .is_none_or(|path_and_query| path_and_query.as_str() == "/")
}

/// Reads an HTTP response head, returning its status line.
async fn read_head<S: AsyncRead + Unpin>(stream: &mut BufReader<S>) -> Result<String, String> {
    let mut status_line = String::new();
    if stream
        .read_line(&mut status_line)
        .await
        .map_err(|error| error.to_string())?
        == 0
    {
        return Err("connection closed before an answer".to_string());
    }
    let status_line = status_line.trim_end().to_string();
    if !status_line.starts_with("HTTP/") {
        return Err(format!("not an HTTP answer: {status_line:?}"));
    }

    loop {
        let mut header = String::new();
        if stream
            .read_line(&mut header)
            .await
            .map_err(|error| error.to_string())?
            == 0
            || header.trim_end().is_empty()
        {
            return Ok(status_line);
        }
    }
}

fn socks_reply_meaning(code: u8) -> &'static str {
    match code {
        0x01 => "general failure",
        0x02 => "connection not allowed",
        0x03 => "network unreachable",
        0x04 => "host unreachable",
        0x05 => "connection refused",
        0x06 => "TTL expired",
        0x07 => "command not supported",
        0x08 => "address type not supported",
        0xF0 => "onion service descriptor not found",
        0xF1 => "onion service descriptor is invalid",
        0xF2 => "onion service introduction failed",
        0xF3 => "onion service rendezvous failed",
        0xF4 => "onion service client authorization missing",
        0xF5 => "onion service client authorization wrong",
        0xF6 => "onion address invalid",
        0xF7 => "onion service introduction timed out",
        _ => "unknown error",
    }
}

#[cfg(test)]
mod tests {
    use std::{process::ExitCode, time::Duration};

    use tokio::{
        io::{AsyncRead, AsyncReadExt as _, AsyncWriteExt as _, DuplexStream, duplex},
        net::TcpListener,
    };

    use super::{Error, HttpWaitArgs, Proxy, Url, get, get_through, run, wait};

    /// Reads exactly `expected.len()` bytes and checks them.
    async fn expect(stream: &mut DuplexStream, expected: &[u8]) {
        let mut actual = vec![0; expected.len()];
        stream.read_exact(&mut actual).await.unwrap();
        assert_eq!(actual, expected);
    }

    /// Reads up to the end of an HTTP head and returns it.
    async fn expect_head(stream: &mut (impl AsyncRead + Unpin)) -> String {
        let mut head = Vec::new();
        while !head.ends_with(b"\r\n\r\n") {
            head.push(stream.read_u8().await.unwrap());
        }
        String::from_utf8(head).unwrap()
    }

    fn proxy_http_tunnel() -> Proxy {
        Proxy::HttpTunnel("proxy:1080".to_string())
    }

    fn proxy_socks5h() -> Proxy {
        Proxy::Socks5h("proxy:9050".to_string())
    }

    /// Answers a SOCKS5 greeting and request for `example.onion:80`.
    async fn socks5h_server(stream: &mut DuplexStream, reply: u8) {
        expect(stream, &[0x05, 0x01, 0x00]).await;
        stream.write_all(&[0x05, 0x00]).await.unwrap();
        let mut request = vec![0x05, 0x01, 0x00, 0x03, 13];
        request.extend_from_slice(b"example.onion");
        request.extend_from_slice(&[0x00, 0x50]);
        expect(stream, &request).await;
        stream
            .write_all(&[0x05, reply, 0x00, 0x01, 0, 0, 0, 0, 0, 0])
            .await
            .unwrap();
    }

    fn url() -> Url {
        "http://example.onion/readyz".parse().unwrap()
    }

    #[tokio::test]
    async fn get_proxy_unreachable_returns_proxy_connect_error() {
        // Arrange
        let address = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();

        // Act
        let actual = get(&Proxy::HttpTunnel(address.clone()), &url()).await;

        // Assert
        let actual = actual.unwrap_err().to_string();
        assert!(
            actual.starts_with(&format!("could not connect to the proxy at {address}: ")),
            "{actual}"
        );
    }

    #[tokio::test]
    async fn get_through_closed_returns_request_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect_head(&mut server).await;
            server.write_all(b"HTTP/1.0 200 OK\r\n\r\n").await.unwrap();
            expect_head(&mut server).await;
        });

        // Act
        let actual = get_through(client, &proxy_http_tunnel(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "request to http://example.onion/readyz failed: connection closed before an answer"
        );
    }

    #[tokio::test]
    async fn get_through_http_tunnel_refused_returns_tunnel_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect_head(&mut server).await;
            server
                .write_all(b"HTTP/1.0 405 Method Not Allowed\r\n\r\n")
                .await
                .unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_http_tunnel(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "the proxy could not open a tunnel to example.onion:80: HTTP/1.0 405 Method Not Allowed"
        );
    }

    #[tokio::test]
    async fn get_through_http_tunnel_returns_status_line() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            let connect = expect_head(&mut server).await;
            server
                .write_all(b"HTTP/1.0 200 OK\r\nServer: tor\r\n\r\n")
                .await
                .unwrap();
            let get = expect_head(&mut server).await;
            server
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await
                .unwrap();
            (connect, get)
        });

        // Act
        let actual = get_through(client, &proxy_http_tunnel(), &url()).await;

        // Assert
        let (connect, get) = proxy.await.unwrap();
        assert_eq!(actual.unwrap(), "HTTP/1.1 200 OK");
        assert_eq!(
            connect,
            "CONNECT example.onion:80 HTTP/1.1\r\nHost: example.onion:80\r\n\r\n"
        );
        assert_eq!(
            get,
            "GET /readyz HTTP/1.1\r\nHost: example.onion\r\nUser-Agent: tor-operator\r\nConnection: close\r\n\r\n"
        );
    }

    #[tokio::test]
    async fn get_through_not_http_returns_request_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            socks5h_server(&mut server, 0x00).await;
            expect_head(&mut server).await;
            server.write_all(b"SSH-2.0-OpenSSH\r\n").await.unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "request to http://example.onion/readyz failed: not an HTTP answer: \"SSH-2.0-OpenSSH\""
        );
    }

    #[tokio::test]
    async fn get_through_server_error_returns_status_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            socks5h_server(&mut server, 0x00).await;
            expect_head(&mut server).await;
            server
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                .await
                .unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "http://example.onion/readyz answered HTTP/1.1 503 Service Unavailable"
        );
    }

    #[tokio::test]
    async fn get_through_socks5h_authentication_required_returns_proxy_protocol_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect(&mut server, &[0x05, 0x01, 0x00]).await;
            server.write_all(&[0x05, 0xFF]).await.unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "the proxy at proxy:9050 answered unexpectedly: no SOCKS5 method without authentication ([05, ff])"
        );
    }

    #[tokio::test]
    async fn get_through_socks5h_descriptor_not_found_returns_socks_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            socks5h_server(&mut server, 0xF0).await;
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "the proxy could not reach example.onion:80: onion service descriptor not found (SOCKS reply 0xf0)"
        );
    }

    #[tokio::test]
    async fn get_through_socks5h_domain_bound_address_returns_status_line() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect(&mut server, &[0x05, 0x01, 0x00]).await;
            server.write_all(&[0x05, 0x00]).await.unwrap();
            let mut request = vec![0; 20];
            server.read_exact(&mut request).await.unwrap();
            server
                .write_all(&[
                    0x05, 0x00, 0x00, 0x03, 5, b'b', b'o', b'u', b'n', b'd', 0, 0,
                ])
                .await
                .unwrap();
            expect_head(&mut server).await;
            server.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(actual.unwrap(), "HTTP/1.1 200 OK");
    }

    #[tokio::test]
    async fn get_through_socks5h_not_socks5_reply_returns_proxy_protocol_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect(&mut server, &[0x05, 0x01, 0x00]).await;
            server.write_all(&[0x05, 0x00]).await.unwrap();
            let mut request = vec![0; 20];
            server.read_exact(&mut request).await.unwrap();
            server.write_all(&[0x04, 0x5A, 0x00, 0x00]).await.unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "the proxy at proxy:9050 answered unexpectedly: not a SOCKS5 reply ([04, 5a, 00, 00])"
        );
    }

    #[tokio::test]
    async fn get_through_socks5h_returns_status_line() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            socks5h_server(&mut server, 0x00).await;
            expect_head(&mut server).await;
            server
                .write_all(b"HTTP/1.1 204 No Content\r\n\r\n")
                .await
                .unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(actual.unwrap(), "HTTP/1.1 204 No Content");
    }

    #[tokio::test]
    async fn get_through_socks5h_unknown_address_type_returns_proxy_protocol_error() {
        // Arrange
        let (client, mut server) = duplex(1024);
        let proxy = tokio::spawn(async move {
            expect(&mut server, &[0x05, 0x01, 0x00]).await;
            server.write_all(&[0x05, 0x00]).await.unwrap();
            let mut request = vec![0; 20];
            server.read_exact(&mut request).await.unwrap();
            server.write_all(&[0x05, 0x00, 0x00, 0x09]).await.unwrap();
        });

        // Act
        let actual = get_through(client, &proxy_socks5h(), &url()).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(
            actual.unwrap_err().to_string(),
            "the proxy at proxy:9050 answered unexpectedly: unknown SOCKS5 address type 0x09"
        );
    }

    #[test]
    fn proxy_from_str_http_returns_http_tunnel() {
        // Act
        let actual = "http://proxy:1080".parse::<Proxy>();

        // Assert
        assert_eq!(actual, Ok(Proxy::HttpTunnel("proxy:1080".to_string())));
    }

    #[test]
    fn proxy_from_str_no_port_returns_error() {
        // Act
        let actual = "socks5h://proxy".parse::<Proxy>();

        // Assert
        assert_eq!(
            actual,
            Err("expected socks5h://HOST:PORT or http://HOST:PORT".to_string())
        );
    }

    #[test]
    fn proxy_from_str_path_returns_error() {
        // Act
        let actual = "http://proxy:1080/path".parse::<Proxy>();

        // Assert
        assert_eq!(
            actual,
            Err("expected socks5h://HOST:PORT or http://HOST:PORT".to_string())
        );
    }

    #[test]
    fn proxy_from_str_socks5_returns_error() {
        // Act
        let actual = "socks5://proxy:9050".parse::<Proxy>();

        // Assert
        assert_eq!(
            actual,
            Err("expected socks5h://HOST:PORT or http://HOST:PORT".to_string())
        );
    }

    #[test]
    fn proxy_from_str_socks5h_returns_socks5h() {
        // Act
        let actual = "socks5h://proxy:9050".parse::<Proxy>();

        // Assert
        assert_eq!(actual, Ok(Proxy::Socks5h("proxy:9050".to_string())));
    }

    #[tokio::test]
    async fn run_http_tunnel_returns_success() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = HttpWaitArgs {
            proxy: Proxy::HttpTunnel(listener.local_addr().unwrap().to_string()),
            timeout: 60,
            url: url(),
        };
        let proxy = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            expect_head(&mut stream).await;
            stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n").await.unwrap();
            expect_head(&mut stream).await;
            stream.write_all(b"HTTP/1.1 200 OK\r\n\r\n").await.unwrap();
        });

        // Act
        let actual = run(&args).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(actual, ExitCode::SUCCESS);
    }

    #[tokio::test]
    async fn run_server_error_returns_failure() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = HttpWaitArgs {
            proxy: Proxy::HttpTunnel(listener.local_addr().unwrap().to_string()),
            timeout: 1,
            url: url(),
        };
        let proxy = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            expect_head(&mut stream).await;
            stream.write_all(b"HTTP/1.0 200 OK\r\n\r\n").await.unwrap();
            expect_head(&mut stream).await;
            stream
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                .await
                .unwrap();
        });

        // Act
        let actual = run(&args).await;

        // Assert
        proxy.await.unwrap();
        assert_eq!(actual, ExitCode::FAILURE);
    }

    #[test]
    fn url_from_str_https_returns_error() {
        // Act
        let actual = "https://example.onion/".parse::<Url>();

        // Assert
        assert_eq!(
            actual,
            Err("expected http://HOST[:PORT][/PATH]".to_string())
        );
    }

    #[test]
    fn url_from_str_no_path_returns_root() {
        // Act
        let actual = "http://example.onion".parse::<Url>().unwrap();

        // Assert
        assert_eq!(actual.to_string(), "http://example.onion/");
    }

    #[test]
    fn url_from_str_port_returns_port() {
        // Act
        let actual = "http://example.onion:8080/readyz?full=1"
            .parse::<Url>()
            .unwrap();

        // Assert
        assert_eq!(
            (actual.authority(), actual.to_string()),
            (
                "example.onion:8080".to_string(),
                "http://example.onion:8080/readyz?full=1".to_string()
            )
        );
    }

    #[tokio::test]
    async fn wait_always_failing_returns_timed_out_with_last_error() {
        // Arrange
        let mut errors = 0;

        // Act
        let actual = wait(
            Duration::from_millis(50),
            Duration::from_millis(10),
            || async {
                Err(Error::Status {
                    url: "http://example.onion/".to_string(),
                    status_line: "HTTP/1.1 503 Service Unavailable".to_string(),
                })
            },
            |_| errors += 1,
        )
        .await;

        // Assert
        assert!(errors > 1);
        assert_eq!(
            actual.unwrap_err().to_string(),
            "no answer within 0 seconds; last error: http://example.onion/ answered HTTP/1.1 503 Service Unavailable"
        );
    }

    #[tokio::test]
    async fn wait_hanging_returns_timed_out() {
        // Act
        let actual = wait(
            Duration::from_millis(50),
            Duration::from_millis(10),
            std::future::pending,
            |_| {},
        )
        .await;

        // Assert
        assert_eq!(
            actual.unwrap_err().to_string(),
            "no answer within 0 seconds"
        );
    }

    #[tokio::test]
    async fn wait_succeeding_later_returns_status_line() {
        // Arrange
        let mut attempts = 0;

        // Act
        let actual = wait(
            Duration::from_secs(5),
            Duration::from_millis(10),
            || {
                attempts += 1;
                let attempt = attempts;
                async move {
                    if attempt < 3 {
                        return Err(Error::Request {
                            url: "http://example.onion/".to_string(),
                            detail: "connection closed before an answer".to_string(),
                        });
                    }
                    Ok("HTTP/1.1 200 OK".to_string())
                }
            },
            |_| {},
        )
        .await;

        // Assert
        assert_eq!(
            (actual.unwrap(), attempts),
            ("HTTP/1.1 200 OK".to_string(), 3)
        );
    }
}
