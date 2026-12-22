use std::{
    borrow::Borrow,
    fmt::{Display, Formatter, Result},
};

use kube::core::Rule;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// The longest name of most kinds, a DNS subdomain.
pub(crate) const NAME_MAX_LENGTH: u32 = 253;

/// The longest name of a custom resource, which goes in its `app.kubernetes.io/instance` label.
pub(crate) const RESOURCE_NAME_MAX_LENGTH: u32 = 63;

/// The rule that a custom resource's name is at most `max_length`, checked only on creation. A name
/// can't change, and the API server would otherwise refuse every write to an object from before
/// the rule, even its status or deletion.
pub(crate) fn resource_name_rule(max_length: u32) -> Rule {
    Rule::new(format!(
        "oldSelf.hasValue() || self.metadata.name.size() <= {max_length}"
    ))
    .optional_old_self(true)
    .message(
        format!("metadata.name must be at most {max_length} characters, since it goes in labels")
            .as_str(),
    )
}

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

impl Display for ResourceName<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(self.0)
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

/// The name of a Kubernetes resource, owned. Any string deserializes, so that one stored before a
/// rule existed can still be read.
#[derive(
    JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq, Eq, PartialOrd, Ord, Hash,
)]
#[serde(transparent)]
pub struct ResourceNameBuf(
    #[schemars(
        regex(pattern = r"^[a-z0-9]([-a-z0-9]*[a-z0-9])?(\.[a-z0-9]([-a-z0-9]*[a-z0-9])?)*$"),
        length(max = NAME_MAX_LENGTH)
    )]
    String,
);

impl ResourceNameBuf {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Borrow<str> for ResourceNameBuf {
    fn borrow(&self) -> &str {
        &self.0
    }
}

impl From<ResourceName<'_>> for ResourceNameBuf {
    fn from(value: ResourceName<'_>) -> Self {
        Self(value.0.to_string())
    }
}

impl Display for ResourceNameBuf {
    fn fmt(&self, f: &mut Formatter<'_>) -> Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for ResourceNameBuf {
    fn from(value: &str) -> Self {
        Self(value.into())
    }
}

impl From<String> for ResourceNameBuf {
    fn from(value: String) -> Self {
        Self(value)
    }
}

impl<'a> From<&'a ResourceNameBuf> for ResourceName<'a> {
    fn from(value: &'a ResourceNameBuf) -> Self {
        Self(&value.0)
    }
}

impl From<ResourceNameBuf> for String {
    fn from(value: ResourceNameBuf) -> Self {
        value.0
    }
}
