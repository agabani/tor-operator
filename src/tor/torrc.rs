use std::net::SocketAddr;

use crate::kubernetes::{IpFamily, TorrcTemplateEngine};

const TORRC_TEMPLATE_PLACEHOLDER: &str = "%{generated}";
const TORRC_TEMPLATE_RESERVED_PREFIX: &str = "%{";

pub(crate) struct Torrc(String);

impl Torrc {
    pub(crate) fn builder() -> TorrcBuilder {
        TorrcBuilder(Vec::new())
    }
}

impl std::fmt::Display for Torrc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

pub(crate) struct TorrcBuilder(Vec<TorrcLine>);

impl TorrcBuilder {
    /// # Errors
    ///
    /// Returns an error if the template does not follow the rules of the engine.
    pub(crate) fn render(
        &self,
        engine: TorrcTemplateEngine,
        template: Option<&str>,
    ) -> Result<Torrc, TorrcTemplateError> {
        let generated = self
            .0
            .iter()
            .filter(|line| {
                let Some(unless) = &line.unless else {
                    return true;
                };
                !template.is_some_and(|template| {
                    template
                        .lines()
                        .any(|template_line| unless.is_met_by(&line.text, template_line))
                })
            })
            .map(|line| line.text.as_str())
            .collect::<Vec<_>>();

        match engine {
            TorrcTemplateEngine::Prepend => Ok(Torrc(
                template
                    .into_iter()
                    .chain(generated)
                    .collect::<Vec<_>>()
                    .join("\n"),
            )),
            TorrcTemplateEngine::Placeholder => {
                let generated = generated.join("\n");

                let (count, lines) = template
                    .ok_or(TorrcTemplateError::TemplateNotFound(engine))?
                    .split('\n')
                    .try_fold((0, Vec::new()), |(count, mut lines), line| {
                        match line.trim() {
                            TORRC_TEMPLATE_PLACEHOLDER => {
                                lines.push(generated.as_str());
                                Ok((count + 1, lines))
                            }
                            line if line.starts_with(TORRC_TEMPLATE_RESERVED_PREFIX) => {
                                Err(TorrcTemplateError::PlaceholderUnknown(line.into()))
                            }
                            _ => {
                                lines.push(line);
                                Ok((count, lines))
                            }
                        }
                    })?;

                match count {
                    0 => Err(TorrcTemplateError::PlaceholderNotFound),
                    1 => Ok(Torrc(lines.join("\n"))),
                    count => Err(TorrcTemplateError::PlaceholderDuplicated(count)),
                }
            }
        }
    }

    pub(crate) fn control_socket(mut self, path: &str) -> Self {
        self.0.push(format!("ControlSocket {path}").into());
        self
    }

    pub(crate) fn cookie_authentication(mut self, enabled: bool) -> Self {
        self.0
            .push(format!("CookieAuthentication {}", i32::from(enabled)).into());
        self
    }

    pub(crate) fn cookie_auth_file(mut self, path: &str) -> Self {
        self.0.push(format!("CookieAuthFile {path}").into());
        self
    }

    pub(crate) fn data_dir(mut self, dir: &str) -> Self {
        self.0.push(format!("DataDirectory {dir}").into());
        self
    }

    /// `ClientUseIPv4 0` if the pod network has no IPv4, unless the template sets `ClientUseIPv4`:
    /// tor can't reach the Tor network otherwise.
    pub(crate) fn default_client_use_ipv4(mut self, pod_network_ip_families: &[IpFamily]) -> Self {
        if !pod_network_ip_families.contains(&IpFamily::Ipv4) {
            self.0.push(TorrcLine {
                text: "ClientUseIPv4 0".into(),
                unless: Some(Unless::TemplateSetsOption),
            });
        }
        self
    }

    /// `DormantTimeoutEnabled 0`, unless the template sets `DormantTimeoutEnabled`: a dormant tor
    /// that restarts would wait for clients to wake it, and Kubernetes for tor to be ready.
    pub(crate) fn default_dormant_timeout_disabled(mut self) -> Self {
        self.0.push(TorrcLine {
            text: "DormantTimeoutEnabled 0".into(),
            unless: Some(Unless::TemplateSetsOption),
        });
        self
    }

