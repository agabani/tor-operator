use crate::kubernetes::{Annotation, TorrcTemplateEngine};

const TORRC_TEMPLATE_PLACEHOLDER: &str = "%{generated}";
const TORRC_TEMPLATE_RESERVED_PREFIX: &str = "%{";

pub struct Torrc(String);

impl Torrc {
    #[must_use]
    pub fn builder() -> TorrcBuilder {
        TorrcBuilder(Vec::new())
    }
}

impl Annotation<'_> for Torrc {
    const NAME: &'static str = "torrc";
}

impl<'a> From<&'a Torrc> for std::borrow::Cow<'a, str> {
    fn from(value: &'a Torrc) -> Self {
        std::borrow::Cow::Borrowed(&value.0)
    }
}

impl std::fmt::Display for Torrc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[allow(clippy::module_name_repetitions)]
pub struct TorrcBuilder(Vec<TorrcLine>);

impl TorrcBuilder {
    /// # Errors
    ///
    /// Returns an error if the template does not follow the rules of the engine.
    pub fn render(
        &self,
        engine: TorrcTemplateEngine,
        template: Option<&str>,
    ) -> Result<Torrc, TorrcTemplateError> {
        let generated = self
            .0
            .iter()
            .filter(|line| {
                let Some(option) = line.unless_template_sets else {
                    return true;
                };
                // tor ignores the case of option names and a `+` or `/` prefix.
                !template.is_some_and(|template| {
                    template.lines().any(|template_line| {
                        template_line
                            .trim_start()
                            .trim_start_matches(['+', '/'])
                            .split_whitespace()
                            .next()
                            .is_some_and(|key| key.eq_ignore_ascii_case(option))
                    })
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

    /// `/run/tor/control/socket`
    #[must_use]
    pub fn control_socket(mut self, path: &str) -> Self {
        self.0.push(format!("ControlSocket {path}").into());
        self
    }

    #[must_use]
    pub fn cookie_authentication(mut self, enabled: bool) -> Self {
        self.0
            .push(format!("CookieAuthentication {}", i32::from(enabled)).into());
        self
    }

    /// `/run/tor/control/cookie`
    #[must_use]
    pub fn cookie_auth_file(mut self, path: &str) -> Self {
        self.0.push(format!("CookieAuthFile {path}").into());
        self
    }

    /// `~/.tor`
    #[must_use]
    pub fn data_dir(mut self, dir: &str) -> Self {
        self.0.push(format!("DataDirectory {dir}").into());
        self
    }

    /// `SocksPort`, unless the template sets `SocksPort`: tor does not start with both
    /// `SocksPort 0` and another `SocksPort`.
    #[must_use]
    pub fn default_socks_port(mut self, addr: &str) -> Self {
        self.0.push(TorrcLine {
            text: format!("SocksPort {addr}"),
            unless_template_sets: Some("SocksPort"),
        });
        self
    }

    /// `/var/lib/tor/hidden_service`
    #[must_use]
    pub fn hidden_service_dir(mut self, dir: &str) -> Self {
        self.0.push(format!("HiddenServiceDir {dir}").into());
        self
    }

    #[must_use]
    pub fn hidden_service_onion_balance_instance(mut self, enabled: bool) -> Self {
        self.0
            .push(format!("HiddenServiceOnionbalanceInstance {}", i32::from(enabled)).into());
        self
    }

    #[must_use]
    pub fn hidden_service_port(mut self, virtport: i32, target: &str) -> Self {
        self.0
            .push(format!("HiddenServicePort {virtport} {target}").into());
        self
    }

    /// 1080
    /// 0.0.0.0:1080
    #[must_use]
    pub fn http_tunnel_port(mut self, addr: &str) -> Self {
        self.0.push(format!("HTTPTunnelPort {addr}").into());
        self
    }

    /// 9050
    /// 0.0.0.0:9050
    #[must_use]
    pub fn socks_port(mut self, addr: &str) -> Self {
        self.0.push(format!("SocksPort {addr}").into());
        self
    }
}

#[allow(clippy::module_name_repetitions)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TorrcTemplateError {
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
    text: String,
    unless_template_sets: Option<&'static str>,
}

impl From<String> for TorrcLine {
    fn from(text: String) -> Self {
        TorrcLine {
            text,
            unless_template_sets: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Torrc, TorrcTemplateEngine, TorrcTemplateError};

    fn render(
        engine: TorrcTemplateEngine,
        template: Option<&str>,
    ) -> Result<String, TorrcTemplateError> {
        Torrc::builder()
            .data_dir("/data")
            .socks_port("9050")
            .render(engine, template)
            .map(|torrc| torrc.to_string())
    }

    #[test]
    fn prepend_without_template() {
        assert_eq!(
            Ok("DataDirectory /data\nSocksPort 9050".to_string()),
            render(TorrcTemplateEngine::Prepend, None)
        );
    }

    #[test]
    fn prepend_with_template() {
        assert_eq!(
            Ok("A 1\nB 2\nDataDirectory /data\nSocksPort 9050".to_string()),
            render(TorrcTemplateEngine::Prepend, Some("A 1\nB 2"))
        );
    }

    #[test]
    fn prepend_with_template_trailing_newline() {
        assert_eq!(
            Ok("A 1\n\nDataDirectory /data\nSocksPort 9050".to_string()),
            render(TorrcTemplateEngine::Prepend, Some("A 1\n"))
        );
    }

    #[test]
    fn prepend_ignores_placeholder() {
        assert_eq!(
            Ok("%{generated}\n%{hiddenService}\nDataDirectory /data\nSocksPort 9050".to_string()),
            render(
                TorrcTemplateEngine::Prepend,
                Some("%{generated}\n%{hiddenService}")
            )
        );
    }

    #[test]
    fn placeholder() {
        assert_eq!(
            Ok("A 1\nDataDirectory /data\nSocksPort 9050\nB ${VAR}".to_string()),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("A 1\n%{generated}\nB ${VAR}")
            )
        );
    }

    #[test]
    fn placeholder_only() {
        assert_eq!(
            Ok("DataDirectory /data\nSocksPort 9050".to_string()),
            render(TorrcTemplateEngine::Placeholder, Some("%{generated}"))
        );
    }

    #[test]
    fn placeholder_trailing_newline() {
        assert_eq!(
            Ok("A 1\nDataDirectory /data\nSocksPort 9050\nB 2\n".to_string()),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("A 1\n%{generated}\nB 2\n")
            )
        );
        assert_eq!(
            Ok("A 1\nDataDirectory /data\nSocksPort 9050\n".to_string()),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("A 1\n%{generated}\n")
            )
        );
    }

    #[test]
    fn placeholder_indented() {
        assert_eq!(
            Ok("  A 1\nDataDirectory /data\nSocksPort 9050\n  B 2".to_string()),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("  A 1\n \t %{generated}  \n  B 2")
            )
        );
    }

    #[test]
    fn placeholder_template_not_found() {
        let error = render(TorrcTemplateEngine::Placeholder, None).unwrap_err();
        assert_eq!(
            TorrcTemplateError::TemplateNotFound(TorrcTemplateEngine::Placeholder),
            error
        );
        assert_eq!(
            "templateEngine Placeholder requires a template",
            error.to_string()
        );
    }

    #[test]
    fn placeholder_not_found() {
        let error = render(TorrcTemplateEngine::Placeholder, Some("A 1\nB 2\n")).unwrap_err();
        assert_eq!(TorrcTemplateError::PlaceholderNotFound, error);
        assert_eq!(
            "template has no line consisting only of %{generated}",
            error.to_string()
        );

        assert_eq!(
            Err(TorrcTemplateError::PlaceholderNotFound),
            render(TorrcTemplateEngine::Placeholder, Some(""))
        );
        assert_eq!(
            Err(TorrcTemplateError::PlaceholderNotFound),
            render(TorrcTemplateEngine::Placeholder, Some("A %{generated}"))
        );
    }

    #[test]
    fn placeholder_duplicated() {
        let error = render(
            TorrcTemplateEngine::Placeholder,
            Some("%{generated}\nA 1\n  %{generated}\n"),
        )
        .unwrap_err();
        assert_eq!(TorrcTemplateError::PlaceholderDuplicated(2), error);
        assert_eq!(
            "template has 2 lines consisting only of %{generated}, expected exactly 1",
            error.to_string()
        );
    }

    #[test]
    fn placeholder_unknown() {
        for (template, line) in [
            ("%{hiddenService}", "%{hiddenService}"),
            ("%{ generated }", "%{ generated }"),
            ("%{}", "%{}"),
            ("%{generated} # comment", "%{generated} # comment"),
            ("%{generated", "%{generated"),
            ("  %{generated}x  ", "%{generated}x"),
        ] {
            let template = format!("A 1\n%{{generated}}\n{template}\nB 2\n");
            assert_eq!(
                Err(TorrcTemplateError::PlaceholderUnknown(line.to_string())),
                render(TorrcTemplateEngine::Placeholder, Some(&template)),
                "{template:?}"
            );
        }
    }

    #[test]
    fn placeholder_unknown_message() {
        let error = render(TorrcTemplateEngine::Placeholder, Some("%{hiddenService}")).unwrap_err();
        assert_eq!(
            r#"template line "%{hiddenService}" is not supported: lines starting with %{ are reserved and only %{generated} is supported"#,
            error.to_string()
        );
    }

    #[test]
    fn placeholder_unknown_reported_first() {
        // Before "no marker line".
        assert_eq!(
            Err(TorrcTemplateError::PlaceholderUnknown("%{a}".into())),
            render(TorrcTemplateEngine::Placeholder, Some("A 1\n%{a}\n%{b}"))
        );
        // Before "more than one marker line", even when it comes last.
        assert_eq!(
            Err(TorrcTemplateError::PlaceholderUnknown("%{b}".into())),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("%{generated}\n%{generated}\n%{b}")
            )
        );
    }

    #[test]
    fn placeholder_marker_text_not_at_line_start_is_literal() {
        assert_eq!(
            Ok("# see %{generated}\nDataDirectory /data\nSocksPort 9050\nA %{x}".to_string()),
            render(
                TorrcTemplateEngine::Placeholder,
                Some("# see %{generated}\n%{generated}\nA %{x}")
            )
        );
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
    fn default_socks_port_template_prefixed_returns_omitted() {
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
}
