use clap::{Parser, Subcommand};

use crate::{
    commands::{
        controller_run::ControllerRunArgs,
        crd_generate::CrdGenerateArgs,
        internal::{
            binary_copy::BinaryCopyArgs, http_wait::HttpWaitArgs,
            markdown_generate::MarkdownGenerateArgs, onionbalance_check::OnionbalanceCheckArgs,
            onionbalance_run::OnionbalanceRunArgs, resource_wait::ResourceWaitArgs,
            tor_check::TorCheckArgs, tor_metrics::TorMetricsArgs, tor_run::TorRunArgs,
        },
        onion_key_generate::OnionKeyGenerateArgs,
    },
    telemetry::LogFormat,
};

#[expect(
    clippy::module_name_repetitions,
    reason = "`Args` alone would read like clap's own trait"
)]
#[derive(Parser, Debug)]
#[command(about, version)]
pub struct CliArgs {
    #[command(subcommand)]
    pub command: CliCommands,

    /// The format of the logs on standard output
    #[arg(long, env, default_value = "text", global = true)]
    pub log_format: LogFormat,
}

#[must_use]
pub fn parse() -> CliArgs {
    CliArgs::parse()
}

#[expect(
    clippy::module_name_repetitions,
    reason = "named to pair with `CliArgs`"
)]
#[derive(Subcommand, Debug)]
pub enum CliCommands {
    /// The operator
    #[command(subcommand)]
    Controller(ControllerCommands),

    /// The custom resource definitions
    #[command(subcommand)]
    Crd(CrdCommands),

    /// Internal commands, for the operator's own pods and the Helm chart: they can change in any release
    #[command(hide = true, subcommand)]
    Internal(InternalCommands),

    /// The key of an onion address
    #[command(subcommand)]
    OnionKey(OnionKeyCommands),
}

#[derive(Subcommand, Debug)]
pub enum BinaryCommands {
    /// Copy this executable to a path, replacing any file already there
    Copy(BinaryCopyArgs),
}

#[derive(Subcommand, Debug)]
pub enum ControllerCommands {
    /// Run the operator
    Run(ControllerRunArgs),
}

#[derive(Subcommand, Debug)]
pub enum CrdCommands {
    /// Generate the custom resource definitions
    Generate(CrdGenerateArgs),
}

#[derive(Subcommand, Debug)]
pub enum HttpCommands {
    /// Wait until a URL answers with a 2xx status through a proxy, trying every 5 seconds
    Wait(HttpWaitArgs),
}

#[derive(Subcommand, Debug)]
pub enum InternalCommands {
    /// Binary
    #[command(subcommand)]
    Binary(BinaryCommands),

    /// HTTP
    #[command(subcommand)]
    Http(HttpCommands),

    /// Markdown
    #[command(subcommand)]
    Markdown(MarkdownCommands),

    /// Onion Balance
    #[command(subcommand)]
    Onionbalance(OnionbalanceCommands),

    /// Resource
    #[command(subcommand)]
    Resource(ResourceCommands),

    /// Tor
    #[command(subcommand)]
    Tor(TorCommands),
}

#[derive(Subcommand, Debug)]
pub enum MarkdownCommands {
    /// Generate the CLI help docs
    Generate(MarkdownGenerateArgs),
}

#[derive(Subcommand, Debug)]
pub enum OnionbalanceCommands {
    /// Check that a running Onion Balance still receives descriptors, exiting 0 if it does and 1 if not
    Check(OnionbalanceCheckArgs),

    /// Prepare Onion Balance's files and wait for tor, then replace this process with Onion Balance
    Run(OnionbalanceRunArgs),
}

#[derive(Subcommand, Debug)]
pub enum OnionKeyCommands {
    /// Generate a key
    Generate(OnionKeyGenerateArgs),
}

#[derive(Subcommand, Debug)]
pub enum ResourceCommands {
    /// Wait until resources are Ready, checking every 5 seconds
    Wait(ResourceWaitArgs),
}

#[derive(Subcommand, Debug)]
pub enum TorCommands {
    /// Check a condition of a running Tor, exiting 0 if it holds and 1 if not
    Check(TorCheckArgs),

    /// Send tor's metrics to an OpenTelemetry collector
    Metrics(TorMetricsArgs),

    /// Prepare tor's directories and files, then replace this process with tor
    Run(TorRunArgs),

    /// Wait until a condition of a running Tor holds, checking every second
    Wait(TorCheckArgs),
}

/// The internal command `argv`, a container's command and arguments, runs.
#[cfg(test)]
pub(crate) fn parse_internal<T: Into<std::ffi::OsString> + Clone>(
    argv: impl IntoIterator<Item = T>,
) -> InternalCommands {
    let CliCommands::Internal(command) = CliArgs::try_parse_from(argv).unwrap().command else {
        panic!("not an internal command");
    };
    command
}
