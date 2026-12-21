/// Replaces `${NAME}` with the value `lookup` gives, or nothing, in one pass. Any other text is
/// kept as it is, such as `$NAME`, which tor uses for relay fingerprints, `${NAME:-default}` or an
/// unclosed `${NAME`.
pub(crate) fn envsubst(input: &str, lookup: impl Fn(&str) -> Option<String>) -> String {
    let mut output = String::with_capacity(input.len());
    let mut rest = input;

    while let Some(index) = rest.find("${") {
        output.push_str(&rest[..index]);
        let after = &rest[index + 2..];
        let name = name_prefix(after);

        if name.is_empty() || !after[name.len()..].starts_with('}') {
            output.push_str("${");
            rest = after;
            continue;
        }

        output.push_str(&lookup(name).unwrap_or_default());
        rest = &after[name.len() + 1..];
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
            "NESTED" => Some("${SET}".to_string()),
            "SET" => Some("v".to_string()),
            _ => None,
        }
    }

    #[test]
    fn envsubst_cases_returns_expected_output() {
        // Arrange
        let cases = [
            ("a${SET} b", "av b"),
            ("${UNSET}|", "|"),
            ("${EMPTY}e", "e"),
            ("$${SET}", "$v"),
            ("é${SET}é", "évé"),
            ("${NESTED}", "${SET}"),
            ("$SET", "$SET"),
            ("ExcludeNodes $A1B2,$DEAD", "ExcludeNodes $A1B2,$DEAD"),
            ("${SET", "${SET"),
            ("${SET:-d}", "${SET:-d}"),
            ("${ SET}", "${ SET}"),
            ("${}", "${}"),
            ("${1}", "${1}"),
            ("$", "$"),
            ("x${", "x${"),
        ];

        // Act
        let actual = cases.map(|(input, _)| envsubst(input, lookup));

        // Assert
        assert_eq!(actual, cases.map(|(_, expected)| expected.to_string()));
    }
}
