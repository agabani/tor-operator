use crate::kubernetes::Annotation;

#[derive(serde::Deserialize, serde:: Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigYaml {
    pub services: Vec<ConfigYamlService>,

    #[serde(
        rename = "status-socket-location",
        skip_serializing_if = "Option::is_none"
    )]
    pub status_socket_location: Option<String>,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigYamlService {
    pub instances: Vec<ConfigYamlServiceInstance>,

    pub key: String,
}

#[derive(serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ConfigYamlServiceInstance {
    pub address: String,

    pub name: String,
}

impl Annotation for ConfigYaml {
    const NAME: &'static str = "config-yaml";
}

impl std::fmt::Display for ConfigYaml {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{}",
            serde_saphyr::to_string(self).map_err(|_| std::fmt::Error)?
        )
    }
}
