use std::{
    borrow::Borrow,
    fmt::{Display, Formatter, Result},
    ops::Deref,
};

/// The name of a Kubernetes resource, borrowed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceName<'a>(&'a str);

impl<'a> ResourceName<'a> {
    #[must_use]
    pub fn new(value: &'a str) -> Self {
        Self(value)
    }

    #[must_use]
    pub fn as_str(self) -> &'a str {
        self.0
    }
}

impl AsRef<str> for ResourceName<'_> {
    fn as_ref(&self) -> &str {
        self.0
    }
}

impl Deref for ResourceName<'_> {
    type Target = str;

    fn deref(&self) -> &Self::Target {
        self.0
    }
}

impl Display for ResourceName<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(self.0)
    }
}

impl<'a> From<&'a str> for ResourceName<'a> {
    fn from(value: &'a str) -> Self {
        Self(value)
    }
}

impl<'a> From<&'a String> for ResourceName<'a> {
    fn from(value: &'a String) -> Self {
        Self(value)
    }
}

impl From<ResourceName<'_>> for String {
    fn from(value: ResourceName<'_>) -> Self {
        value.0.to_string()
    }
}

/// The name of a Kubernetes resource, owned.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ResourceNameBuf(String);

impl ResourceNameBuf {
    #[must_use]
    pub fn as_name(&self) -> ResourceName<'_> {
        ResourceName(&self.0)
    }
}

impl Borrow<str> for ResourceNameBuf {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl Display for ResourceNameBuf {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(&self.0)
    }
}

impl From<ResourceName<'_>> for ResourceNameBuf {
    fn from(value: ResourceName<'_>) -> Self {
        Self(value.0.to_string())
    }
}

impl From<String> for ResourceNameBuf {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl From<ResourceNameBuf> for String {
    fn from(value: ResourceNameBuf) -> Self {
        value.0
    }
}
