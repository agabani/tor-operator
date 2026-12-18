use std::path::PathBuf;

use clap::Args;
use tokio::io::AsyncWriteExt as _;

use crate::cli::CliArgs;

#[derive(Args, Debug)]
pub struct MarkdownGenerateArgs {
    /// Output the CLI help docs to a file
    #[arg(long, env, value_hint = clap::ValueHint::DirPath)]
    pub output: Option<PathBuf>,
}

/// Writes the CLI help docs to a file or to stdout.
///
/// # Errors
///
/// Returns an error if the docs can't be written.
pub async fn run(
    args: &MarkdownGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let content = clap_markdown::help_markdown::<CliArgs>().replace("###### **", "**");

    if let Some(output) = &args.output {
        tokio::fs::write(output, content).await?;
    } else {
        let mut stdout = tokio::io::stdout();
        stdout.write_all(format!("{content}\n").as_bytes()).await?;
        stdout.flush().await?;
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;

    #[tokio::test]
    async fn run_output_returns_cli_help() {
        // Arrange
        let output = std::env::temp_dir().join(format!(
            "tor-operator-markdown-generate-{}.md",
            std::process::id()
        ));
        let args = MarkdownGenerateArgs {
            output: Some(output.clone()),
        };

        // Act
        run(&args).await.unwrap();

        // Assert
        let actual = fs::read_to_string(&output).unwrap();
        fs::remove_file(&output).unwrap();
        assert!(actual.starts_with("# Command-Line Help for `tor-operator`\n"));
        assert!(actual.contains("\n**Options:**\n"));
    }
}
