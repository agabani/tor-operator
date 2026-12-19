use std::{
    fmt::{self, Write as _},
    io,
    path::Path,
    time::Duration,
};

use hmac::{Hmac, KeyInit as _, Mac as _};
use rand::TryRng as _;
use sha2::Sha256;
use tokio::{
    io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader},
    net::TcpStream,
    time::Instant,
};

const SAFECOOKIE_CONTROLLER_TO_SERVER: &[u8] =
    b"Tor safe cookie authentication controller-to-server hash";
const SAFECOOKIE_SERVER_TO_CONTROLLER: &[u8] =
    b"Tor safe cookie authentication server-to-controller hash";

const DEADLINE: Duration = Duration::from_secs(4);

pub struct Control<S> {
    deadline: Instant,
    stream: BufReader<S>,
}

impl Control<TcpStream> {
    /// # Errors
    ///
    /// Returns an error if the control port cannot be connected to.
    pub async fn connect_tcp(address: &str) -> Result<Self> {
        let deadline = Instant::now() + DEADLINE;

        let stream = by_deadline(deadline, TcpStream::connect(address))
            .await
            .map_err(|error| {
                ControlError(format!(
                    "could not connect to tor's control port {address}: {error}"
                ))
            })?;

        Ok(Self::new(stream, deadline))
    }
}

#[cfg(unix)]
impl Control<tokio::net::UnixStream> {
    /// # Errors
    ///
    /// Returns an error if the control socket cannot be connected to.
    pub async fn connect_unix(path: &Path) -> Result<Self> {
        let deadline = Instant::now() + DEADLINE;

        let stream = by_deadline(deadline, tokio::net::UnixStream::connect(path))
            .await
            .map_err(|error| {
                ControlError(format!(
                    "could not connect to tor's control socket {}: {error}",
                    path.display()
                ))
            })?;

        Ok(Self::new(stream, deadline))
    }
}

#[cfg(not(unix))]
impl Control<tokio::io::Empty> {
    /// # Errors
    ///
    /// Always returns an error: unix sockets are not supported on this platform.
    pub fn connect_unix(path: &Path) -> impl Future<Output = Result<Self>> {
        std::future::ready(Err(ControlError(format!(
            "could not connect to tor's control socket {}: unix sockets are not supported on this platform",
            path.display()
        ))))
    }
}

impl<S: AsyncRead + AsyncWrite + Unpin> Control<S> {
    /// Every read and write must complete by `deadline`.
    pub fn new(stream: S, deadline: Instant) -> Self {
        Self {
            deadline,
            stream: BufReader::new(stream),
        }
    }

    /// # Errors
    ///
    /// Returns an error if tor offers no supported authentication method or rejects the
    /// authentication.
    pub async fn authenticate(&mut self) -> Result<()> {
        let mut client_nonce = [0_u8; 32];
        rand::rngs::SysRng
            .try_fill_bytes(&mut client_nonce)
            .map_err(|error| ControlError(format!("could not create a nonce: {error}")))?;

        self.authenticate_with(&client_nonce).await
    }

    /// # Errors
    ///
    /// Returns an error if tor does not answer or its bootstrap phase cannot be parsed.
    pub async fn bootstrap_phase(&mut self) -> Result<BootstrapPhase> {
        BootstrapPhase::parse(&self.get_info("status/bootstrap-phase").await?)
    }

    /// # Errors
    ///
    /// Returns an error if tor does not answer.
    pub async fn enough_dir_info(&mut self) -> Result<bool> {
        Ok(self.get_info("status/enough-dir-info").await? == "1")
    }

    /// # Errors
    ///
    /// Returns an error if tor does not answer.
    pub async fn version(&mut self) -> Result<String> {
        self.get_info("version").await
    }

    async fn authenticate_with(&mut self, client_nonce: &[u8; 32]) -> Result<()> {
        let reply = self.command("PROTOCOLINFO 1").await?;

        let auth = reply
            .lines
            .iter()
            .find_map(|line| line.strip_prefix("AUTH "))
            .ok_or_else(|| ControlError("tor's PROTOCOLINFO reply has no AUTH line".into()))?;
        let arguments = arguments(auth);
        let methods = argument(&arguments, "METHODS").unwrap_or_default();

        if methods.split(',').any(|method| method == "SAFECOOKIE") {
            let cookie_file = argument(&arguments, "COOKIEFILE")
                .ok_or_else(|| ControlError("tor's PROTOCOLINFO reply has no COOKIEFILE".into()))?;
            return self
                .authenticate_safecookie(Path::new(cookie_file), client_nonce)
                .await;
        }

        if methods.split(',').any(|method| method == "NULL") {
            self.command("AUTHENTICATE").await?;
            return Ok(());
        }

        Err(ControlError(format!(
            "tor's control socket offers no supported authentication method: {methods}"
        )))
    }

