use std::path::PathBuf;

use clap::{Args, ValueEnum};
use k8s_openapi::apiextensions_apiserver::pkg::apis::apiextensions::v1::CustomResourceDefinition;
use kube::CustomResourceExt as _;
use tokio::io::AsyncWriteExt as _;

use crate::controllers::{
    onion_balance::OnionBalance, onion_key::OnionKey, onion_service::OnionService,
    tor_ingress::TorIngress, tor_proxy::TorProxy,
};

#[derive(Args, Debug)]
pub struct CrdGenerateArgs {
    /// Format of the definitions
    #[arg(long, env, value_enum, default_value_t = CrdGenerateArgsFormat::Yaml)]
    pub format: CrdGenerateArgsFormat,

    /// Directory to write them to, one file each. Default: standard output
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

#[derive(ValueEnum, Debug, Clone)]
pub enum CrdGenerateArgsFormat {
    Helm,
    Json,
    Yaml,
}

/// Writes the CRDs to a directory, one file each, or to stdout.
///
/// # Errors
///
/// Returns an error if a CRD can't be serialized or written.
pub async fn run(
    args: &CrdGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    for (name, crd) in crds() {
        let (content, extension) = match args.format {
            CrdGenerateArgsFormat::Helm => (helmify(&serde_saphyr::to_string(&crd)?), "yaml"),
            CrdGenerateArgsFormat::Json => (serde_json::to_string_pretty(&crd)?, "json"),
            CrdGenerateArgsFormat::Yaml => (serde_saphyr::to_string(&crd)?, "yaml"),
        };

        if let Some(output) = &args.output {
            tokio::fs::write(output.join(name).with_extension(extension), content).await?;
            continue;
        }

        let document = match args.format {
            CrdGenerateArgsFormat::Json => format!("{content}\n"),
            CrdGenerateArgsFormat::Helm | CrdGenerateArgsFormat::Yaml => {
                format!("---\n{content}")
            }
        };

        let mut stdout = tokio::io::stdout();
        stdout.write_all(document.as_bytes()).await?;
        stdout.flush().await?;
    }

    Ok(())
}

fn crds() -> [(&'static str, CustomResourceDefinition); 5] {
    [
        ("onionbalance", OnionBalance::crd()),
        ("onionkey", OnionKey::crd()),
        ("onionservice", OnionService::crd()),
        ("toringress", TorIngress::crd()),
        ("torproxy", TorProxy::crd()),
    ]
}

/// Makes a CRD a template of the Helm chart, which can leave it out, label it and annotate it.
fn helmify(content: &str) -> String {
    format!(
        "{}\n{}{}\n",
        "{{- if .Values.customResourceDefinition.create -}}",
        content.replace(
            "\nspec:",
            &[
                "",
                "  labels:",
                "    {{- include \"tor-operator.labels\" . | nindent 4 }}",
                "  {{- with .Values.customResourceDefinition.annotations }}",
                "  annotations:",
                "    {{- toYaml . | nindent 4 }}",
                "  {{- end }}",
                "spec:"
            ]
            .join("\n"),
        ),
        "{{- end }}"
    )
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use flate2::{Compression, write::GzEncoder};

    use super::*;

    /// The most a Secret holds, and so a Helm release: base64 of its gzipped chart and manifest,
    /// which each have every CRD.
    const HELM_RELEASE_LIMIT: usize = 1024 * 1024;

    #[test]
    fn crds_size_in_a_helm_release_returns_under_a_quarter_of_its_limit() {
        // Arrange
        let crds = crds().map(|(_, crd)| crd);
        let mut gzip = GzEncoder::new(Vec::new(), Compression::default());
        gzip.write_all(&serde_json::to_vec(&crds).unwrap()).unwrap();
        let gzipped = gzip.finish().unwrap().len();

        // Act
        let actual = 2 * gzipped.div_ceil(3) * 4;

        // Assert
        assert!(
            actual < HELM_RELEASE_LIMIT / 4,
            "{actual} bytes of a Helm release are CRDs"
        );
    }
}
