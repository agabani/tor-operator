use std::{borrow::Cow, collections::BTreeMap};

use super::Annotation;

#[derive(Default, Clone)]
pub(crate) struct Annotations(BTreeMap<String, String>);

impl Annotations {
    pub(crate) fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub(crate) fn add<'a, A>(mut self, annotation: &'a A) -> Self
    where
        A: Annotation<'a>,
        &'a A: 'a + Into<Cow<'a, str>>,
    {
        let (key, value) = annotation.to_tuple();
        self.0.insert(key, value);
        self
    }

    pub(crate) fn add_opt<'a, A>(mut self, annotation: Option<&'a A>) -> Self
    where
        A: Annotation<'a>,
        &'a A: 'a + Into<Cow<'a, str>>,
    {
        if let Some((key, value)) = annotation.map(Annotation::to_tuple) {
            self.0.insert(key, value);
        }
        self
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tor::Hostname;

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
