use std::collections::BTreeMap;

#[derive(Debug, Default, Clone)]
pub struct Labels(BTreeMap<String, String>);

impl Labels {
    /// These labels, plus the entries of `extra` whose keys they don't have.
    #[must_use]
    pub fn merged_with(
        &self,
        extra: Option<&BTreeMap<String, String>>,
    ) -> BTreeMap<String, String> {
        let mut merged = extra.cloned().unwrap_or_default();
        merged.extend(self.0.clone());
        merged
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