    async fn authenticate_safecookie(
        &mut self,
        cookie_file: &Path,
        client_nonce: &[u8; 32],
    ) -> Result<()> {
        let cookie = tokio::fs::read(cookie_file).await.map_err(|error| {
            ControlError(format!(
                "could not read tor's control cookie {}: {error}",
                cookie_file.display()
            ))
        })?;
        if cookie.len() != 32 {
            return Err(ControlError(format!(
                "tor's control cookie {} is not 32 bytes",
                cookie_file.display()
            )));
        }

        let reply = self
            .command(&format!(
                "AUTHCHALLENGE SAFECOOKIE {}",
                hex_encode(client_nonce)
            ))
            .await?;

        let challenge = reply
            .lines
            .iter()
            .find_map(|line| line.strip_prefix("AUTHCHALLENGE "))
            .ok_or_else(|| ControlError("tor's AUTHCHALLENGE reply is malformed".into()))?;
        let arguments = arguments(challenge);
        let server_hash = argument(&arguments, "SERVERHASH").and_then(hex_decode);
        let server_nonce = argument(&arguments, "SERVERNONCE").and_then(hex_decode);
        let (Some(server_hash), Some(server_nonce)) = (server_hash, server_nonce) else {
            return Err(ControlError(
                "tor's AUTHCHALLENGE reply is malformed".into(),
            ));
        };

        let message = [cookie.as_slice(), client_nonce, &server_nonce].concat();

        safecookie_hmac(SAFECOOKIE_SERVER_TO_CONTROLLER, &message)
            .verify_slice(&server_hash)
            .map_err(|_| {
                ControlError("tor's AUTHCHALLENGE reply does not match the control cookie".into())
            })?;

        let client_hash = safecookie_hmac(SAFECOOKIE_CONTROLLER_TO_SERVER, &message)
            .finalize()
            .into_bytes();

        self.command(&format!("AUTHENTICATE {}", hex_encode(&client_hash)))
            .await?;

        Ok(())
    }

    async fn command(&mut self, command: &str) -> Result<Reply> {
        let name = command.split(' ').next().unwrap_or(command);

        self.send(command)
            .await
            .map_err(|error| match error.kind() {
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                    ControlError(format!("tor did not accept {name} in time"))
                }
                _ => ControlError(format!("could not send {name} to tor: {error}")),
            })?;

        let reply = self
            .read_reply()
            .await
            .map_err(|error| match error.kind() {
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => {
                    ControlError(format!("tor did not answer {name} in time"))
                }
                _ => ControlError(format!("could not read tor's reply to {name}: {error}")),
            })?;

        if reply.code != 250 {
            return Err(ControlError(format!(
                "tor rejected {name}: {} {}",
                reply.code,
                reply.lines.join(" ")
            )));
        }

