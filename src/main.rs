use std::process::ExitCode;

use tor_operator::{
    cli::{
        BinaryCommands, CliCommands, ControllerCommands, CrdCommands, HttpCommands,
        InternalCommands, MarkdownCommands, OnionKeyCommands, OnionbalanceCommands,
        ResourceCommands, TorCommands, parse,
    },
    commands::{
        controller_run, crd_generate,
        internal::{
            binary_copy, exec, http_wait, markdown_generate, onionbalance_run, resource_wait,
            tor_check, tor_run, tor_wait,
        },
        onion_key_generate,
    },
    telemetry::otel,
};

#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

#[tokio::main]
async fn main() -> Result<ExitCode, Box<dyn std::error::Error + Send + Sync + 'static>> {
    let cli = &parse();

    let provider = otel::Provider::new(cli)?;
    provider.init_tracing_subscriber();

    let exit_code = match &cli.command {
        CliCommands::Controller(controller) => match &controller.command {
            ControllerCommands::Run(args) => {
                controller_run::run(args, provider.meter()).await?;
                ExitCode::SUCCESS
            }
        },
        CliCommands::Crd(crd) => match &crd.command {
            CrdCommands::Generate(args) => {
                crd_generate::run(args).await?;
                ExitCode::SUCCESS
            }
        },
        CliCommands::Internal(internal) => match &internal.command {
            InternalCommands::Binary(binary) => match &binary.command {
                BinaryCommands::Copy(args) => binary_copy::run(args).await,
            },
            InternalCommands::Http(http) => match &http.command {
                HttpCommands::Wait(args) => http_wait::run(args).await,
            },
            InternalCommands::Markdown(markdown) => match &markdown.command {
                MarkdownCommands::Generate(args) => {
                    markdown_generate::run(args).await?;
                    ExitCode::SUCCESS
                }
            },
            InternalCommands::Onionbalance(onionbalance) => match &onionbalance.command {
                OnionbalanceCommands::Run(args) => {
                    let mut command = onionbalance_run::run(args).await?;
                    shutdown(&provider);
                    return Err(exec(&mut command).into());
                }
            },
            InternalCommands::Resource(resource) => match &resource.command {
                ResourceCommands::Wait(args) => resource_wait::run(args).await?,
            },
            InternalCommands::Tor(tor) => match &tor.command {
                TorCommands::Check(args) => tor_check::run(args).await,
                TorCommands::Run(args) => {
                    let mut command = tor_run::run(args).await?;
                    shutdown(&provider);
                    return Err(exec(&mut command).into());
                }
                TorCommands::Wait(args) => tor_wait::run(args).await,
            },
        },
        CliCommands::OnionKey(onion_key) => match &onion_key.command {
            OnionKeyCommands::Generate(args) => {
                onion_key_generate::run(args).await?;
                ExitCode::SUCCESS
            }
        },
    };

    shutdown(&provider);

    Ok(exit_code)
}

/// Flushes telemetry, which a process that execs or exits would otherwise lose.
fn shutdown(provider: &otel::Provider) {
    if let Err(error) = provider.shutdown() {
        eprintln!("{error}");
    }
}
