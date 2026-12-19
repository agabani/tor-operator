/// The namespace of a Kubernetes resource, borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceNamespace<'a>(&'a str);

impl<'a> ResourceNamespace<'a> {
    #[must_use]
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl<'a> From<&'a String> for ResourceNamespace<'a> {
    fn from(value: &'a String) -> Self {
        Self(value)
    }
}
