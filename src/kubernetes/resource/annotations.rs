use std::{
    collections::BTreeMap,
    fmt::{Display, Write as _},
};

use sha2::{Digest, Sha256};

use super::constants::TOR_AGABANI_CO_UK;

/// Configuration whose hash goes in an annotation, so that a change to it restarts the pods.
pub(crate) trait Annotation: Display {
    const NAME: &'static str;
}

#[derive(Default, Clone)]
pub(crate) struct Annotations(BTreeMap<String, String>);

impl Annotations {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    pub(crate) fn add<A: Annotation>(mut self, annotation: &A) -> Self {
        let key = format!("{TOR_AGABANI_CO_UK}/{}-hash", A::NAME);
        self.0.insert(key, sha_256(&annotation.to_string()));
        self
    }

    pub(crate) fn add_opt<A: Annotation>(self, annotation: Option<&A>) -> Self {
        match annotation {
            Some(annotation) => self.add(annotation),
            None => self,
        }
    }

    /// These annotations, plus the entries of `extra` whose keys they don't have.
    #[must_use]
    pub(crate) fn merged_with(
        &self,
        extra: Option<&BTreeMap<String, String>>,
    ) -> BTreeMap<String, String> {
        let mut merged = extra.cloned().unwrap_or_default();
        merged.extend(self.0.clone());
        merged
    }
}

fn sha_256(text: &str) -> String {
    let mut hash = String::from("sha256:");
    for byte in Sha256::digest(text) {
        write!(hash, "{byte:02x}").expect("writing to a String is infallible");
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tor::Hostname;

    #[test]
    fn add_opt_some_returns_the_same_as_add() {
        // Arrange
        let hostname = Hostname::new("web.onion".into());

        // Act
        let actual = Annotations::new().add_opt(Some(&hostname));

        // Assert
        assert_eq!(actual.0, Annotations::new().add(&hostname).0);
    }

    #[test]
    fn add_returns_hash_under_the_name() {
        // Arrange
        let hostname = Hostname::new("hello".into());

        // Act
        let actual = Annotations::new().add(&hostname);

        // Assert
        assert_eq!(
            actual.0,
            [(
                "tor.agabani.co.uk/hostname-hash".into(),
                "sha256:2cf24dba5fb0a30e26e83b2ac5b9e29e1b161e5c1fa7425e73043362938b9824".into(),
            )]
            .into()
        );
    }

    #[test]
    fn merged_with_same_key_returns_operators_value() {
        // Arrange
        let annotations = Annotations::new().add(&Hostname::new("web.onion".into()));
        let expected = annotations.merged_with(None);
        let extra = expected
            .keys()
            .map(|key| (key.clone(), "user".into()))
            .collect();

        // Act
        let actual = annotations.merged_with(Some(&extra));

        // Assert
        assert_eq!(actual, expected);
    }
}