        Ok(reply)
    }

    async fn get_info(&mut self, key: &str) -> Result<String> {
        let reply = self.command(&format!("GETINFO {key}")).await?;

        reply
            .lines
            .iter()
            .find_map(|line| {
                line.strip_prefix(key)
                    .and_then(|line| line.strip_prefix('='))
            })
            .map(str::to_string)
            .ok_or_else(|| ControlError(format!("tor's GETINFO reply has no {key}")))
    }

    async fn read_line(&mut self) -> io::Result<String> {
        let mut line = Vec::new();
        if by_deadline(self.deadline, self.stream.read_until(b'\n', &mut line)).await? == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                "tor closed the connection",
            ));
        }

        let line = String::from_utf8_lossy(&line);
        Ok(line.trim_end_matches(['\r', '\n']).to_string())
    }

    async fn read_reply(&mut self) -> io::Result<Reply> {
        let mut lines = Vec::new();

        loop {
            let line = self.read_line().await?;
            let malformed = || {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("malformed line: {line}"),
                )
            };

            let code = line
                .get(0..3)
                .and_then(|code| code.parse::<u16>().ok())
                .ok_or_else(malformed)?;
            let text = line.get(4..).unwrap_or_default().to_string();

            match line.as_bytes().get(3) {
                Some(b' ') => {
                    lines.push(text);
                    return Ok(Reply { code, lines });
                }
                Some(b'-') => lines.push(text),
                Some(b'+') => {
                    let mut data = Vec::new();
                    loop {
                        let line = self.read_line().await?;
                        if line == "." {
                            break;
                        }
                        data.push(if let Some(rest) = line.strip_prefix('.') {
                            rest.to_string()
                        } else {
                            line
                        });
                    }
                    lines.push(format!("{text}{}", data.join("\n")));
                }
                _ => return Err(malformed()),
            }
        }
    }

    async fn send(&mut self, command: &str) -> io::Result<()> {
        let deadline = self.deadline;
        let stream = self.stream.get_mut();
        let line = format!("{command}\r\n");

        by_deadline(deadline, async {
            stream.write_all(line.as_bytes()).await?;
            stream.flush().await
        })
        .await
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct BootstrapPhase {
    pub progress: u8,
    pub summary: String,
    pub tag: String,
    pub warning: Option<String>,
}

impl BootstrapPhase {
    fn parse(value: &str) -> Result<Self> {
        let arguments = arguments(value);

        let progress = argument(&arguments, "PROGRESS").and_then(|progress| progress.parse().ok());
        let tag = argument(&arguments, "TAG");
        let (Some(progress), Some(tag)) = (progress, tag) else {
            return Err(ControlError(format!(
                "tor's bootstrap phase is malformed: {value}"
            )));
        };

        Ok(Self {
            progress,
            summary: argument(&arguments, "SUMMARY")
                .unwrap_or_default()
                .to_string(),
            tag: tag.to_string(),
            warning: argument(&arguments, "WARNING").map(str::to_string),
        })
    }
}

impl fmt::Display for BootstrapPhase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}% ({}): {}", self.progress, self.tag, self.summary)?;

        if let Some(warning) = &self.warning {
            write!(f, ", warning: {warning}")?;
        }

        Ok(())
    }
}

#[derive(Debug)]
pub struct ControlError(String);

impl fmt::Display for ControlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for ControlError {}

impl From<String> for ControlError {
    fn from(value: String) -> Self {
        Self(value)
    }
}

type Result<T, E = ControlError> = std::result::Result<T, E>;

struct Reply {
    code: u16,
    lines: Vec<String>,
}

fn argument<'a>(arguments: &'a [(String, String)], key: &str) -> Option<&'a str> {
    arguments
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, value)| value.as_str())
}

/// Parses the `KEY=VALUE` arguments of a reply line, unquoting `QuotedString` values and
/// skipping words without a value.
fn arguments(text: &str) -> Vec<(String, String)> {
    let mut arguments = Vec::new();
    let mut chars = text.chars().peekable();

    loop {
        while chars.next_if_eq(&' ').is_some() {}
        if chars.peek().is_none() {
            return arguments;
        }

        let mut key = String::new();
        while let Some(c) = chars.next_if(|c| *c != ' ' && *c != '=') {
            key.push(c);
        }

        if chars.next_if_eq(&'=').is_none() {
            continue;
        }

        let mut value = String::new();
        if chars.next_if_eq(&'"').is_some() {
            while let Some(c) = chars.next() {
                match c {
                    '"' => break,
                    '\\' => value.extend(chars.next()),
                    c => value.push(c),
                }
            }
        } else {
            while let Some(c) = chars.next_if(|c| *c != ' ') {
                value.push(c);
            }
        }

        arguments.push((key, value));
    }
}

/// Runs `operation`, failing with `TimedOut` if `deadline` has passed or passes first.
async fn by_deadline<T>(
    deadline: Instant,
    operation: impl Future<Output = io::Result<T>>,
) -> io::Result<T> {
    let timed_out = || io::Error::new(io::ErrorKind::TimedOut, "the deadline passed");

    if Instant::now() >= deadline {
        return Err(timed_out());
    }

    tokio::time::timeout_at(deadline, operation)
        .await
        .unwrap_or_else(|_| Err(timed_out()))
}

fn hex_decode(value: &str) -> Option<Vec<u8>> {
    if !value.len().is_multiple_of(2) {
        return None;
    }

    (0..value.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(value.get(i..i + 2)?, 16).ok())
        .collect()
}

