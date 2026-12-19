use crate::kubernetes::Annotation;

use super::Hostname;

/// The `ob_config` file, which tells tor which Onion Balance address it serves.
pub struct OBConfig(String);

impl OBConfig {
    #[must_use]
    pub fn new(master_onion_address: &Hostname) -> Self {
        Self(format!("MasterOnionAddress {master_onion_address}"))
    }
}

impl Annotation for OBConfig {
    const NAME: &'static str = "ob-config";
}

impl std::fmt::Display for OBConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}
