use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Tor torrc settings.
#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Torrc {
    /// The template to be prepended to the torrc file.
    pub template: Option<String>,
}

/// Onion service torrc settings.
#[allow(clippy::module_name_repetitions)]
#[derive(JsonSchema, Deserialize, Serialize, Debug, Default, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct OnionServiceTorrc {
    /// The template to be prepended to the torrc file.
    pub template: Option<String>,

    /// The template to be appended to the torrc file after the generated
    /// `HiddenServiceDir` and `HiddenServicePort` lines. Use it for options
    /// that apply to the onion service, such as `HiddenServiceMaxStreams 32`.
    pub hidden_service_template: Option<String>,
}
