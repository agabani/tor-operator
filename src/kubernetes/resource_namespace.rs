#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceNamespace(String);

impl ResourceNamespace {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl From<String> for ResourceNamespace {
    fn from(value: String) -> Self {
        ResourceNamespace(value)
    }
}
