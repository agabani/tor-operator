//! Attributes that metrics, spans and logs share, so that one filter finds all three.

pub(crate) const ERROR_TYPE: &str = "error.type";
pub(crate) const OBJECT_KIND: &str = "tor_operator.object.kind";
pub(crate) const OBJECT_NAME: &str = "tor_operator.object.name";
pub(crate) const RESOURCE_KIND: &str = "tor_operator.resource.kind";
pub(crate) const RESOURCE_NAME: &str = "tor_operator.resource.name";
pub(crate) const RESOURCE_NAMESPACE: &str = "tor_operator.resource.namespace";