    /// `MetricsPort`, for the pod itself only, unless the template sets `MetricsPort`: tor opens
    /// only the first one.
    pub(crate) fn default_metrics_port(mut self, addr: &str) -> Self {
        self.0.push(TorrcLine {
            text: format!("MetricsPort {addr}\nMetricsPortPolicy accept 127.0.0.1"),
            unless: Some(Unless::TemplateSetsOption),
        });
        self
    }

    /// `SocksPort`, unless the template sets `SocksPort`: tor does not start with both
    /// `SocksPort 0` and another `SocksPort`.
    pub(crate) fn default_socks_port(mut self, addr: &str) -> Self {
        self.0.push(TorrcLine {
            text: format!("SocksPort {addr}"),
            unless: Some(Unless::TemplateSetsOption),
        });
        self
    }

    pub(crate) fn hidden_service_dir(mut self, dir: &str) -> Self {
        self.0.push(format!("HiddenServiceDir {dir}").into());
        self
    }

    pub(crate) fn hidden_service_onion_balance_instance(mut self, enabled: bool) -> Self {
        self.0
            .push(format!("HiddenServiceOnionbalanceInstance {}", i32::from(enabled)).into());
        self
    }

    pub(crate) fn hidden_service_port(mut self, virtport: i32, target: &str) -> Self {
        self.0
            .push(format!("HiddenServicePort {virtport} {target}").into());
        self
    }

    pub(crate) fn http_tunnel_port(self, addr: SocketAddr) -> Self {
        self.listener("HTTPTunnelPort", addr)
    }

    pub(crate) fn socks_port(self, addr: SocketAddr) -> Self {
        self.listener("SocksPort", addr)
    }

    /// `option` on `addr`, unless the template sets it to the same address: tor can't open one
    /// twice.
    fn listener(mut self, option: &str, addr: SocketAddr) -> Self {
        self.0.push(TorrcLine {
            text: format!("{option} {addr}"),
            unless: Some(Unless::TemplateSetsSameValue),
        });
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TorrcTemplateError {
    TemplateNotFound(TorrcTemplateEngine),
    PlaceholderNotFound,
    PlaceholderDuplicated(usize),
    PlaceholderUnknown(String),
}

impl std::error::Error for TorrcTemplateError {}

impl std::fmt::Display for TorrcTemplateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::TemplateNotFound(engine) => {
                write!(f, "templateEngine {engine:?} requires a template")
            }
            Self::PlaceholderNotFound => write!(
                f,
                "template has no line consisting only of {TORRC_TEMPLATE_PLACEHOLDER}"
            ),
            Self::PlaceholderDuplicated(count) => write!(
                f,
                "template has {count} lines consisting only of {TORRC_TEMPLATE_PLACEHOLDER}, expected exactly 1"
            ),
            Self::PlaceholderUnknown(line) => write!(
                f,
                "template line \"{line}\" is not supported: lines starting with {TORRC_TEMPLATE_RESERVED_PREFIX} are reserved and only {TORRC_TEMPLATE_PLACEHOLDER} is supported"
            ),
        }
    }
}

struct TorrcLine {
    /// A line, or lines that are left out together. The first starts with the option.
    text: String,
    unless: Option<Unless>,
}

impl From<String> for TorrcLine {
    fn from(text: String) -> Self {
        Self { text, unless: None }
    }
}

/// What in the template leaves a generated line out.
enum Unless {
    /// A line that sets the same option, to any value.
    TemplateSetsOption,
    /// A line that sets the same option to the same first value, for options that tor takes once
    /// per value.
    TemplateSetsSameValue,
}

impl Unless {
    fn is_met_by(&self, generated: &str, template_line: &str) -> bool {
        let mut generated = words(generated);
        let mut template = words(template_line);
        let (Some(option), Some(template_option)) = (generated.next(), template.next()) else {
            return false;
        };
        // tor ignores the case of option names.
        if !template_option.eq_ignore_ascii_case(option) {
            return false;
        }
        match self {
            Self::TemplateSetsOption => true,
            Self::TemplateSetsSameValue => template.next() == generated.next(),
        }
    }
}

