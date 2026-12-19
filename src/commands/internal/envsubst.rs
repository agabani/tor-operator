/// Replaces `$NAME` and `${NAME}` with the value `lookup` gives, or nothing,
/// as GNU `envsubst` does: one pass, and any other text, such as `$1`,
/// `${NAME:-default}` or an unclosed `${NAME`, is kept as it is.
pub(crate) fn envsubst(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(index) = rest.find('$') {
        output.push_str(&rest[..index]);
        let after = &rest[index + 1..];

        let (name, consumed) = if let Some(braced) = after.strip_prefix('{') {
            let name = name_prefix(braced);
            if name.is_empty() || !braced[name.len()..].starts_with('}') {
                ("", 0)
            } else {
                (name, name.len() + 2)
            }
        } else {
            let name = name_prefix(after);
            (name, name.len())
        };

        if name.is_empty() {
            output.push('$');
            rest = after;
            continue;
        }

        output.push_str(&lookup(name).unwrap_or_default());
        rest = &after[consumed..];
    }

    output.push_str(rest);
    output
}

/// The longest prefix of `value` that is a variable name: an ASCII letter or
/// `_`, then ASCII letters, digits or `_`.
fn name_prefix(value: &str) -> &str {
    if !value.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') {
        return "";
    }
    let end = value
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
        .unwrap_or(value.len());
    &value[..end]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lookup(name: &str) -> Option<String> {
        match name {
            "EMPTY" => Some(String::new()),
            "NESTED" => Some("$SET".to_string()),
            "SET" => Some("v".to_string()),
            _ => None,
        }
    }

    /// Each input, and what GNU `envsubst` printed for it in the tor image.
    #[test]
    fn envsubst_gnu_cases_returns_gnu_output() {
        // Arrange
        let cases = [
            ("a$SET b", "av b"),
            ("${SET}", "v"),
            ("$UNSET|", "|"),
            ("${UNSET}|", "|"),
            ("$$SET", "$v"),
            ("${SET", "${SET"),
            ("${SET:-d}", "${SET:-d}"),
            ("$1x", "$1x"),
            ("$_SET", ""),
            ("$SET_x", ""),
            ("${ SET}", "${ SET}"),
            ("$", "$"),
            ("x$", "x$"),
            ("\\$SET", "\\v"),
            ("${}", "${}"),
            ("$9", "$9"),
            ("${EMPTY}e", "e"),
            ("$SETv$SET", "v"),
            ("é${SET}é", "évé"),
            ("${NESTED}", "$SET"),
        ];

        // Act
        let actual = cases.map(|(input, _)| envsubst(input, lookup));

        // Assert
        assert_eq!(actual, cases.map(|(_, expected)| expected.to_string()));
    }

    #[test]
    fn envsubst_torrc_returns_substituted() {
        // Arrange
        let input = "DataDirectory ${SET}/home/.tor\nSocksPort 0\n";

        // Act
        let actual = envsubst(input, lookup);

        // Assert
        assert_eq!(actual, "DataDirectory v/home/.tor\nSocksPort 0\n");
    }
}
