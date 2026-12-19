use std::{
    fmt::Display,
    process::{Command, ExitCode},
};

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

/// What is left to do after a command, once its telemetry is sent.
enum Next {
    Exec(Box<Command>),
    Exit(ExitCode),
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = parse();

    let provider = match otel::Provider::new(&cli) {
        Ok(provider) => provider,
        Err(error) => return failure(&error),
    };
    provider.init_tracing_subscriber();

    let next = run(&cli.command, &provider).await;

    if let Err(error) = provider.shutdown() {
        eprintln!("{error}");
    }

    match next {
        Ok(Next::Exec(mut command)) => failure(&exec(&mut command)),
        Ok(Next::Exit(exit_code)) => exit_code,
        Err(error) => failure(&error),
    }
}

async fn run(
    command: &CliCommands,
    provider: &otel::Provider,
) -> Result<Next, Box<dyn std::error::Error + Send + Sync + 'static>> {
    let exit_code = match command {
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
                    let command = onionbalance_run::run(args).await?;
                    return Ok(Next::Exec(command.into()));
                }
            },
            InternalCommands::Resource(resource) => match &resource.command {
                ResourceCommands::Wait(args) => resource_wait::run(args).await?,
            },
            InternalCommands::Tor(tor) => match &tor.command {
                TorCommands::Check(args) => tor_check::run(args).await,
                TorCommands::Run(args) => {
                    let command = tor_run::run(args).await?;
                    return Ok(Next::Exec(command.into()));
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

    Ok(Next::Exit(exit_code))
}

fn failure(error: &impl Display) -> ExitCode {
    eprintln!("error: {error}");
    ExitCode::FAILURE
}
