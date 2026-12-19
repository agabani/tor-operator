use std::path::PathBuf;

use clap::{Args, ValueEnum};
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
    let crds = [
        ("onionbalance", OnionBalance::crd()),
        ("onionkey", OnionKey::crd()),
        ("onionservice", OnionService::crd()),
        ("toringress", TorIngress::crd()),
        ("torproxy", TorProxy::crd()),
    ];

    for (name, crd) in crds {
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
