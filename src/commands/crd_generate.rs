use std::path::PathBuf;

use clap::{Args, ValueEnum};
use tokio::io::AsyncWriteExt as _;

use crate::{controllers::tor_ingress, onion_balance, onion_key, onion_service, tor_proxy};

#[derive(Args, Debug)]
pub struct CrdGenerateArgs {
    /// Format of the CRDs
    #[arg(long, env, value_enum, default_value_t = CrdGenerateArgsFormat::Yaml)]
    pub format: CrdGenerateArgsFormat,

    /// Output the CRDs into a directory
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

    let crds = vec![
        (
            "onionbalance",
            onion_balance::generate_custom_resource_definition(),
        ),
        (
            //
            "onionkey",
            onion_key::generate_custom_resource_definition(),
        ),
        (
            "onionservice",
            onion_service::generate_custom_resource_definition(),
        ),
        (
            "toringress",
            tor_ingress::generate_custom_resource_definition(),
        ),
        (
            //
            "torproxy",
            tor_proxy::generate_custom_resource_definition(),
        ),
    ];

    for (name, crd) in crds {
        let content = match args.format {
            CrdGenerateArgsFormat::Helm => helmify(&serde_saphyr::to_string(&crd)?),
            CrdGenerateArgsFormat::Json => serde_json::to_string_pretty(&crd)?,
            CrdGenerateArgsFormat::Yaml => serde_saphyr::to_string(&crd)?,
        };

        if let Some(output) = &args.output {
            let path = match args.format {
                CrdGenerateArgsFormat::Json => output.join(format!("{name}.json")),
                CrdGenerateArgsFormat::Helm | CrdGenerateArgsFormat::Yaml => {
                    output.join(format!("{name}.yaml"))
                }
            };

            tokio::fs::write(path, content).await?;
        } else {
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
    }

    Ok(())
}
