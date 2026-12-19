use std::fmt::{Display, Formatter, Result};

/// The UID of a Kubernetes resource, borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceUid<'a>(&'a str);

impl<'a> ResourceUid<'a> {
    #[must_use]
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl Display for ResourceUid<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(self.0)
    }
}

impl<'a> From<&'a String> for ResourceUid<'a> {
    fn from(value: &'a String) -> Self {
        Self(value)
    }
}

impl From<ResourceUid<'_>> for String {
    fn from(value: ResourceUid<'_>) -> Self {
        value.0.to_string()
    }
}