/// The words of a torrc line, without the `+` or `/` prefix that tor ignores.
fn words(line: &str) -> std::str::SplitWhitespace<'_> {
    line.trim_start()
        .trim_start_matches(['+', '/'])
        .split_whitespace()
}

#[cfg(test)]
mod tests {
    use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

    use super::*;

    const SOCKS_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 9050);

    fn render(
        engine: TorrcTemplateEngine,
        template: Option<&str>,
    ) -> Result<String, TorrcTemplateError> {
        Torrc::builder()
            .data_dir("/data")
            .socks_port(SOCKS_ADDR)
            .render(engine, template)
            .map(|torrc| torrc.to_string())
    }

    #[test]
    fn default_client_use_ipv4_pods_have_ipv4_returns_nothing() {
        // Arrange
        let builder = Torrc::builder().default_client_use_ipv4(&[IpFamily::Ipv4, IpFamily::Ipv6]);

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, None)
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "");
    }

    #[test]
    fn default_client_use_ipv4_pods_without_ipv4_returns_no_ipv4_connections() {
        // Arrange
        let builder = Torrc::builder().default_client_use_ipv4(&[IpFamily::Ipv6]);

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, None)
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "ClientUseIPv4 0");
    }

    #[test]
    fn default_client_use_ipv4_template_sets_it_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_client_use_ipv4(&[IpFamily::Ipv6]);

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, Some("ClientUseIPv4 1"))
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "ClientUseIPv4 1");
    }

    #[test]
    fn default_dormant_timeout_disabled_template_sets_it_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_dormant_timeout_disabled();

        // Act
        let actual = builder
            .render(
                TorrcTemplateEngine::Prepend,
                Some("DormantTimeoutEnabled 1"),
            )
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "DormantTimeoutEnabled 1");
    }

    #[test]
    fn default_metrics_port_template_sets_metrics_port_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_metrics_port("127.0.0.1:1");

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, Some("MetricsPort 2"))
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "MetricsPort 2");
    }

    #[test]
    fn default_socks_port_template_comment_returns_included() {
        // Arrange
        let builder = Torrc::builder().default_socks_port("0");

        // Act
        let actual = builder
            .render(
                TorrcTemplateEngine::Prepend,
                Some("# SocksPort 1\n#SocksPort 1"),
            )
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "# SocksPort 1\n#SocksPort 1\nSocksPort 0");
    }

    #[test]
    fn default_socks_port_template_prefixed_with_plus_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_socks_port("0");

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, Some("A 1\n  +SocksPort 1"))
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "A 1\n  +SocksPort 1");
    }

    #[test]
    fn default_socks_port_template_prefixed_with_slash_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_socks_port("0");

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, Some("A 1\n  /SocksPort 1"))
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "A 1\n  /SocksPort 1");
    }

    #[test]
    fn default_socks_port_template_sets_socks_port_returns_omitted() {
        // Arrange
        let builder = Torrc::builder().default_socks_port("0").data_dir("/a");

        // Act
        let actual = (
            builder
                .render(TorrcTemplateEngine::Prepend, Some("socksport 1"))
                .unwrap()
                .to_string(),
            builder
                .render(
                    TorrcTemplateEngine::Placeholder,
                    Some("SocksPort 1\n%{generated}"),
                )
                .unwrap()
                .to_string(),
        );

        // Assert
        assert_eq!(
            actual,
            (
                "socksport 1\nDataDirectory /a".to_string(),
                "SocksPort 1\nDataDirectory /a".to_string()
            )
        );
    }

    #[test]
    fn default_socks_port_template_without_socks_port_returns_included() {
        // Arrange
        let builder = Torrc::builder().default_socks_port("0").data_dir("/a");

        // Act
        let actual = (
            builder
                .render(TorrcTemplateEngine::Prepend, None)
                .unwrap()
                .to_string(),
            builder
                .render(
                    TorrcTemplateEngine::Placeholder,
                    Some("SocksPolicy accept *\n%{generated}"),
                )
                .unwrap()
                .to_string(),
        );

        // Assert
        assert_eq!(
            actual,
            (
                "SocksPort 0\nDataDirectory /a".to_string(),
                "SocksPolicy accept *\nSocksPort 0\nDataDirectory /a".to_string()
            )
        );
    }

    #[test]
    fn render_placeholder_duplicated_returns_how_many() {
        // Act
        let actual = render(
            TorrcTemplateEngine::Placeholder,
            Some("%{generated}\nA 1\n  %{generated}\n"),
        );

        // Assert
        assert_eq!(actual, Err(TorrcTemplateError::PlaceholderDuplicated(2)));
    }

    #[test]
    fn render_placeholder_indented_returns_replaced() {
        // Act
        let actual = render(
            TorrcTemplateEngine::Placeholder,
            Some("  A 1\n \t %{generated}  \n  B 2"),
        );

        // Assert
        assert_eq!(
            actual,
            Ok("  A 1\nDataDirectory /data\nSocksPort 0.0.0.0:9050\n  B 2".into())
        );
    }

    #[test]
    fn render_placeholder_missing_returns_placeholder_not_found() {
        // Arrange
        let templates = ["A 1\nB 2\n", "", "A %{generated}"];

        // Act
        let actual =
            templates.map(|template| render(TorrcTemplateEngine::Placeholder, Some(template)));

        // Assert
        assert_eq!(
            actual,
            [
                Err(TorrcTemplateError::PlaceholderNotFound),
                Err(TorrcTemplateError::PlaceholderNotFound),
                Err(TorrcTemplateError::PlaceholderNotFound)
            ]
        );
    }

    #[test]
    fn render_placeholder_not_at_line_start_returns_it_unchanged() {
        // Act
        let actual = render(
            TorrcTemplateEngine::Placeholder,
            Some("# see %{generated}\n%{generated}\nA %{x}"),
        );

        // Assert
        assert_eq!(
            actual,
            Ok("# see %{generated}\nDataDirectory /data\nSocksPort 0.0.0.0:9050\nA %{x}".into())
        );
    }

    #[test]
    fn render_placeholder_returns_replaced() {
        // Act
        let actual = render(
            TorrcTemplateEngine::Placeholder,
            Some("A 1\n%{generated}\nB ${VAR}"),
        );

        // Assert
        assert_eq!(
            actual,
            Ok("A 1\nDataDirectory /data\nSocksPort 0.0.0.0:9050\nB ${VAR}".into())
        );
    }

    #[test]
    fn render_placeholder_several_errors_returns_the_unknown_one() {
        // Arrange
        let templates = ["A 1\n%{a}\n%{b}", "%{generated}\n%{generated}\n%{b}"];

        // Act
        let actual =
            templates.map(|template| render(TorrcTemplateEngine::Placeholder, Some(template)));

        // Assert
        assert_eq!(
            actual,
            [
                Err(TorrcTemplateError::PlaceholderUnknown("%{a}".into())),
                Err(TorrcTemplateError::PlaceholderUnknown("%{b}".into()))
            ]
        );
    }

    #[test]
    fn render_placeholder_trailing_newline_returns_it_kept() {
        // Arrange
        let templates = ["A 1\n%{generated}\nB 2\n", "A 1\n%{generated}\n"];

        // Act
        let actual =
            templates.map(|template| render(TorrcTemplateEngine::Placeholder, Some(template)));

        // Assert
        assert_eq!(
            actual,
            [
                Ok("A 1\nDataDirectory /data\nSocksPort 0.0.0.0:9050\nB 2\n".into()),
                Ok("A 1\nDataDirectory /data\nSocksPort 0.0.0.0:9050\n".into())
            ]
        );
    }

    #[test]
    fn render_placeholder_unknown_returns_the_line() {
        // Arrange
        let lines = [
            "%{hiddenService}",
            "%{ generated }",
            "%{}",
            "%{generated} # comment",
            "%{generated",
            "%{generated}x",
        ];

        // Act
        let actual = lines.map(|line| {
            render(
                TorrcTemplateEngine::Placeholder,
                Some(&format!("A 1\n%{{generated}}\n  {line}  \nB 2\n")),
            )
        });

        // Assert
        assert_eq!(
            actual,
            lines.map(|line| Err(TorrcTemplateError::PlaceholderUnknown(line.into())))
        );
    }

    #[test]
    fn render_placeholder_without_template_returns_template_not_found() {
        // Act
        let actual = render(TorrcTemplateEngine::Placeholder, None);

        // Assert
        assert_eq!(
            actual,
            Err(TorrcTemplateError::TemplateNotFound(
                TorrcTemplateEngine::Placeholder
            ))
        );
    }

    #[test]
    fn render_prepend_placeholder_returns_it_unchanged() {
        // Act
        let actual = render(
            TorrcTemplateEngine::Prepend,
            Some("%{generated}\n%{hiddenService}"),
        );

        // Assert
        assert_eq!(
            actual,
            Ok(
                "%{generated}\n%{hiddenService}\nDataDirectory /data\nSocksPort 0.0.0.0:9050"
                    .into()
            )
        );
    }

    #[test]
    fn render_prepend_template_returns_it_first() {
        // Act
        let actual = render(TorrcTemplateEngine::Prepend, Some("A 1\nB 2"));

        // Assert
        assert_eq!(
            actual,
            Ok("A 1\nB 2\nDataDirectory /data\nSocksPort 0.0.0.0:9050".into())
        );
    }

    #[test]
    fn render_prepend_trailing_newline_returns_it_kept() {
        // Act
        let actual = render(TorrcTemplateEngine::Prepend, Some("A 1\n"));

        // Assert
        assert_eq!(
            actual,
            Ok("A 1\n\nDataDirectory /data\nSocksPort 0.0.0.0:9050".into())
        );
    }

    #[test]
    fn render_prepend_without_template_returns_generated() {
        // Act
        let actual = render(TorrcTemplateEngine::Prepend, None);

        // Assert
        assert_eq!(
            actual,
            Ok("DataDirectory /data\nSocksPort 0.0.0.0:9050".into())
        );
    }

    #[test]
    fn socks_port_template_sets_another_option_to_the_address_returns_included() {
        // Arrange
        let builder = Torrc::builder().socks_port(SOCKS_ADDR);

        // Act
        let actual = builder
            .render(
                TorrcTemplateEngine::Prepend,
                Some("HTTPTunnelPort 0.0.0.0:9050"),
            )
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(
            actual,
            "HTTPTunnelPort 0.0.0.0:9050\nSocksPort 0.0.0.0:9050"
        );
    }

    #[test]
    fn socks_port_template_sets_it_to_another_address_returns_included() {
        // Arrange
        let builder = Torrc::builder().socks_port(SOCKS_ADDR);

        // Act
        let actual = builder
            .render(TorrcTemplateEngine::Prepend, Some("SocksPort [::]:9050"))
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "SocksPort [::]:9050\nSocksPort 0.0.0.0:9050");
    }

    #[test]
    fn socks_port_template_sets_it_to_the_same_address_returns_omitted() {
        // Arrange
        let builder =
            Torrc::builder().socks_port(SocketAddr::new(IpAddr::V6(Ipv6Addr::UNSPECIFIED), 9050));

        // Act
        let actual = builder
            .render(
                TorrcTemplateEngine::Prepend,
                Some("socksport [::]:9050 IsolateDestAddr"),
            )
            .unwrap()
            .to_string();

        // Assert
        assert_eq!(actual, "socksport [::]:9050 IsolateDestAddr");
    }

    #[test]
    fn torrc_template_error_to_string_returns_message() {
        // Arrange
        let errors = [
            TorrcTemplateError::PlaceholderDuplicated(2),
            TorrcTemplateError::PlaceholderNotFound,
            TorrcTemplateError::PlaceholderUnknown("%{hiddenService}".into()),
            TorrcTemplateError::TemplateNotFound(TorrcTemplateEngine::Placeholder),
        ];

        // Act
        let actual = errors.map(|error| error.to_string());

        // Assert
        assert_eq!(
            actual,
            [
                "template has 2 lines consisting only of %{generated}, expected exactly 1",
                "template has no line consisting only of %{generated}",
                r#"template line "%{hiddenService}" is not supported: lines starting with %{ are reserved and only %{generated} is supported"#,
                "templateEngine Placeholder requires a template",
            ]
        );
    }
}
