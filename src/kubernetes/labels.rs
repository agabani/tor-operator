use std::collections::BTreeMap;

#[derive(Debug, Default, Clone)]
pub struct Labels(BTreeMap<String, String>);

impl Labels {
    /// Adds the entries of `other` that this does not already have.
    #[must_use]
    pub fn append_reverse(mut self, other: Option<&BTreeMap<String, String>>) -> Self {
        for (key, value) in other.into_iter().flatten() {
            self.0.entry(key.clone()).or_insert_with(|| value.clone());
        }
        self
    }
}

impl From<BTreeMap<String, String>> for Labels {
    fn from(value: BTreeMap<String, String>) -> Self {
        Self(value)
    }
}

impl From<Labels> for BTreeMap<String, String> {
    fn from(value: Labels) -> Self {
        value.0
    }
}