fn hex_encode(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut output, byte| {
        write!(output, "{byte:02X}").expect("writing to a String is infallible");
        output
    })
}

fn safecookie_hmac(key: &[u8], message: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("HMAC accepts keys of any length");
    mac.update(message);
    mac
}

#[cfg(test)]
mod tests {
    use std::{
        io::{self, Cursor},
        pin::Pin,
        task::{Context, Poll},
        time::Duration,
    };

    use tokio::{
        io::{AsyncBufReadExt as _, AsyncRead, AsyncWrite, AsyncWriteExt as _, BufReader, ReadBuf},
        net::{TcpListener, TcpStream},
        time::Instant,
    };

    use super::{BootstrapPhase, Control, DEADLINE, arguments};

    struct Stream {
        input: Cursor<Vec<u8>>,
        output: Vec<u8>,
    }

    impl AsyncRead for Stream {
        fn poll_read(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Pin::new(&mut self.input).poll_read(cx, buf)
        }
    }

    impl AsyncWrite for Stream {
        fn poll_write(
            mut self: Pin<&mut Self>,
            cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Pin::new(&mut self.output).poll_write(cx, buf)
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn control(replies: &str) -> Control<Stream> {
        Control::new(
            Stream {
                input: Cursor::new(replies.as_bytes().to_vec()),
                output: Vec::new(),
            },
            later(),
        )
    }

    fn later() -> Instant {
        Instant::now() + Duration::from_secs(60)
    }

    struct Unanswered;

    impl AsyncRead for Unanswered {
        fn poll_read(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            _buf: &mut ReadBuf<'_>,
        ) -> Poll<io::Result<()>> {
            Poll::Pending
        }
    }

    impl AsyncWrite for Unanswered {
        fn poll_write(
            self: Pin<&mut Self>,
            _cx: &mut Context<'_>,
            buf: &[u8],
        ) -> Poll<io::Result<usize>> {
            Poll::Ready(Ok(buf.len()))
        }

        fn poll_flush(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }

        fn poll_shutdown(self: Pin<&mut Self>, _cx: &mut Context<'_>) -> Poll<io::Result<()>> {
            Poll::Ready(Ok(()))
        }
    }

    fn sent(control: &Control<Stream>) -> String {
        String::from_utf8(control.stream.get_ref().output.clone()).unwrap()
    }

    #[test]
    fn arguments_quoted_value_returns_unescaped() {
        // Arrange
        let text = r#"NOTICE BOOTSTRAP PROGRESS=5 TAG=a_tag SUMMARY="a \"quoted\" \\ value""#;

        // Act
        let actual = arguments(text);

        // Assert
        assert_eq!(
            vec![
                ("PROGRESS".to_string(), "5".to_string()),
                ("TAG".to_string(), "a_tag".to_string()),
                ("SUMMARY".to_string(), r#"a "quoted" \ value"#.to_string()),
            ],
            actual
        );
    }

    #[tokio::test]
    async fn authenticate_null_returns_ok() {
        // Arrange
        let mut control = control(concat!(
            "250-PROTOCOLINFO 1\r\n",
            "250-AUTH METHODS=NULL\r\n",
            "250-VERSION Tor=\"0.0.0\"\r\n",
            "250 OK\r\n",
            "250 OK\r\n",
        ));

        // Act
        let actual = control.authenticate_with(&[0xBB; 32]).await;

        // Assert
        assert!(actual.is_ok());
        assert_eq!("PROTOCOLINFO 1\r\nAUTHENTICATE\r\n", sent(&control));
    }

    #[tokio::test]
    async fn authenticate_safecookie_returns_ok() {
        // Arrange
        let cookie_file = std::env::temp_dir().join(format!(
            "tor-operator-authenticate-safecookie-returns-ok-{}",
            std::process::id()
        ));
        std::fs::write(&cookie_file, [0xAA; 32]).unwrap();
        let cookie_file_quoted = cookie_file.display().to_string().replace('\\', "\\\\");
        let mut control = control(&format!(
            concat!(
                "250-PROTOCOLINFO 1\r\n",
                "250-AUTH METHODS=COOKIE,SAFECOOKIE COOKIEFILE=\"{}\"\r\n",
                "250-VERSION Tor=\"0.0.0\"\r\n",
                "250 OK\r\n",
                "250 AUTHCHALLENGE SERVERHASH={} SERVERNONCE={}\r\n",
                "250 OK\r\n",
            ),
            cookie_file_quoted,
            "295C346A793C7C310BC035DCEADBF2F149AF77DAB068641933BEDCD4D9A9CDED",
            "CC".repeat(32),
        ));

        // Act
        let actual = control.authenticate_with(&[0xBB; 32]).await;

        // Assert
        std::fs::remove_file(&cookie_file).unwrap();
        assert!(actual.is_ok(), "{:?}", actual.err());
        assert_eq!(
            format!(
                "PROTOCOLINFO 1\r\nAUTHCHALLENGE SAFECOOKIE {}\r\nAUTHENTICATE {}\r\n",
                "BB".repeat(32),
                "44DE04FF88837550D2ED687DDC52CFB9286A299F48DD02C93E3CB39C45CE8E80",
            ),
            sent(&control)
        );
    }

    #[tokio::test]
    async fn authenticate_safecookie_short_cookie_returns_error() {
        // Arrange
        let cookie_file = std::env::temp_dir().join(format!(
            "tor-operator-authenticate-safecookie-short-cookie-{}",
            std::process::id()
        ));
        std::fs::write(&cookie_file, [0xAA; 31]).unwrap();
        let mut control = control(&format!(
            concat!(
                "250-PROTOCOLINFO 1\r\n",
                "250-AUTH METHODS=COOKIE,SAFECOOKIE COOKIEFILE=\"{}\"\r\n",
                "250 OK\r\n",
            ),
            cookie_file.display().to_string().replace('\\', "\\\\"),
        ));

        // Act
        let actual = control.authenticate_with(&[0xBB; 32]).await;

        // Assert
        std::fs::remove_file(&cookie_file).unwrap();
        let error = actual.unwrap_err().to_string();
        assert!(error.contains("is not 32 bytes"), "{error}");
    }

    #[tokio::test]
    async fn authenticate_safecookie_wrong_server_hash_returns_error() {
        // Arrange
        let cookie_file = std::env::temp_dir().join(format!(
            "tor-operator-authenticate-safecookie-wrong-server-hash-returns-error-{}",
            std::process::id()
        ));
        std::fs::write(&cookie_file, [0xAA; 32]).unwrap();
        let cookie_file_quoted = cookie_file.display().to_string().replace('\\', "\\\\");
        let mut control = control(&format!(
            concat!(
                "250-PROTOCOLINFO 1\r\n",
                "250-AUTH METHODS=SAFECOOKIE COOKIEFILE=\"{}\"\r\n",
                "250 OK\r\n",
                "250 AUTHCHALLENGE SERVERHASH={} SERVERNONCE={}\r\n",
            ),
            cookie_file_quoted,
            "DD".repeat(32),
            "CC".repeat(32),
        ));

        // Act
        let actual = control.authenticate_with(&[0xBB; 32]).await;

        // Assert
        std::fs::remove_file(&cookie_file).unwrap();
        assert_eq!(
            "tor's AUTHCHALLENGE reply does not match the control cookie",
            actual.unwrap_err().to_string()
        );
        assert!(!sent(&control).contains("AUTHENTICATE"));
    }

    #[tokio::test]
    async fn authenticate_unsupported_method_returns_error() {
        // Arrange
        let mut control = control(concat!(
            "250-PROTOCOLINFO 1\r\n",
            "250-AUTH METHODS=HASHEDPASSWORD\r\n",
            "250 OK\r\n",
        ));

        // Act
        let actual = control.authenticate_with(&[0xBB; 32]).await;

        // Assert
        assert_eq!(
            "tor's control socket offers no supported authentication method: HASHEDPASSWORD",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn bootstrap_phase_bootstrapping_with_warning_returns_phase() {
        // Arrange
        let mut control = control(concat!(
            "250-status/bootstrap-phase=WARN BOOTSTRAP PROGRESS=5 TAG=a_tag SUMMARY=\"A summary\" WARNING=\"A warning\" REASON=A_REASON COUNT=1 RECOMMENDATION=ignore\r\n",
            "250 OK\r\n",
        ));

        // Act
        let actual = control.bootstrap_phase().await.unwrap();

        // Assert
        assert_eq!(
            BootstrapPhase {
                progress: 5,
                summary: "A summary".to_string(),
                tag: "a_tag".to_string(),
                warning: Some("A warning".to_string()),
            },
            actual
        );
        assert_eq!(
            "5% (a_tag): A summary, warning: A warning",
            actual.to_string()
        );
        assert_eq!("GETINFO status/bootstrap-phase\r\n", sent(&control));
    }

    #[tokio::test]
    async fn bootstrap_phase_malformed_returns_error() {
        // Arrange
        let mut control = control(concat!(
            "250-status/bootstrap-phase=NOTICE BOOTSTRAP TAG=a_tag\r\n",
            "250 OK\r\n",
        ));

        // Act
        let actual = control.bootstrap_phase().await;

        // Assert
        assert_eq!(
            "tor's bootstrap phase is malformed: NOTICE BOOTSTRAP TAG=a_tag",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn connect_tcp_unreachable_returns_error() {
        // Arrange
        let address = TcpListener::bind("127.0.0.1:0")
            .await
            .unwrap()
            .local_addr()
            .unwrap()
            .to_string();

        // Act
        let actual = Control::connect_tcp(&address).await;

        // Assert
        assert!(actual.err().unwrap().to_string().starts_with(&format!(
            "could not connect to tor's control port {address}: "
        )));
    }

    #[tokio::test]
    async fn connect_tcp_version_returns_version() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        let server = tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            let mut request = String::new();
            stream.read_line(&mut request).await.unwrap();
            stream
                .write_all(b"250-version=a version\r\n250 OK\r\n")
                .await
                .unwrap();
            request
        });

        // Act
        let actual = Control::connect_tcp(&address)
            .await
            .unwrap()
            .version()
            .await
            .unwrap();

        // Assert
        assert_eq!("a version", actual);
        assert_eq!("GETINFO version\r\n", server.await.unwrap());
    }

    #[tokio::test]
    async fn enough_dir_info_zero_returns_false() {
        // Arrange
        let mut control = control("250-status/enough-dir-info=0\r\n250 OK\r\n");

        // Act
        let actual = control.enough_dir_info().await.unwrap();

        // Assert
        assert!(!actual);
    }

    #[tokio::test]
    async fn version_connection_closed_returns_error() {
        // Arrange
        let mut control = control("");

        // Act
        let actual = control.version().await;

        // Assert
        assert_eq!(
            "could not read tor's reply to GETINFO: tor closed the connection",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn version_data_reply_returns_value() {
        // Arrange
        let mut control = control("250+version=\r\na version\r\n..dot-stuffed\r\n.\r\n250 OK\r\n");

        // Act
        let actual = control.version().await.unwrap();

        // Assert
        assert_eq!("a version\n.dot-stuffed", actual);
    }

    #[tokio::test]
    async fn version_deadline_passed_returns_error() {
        // Arrange
        let mut control = Control::new(
            Stream {
                input: Cursor::new(b"250-version=a version\r\n250 OK\r\n".to_vec()),
                output: Vec::new(),
            },
            Instant::now(),
        );

        // Act
        let actual = control.version().await;

        // Assert
        assert_eq!(
            "tor did not accept GETINFO in time",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn version_rejected_returns_error() {
        // Arrange
        let mut control = control("552 Unrecognized key \"version\"\r\n");

        // Act
        let actual = control.version().await;

        // Assert
        assert_eq!(
            "tor rejected GETINFO: 552 Unrecognized key \"version\"",
            actual.unwrap_err().to_string()
        );
    }

    #[tokio::test]
    async fn version_tcp_unanswered_returns_error_at_deadline() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let stream = TcpStream::connect(listener.local_addr().unwrap())
            .await
            .unwrap();
        let _server = listener.accept().await.unwrap();
        let start = Instant::now();
        let mut control = Control::new(stream, start + Duration::from_millis(200));

        // Act
        let actual = control.version().await;

        // Assert
        assert_eq!(
            "tor did not answer GETINFO in time",
            actual.unwrap_err().to_string()
        );
        let elapsed = start.elapsed();
        assert!(elapsed >= Duration::from_millis(200), "{elapsed:?}");
        assert!(elapsed < DEADLINE, "{elapsed:?}");
    }

    #[tokio::test]
    async fn version_unanswered_returns_error() {
        // Arrange
        let mut control = Control::new(Unanswered, Instant::now() + Duration::from_millis(50));

        // Act
        let actual = control.version().await;

        // Assert
        assert_eq!(
            "tor did not answer GETINFO in time",
            actual.unwrap_err().to_string()
        );
    }
}
