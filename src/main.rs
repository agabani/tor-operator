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
            binary_copy, exec, http_wait, markdown_generate, onionbalance_check, onionbalance_run,
            resource_wait, tor_check, tor_metrics, tor_run, tor_wait,
        },
        onion_key_generate,
    },
    telemetry::otel,
};

#[cfg(target_env = "musl")]
#[global_allocator]
static GLOBAL: tikv_jemallocator::Jemalloc = tikv_jemallocator::Jemalloc;

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

/// What is left to do after a command, once its telemetry is sent.
enum Next {
    Exec(Box<Command>),
    Exit(ExitCode),
}

#[tokio::main]
async fn main() -> ExitCode {
    let cli = parse();

    let provider = match &cli.command {
        CliCommands::Controller(ControllerCommands::Run(_)) => otel::Provider::new(&otel::env),
        CliCommands::Internal(InternalCommands::Tor(TorCommands::Metrics(_))) => {
            otel::Provider::new(&otel::env).or_else(|error| {
                eprintln!("error: {error}");
                Ok(otel::Provider::without_exporters())
            })
        }
        _ => Ok(otel::Provider::without_exporters()),
    };
    let provider = match provider {
        Ok(provider) => provider,
        Err(error) => return failure(&error),
    };
    provider.init_tracing_subscriber(cli.log_format);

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

async fn run(command: &CliCommands, provider: &otel::Provider) -> Result<Next> {
    let exit_code = match command {
        CliCommands::Controller(ControllerCommands::Run(args)) => {
            controller_run::run(args, provider.meter()).await?;
            ExitCode::SUCCESS
        }
        CliCommands::Crd(CrdCommands::Generate(args)) => {
            crd_generate::run(args).await?;
            ExitCode::SUCCESS
        }
        CliCommands::Internal(command) => return run_internal(command, provider).await,
        CliCommands::OnionKey(OnionKeyCommands::Generate(args)) => {
            onion_key_generate::run(args).await?;
            ExitCode::SUCCESS
        }
    };

    Ok(Next::Exit(exit_code))
}

async fn run_internal(command: &InternalCommands, provider: &otel::Provider) -> Result<Next> {
    let exit_code = match command {
        InternalCommands::Binary(BinaryCommands::Copy(args)) => binary_copy::run(args).await,
        InternalCommands::Http(HttpCommands::Wait(args)) => http_wait::run(args).await,
        InternalCommands::Markdown(MarkdownCommands::Generate(args)) => {
            markdown_generate::run(args).await?;
            ExitCode::SUCCESS
        }
        InternalCommands::Onionbalance(OnionbalanceCommands::Check(args)) => {
            onionbalance_check::run(args).await
        }
        InternalCommands::Onionbalance(OnionbalanceCommands::Run(args)) => {
            if let Some(command) = onionbalance_run::run(args).await? {
                return Ok(Next::Exec(command.into()));
            }
            ExitCode::SUCCESS
        }
        InternalCommands::Resource(ResourceCommands::Wait(args)) => {
            resource_wait::run(args).await?
        }
        InternalCommands::Tor(TorCommands::Check(args)) => tor_check::run(args).await,
        InternalCommands::Tor(TorCommands::Metrics(args)) => {
            tor_metrics::run(args, provider).await;
            ExitCode::SUCCESS
        }
        InternalCommands::Tor(TorCommands::Run(args)) => {
            let command = tor_run::run(args).await?;
            return Ok(Next::Exec(command.into()));
        }
        InternalCommands::Tor(TorCommands::Wait(args)) => tor_wait::run(args).await,
    };

    Ok(Next::Exit(exit_code))
}

fn failure(error: &impl Display) -> ExitCode {
    eprintln!("error: {error}");
    ExitCode::FAILURE
}
