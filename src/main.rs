#![warn(clippy::pedantic)]

use std::{borrow::Cow, process::ExitCode, time::Duration};

use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt as _};

use tor_operator::{
    binary,
    cli::{
        BinaryArgs, BinaryCommands, BinaryCopyArgs, CliArgs, CliCommands, ControllerArgs,
        ControllerCommands, ControllerRunArgs, CrdArgs, CrdCommands, CrdGenerateArgs,
        CrdGenerateArgsFormat, HttpArgs, HttpCommands, HttpWaitArgs, InternalCommands,
        MarkdownArgs, MarkdownCommands, MarkdownGenerateArgs, OnionKeyArgs, OnionKeyCommands,
        OnionKeyGenerateArgs, ResourceArgs, ResourceCommands, ResourceWaitArgs, TorArgs,
        TorCheckArgs, TorCheckArgsCondition, TorCheckArgsTorControlPort, TorCommands, parse,
    },
    http_client, http_server,
    metrics::Metrics,
    onion_balance, onion_key, onion_service, otel, resource_client,
    tor::{
        Control, ControlError, ExpandedSecretKey, HiddenServicePublicKey, HiddenServiceSecretKey,
        Hostname, PublicKey,
    },
    tor_ingress, tor_proxy,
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
            ControllerCommands::Run(run) => {
                controller_run(cli, controller, run, provider.meter()).await?;
                ExitCode::SUCCESS
            }
        },
        CliCommands::Crd(crd) => match &crd.command {
            CrdCommands::Generate(generate) => {
                crd_generate(cli, crd, generate).await?;
                ExitCode::SUCCESS
            }
        },
        CliCommands::Internal(internal) => match &internal.command {
            InternalCommands::Binary(binary) => match &binary.command {
                BinaryCommands::Copy(copy) => binary_copy(cli, binary, copy).await,
            },
            InternalCommands::Http(http) => match &http.command {
                HttpCommands::Wait(wait) => http_wait(cli, http, wait).await,
            },
            InternalCommands::Markdown(markdown) => match &markdown.command {
                MarkdownCommands::Generate(help) => {
                    markdown_generate(cli, markdown, help).await?;
                    ExitCode::SUCCESS
                }
            },
            InternalCommands::Resource(resource) => match &resource.command {
                ResourceCommands::Wait(wait) => resource_wait(cli, resource, wait).await?,
            },
            InternalCommands::Tor(tor) => match &tor.command {
                TorCommands::Check(check) => tor_check(cli, tor, check).await,
                TorCommands::Wait(wait) => tor_wait(cli, tor, wait).await,
            },
        },
        CliCommands::OnionKey(onion_address) => match &onion_address.command {
            OnionKeyCommands::Generate(generate) => {
                onion_key_generate(cli, onion_address, generate).await?;
                ExitCode::SUCCESS
            }
        },
    };

    if let Err(error) = provider.shutdown() {
        eprintln!("{error}");
    }

    Ok(exit_code)
}

async fn binary_copy(_cli: &CliArgs, _binary: &BinaryArgs, copy: &BinaryCopyArgs) -> ExitCode {
    let path = copy.path.display();

    match binary::copy(&copy.path).await {
        Ok(()) => {
            tracing::info!(path =% path, "binary copied");
            println!("copied tor-operator to {path}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::error!(path =% path, error =% error, "binary copy failed");
            eprintln!("could not copy tor-operator to {path}: {error}");
            ExitCode::FAILURE
        }
    }
}

async fn controller_run(
    _cli: &CliArgs,
    _controller: &ControllerArgs,
    run: &ControllerRunArgs,
    meter_provider: &opentelemetry_sdk::metrics::SdkMeterProvider,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let addr = format!("{}:{}", run.host, run.port).parse()?;

    let client = kube::Client::try_default().await?;

    let onion_balance_config = onion_balance::Config {
        onion_balance_image: onion_balance::ImageConfig {
            pull_policy: run.onion_balance_image_pull_policy.clone(),
            uri: run.onion_balance_image_uri(),
        },
        tor_image: onion_balance::ImageConfig {
            pull_policy: run.tor_image_pull_policy.clone(),
            uri: run.tor_image_uri(),
        },
        tor_operator_image: onion_balance::ImageConfig {
            pull_policy: run.tor_operator_image_pull_policy.clone(),
            uri: run.tor_operator_image_uri(),
        },
    };

    let onion_key_config = onion_key::Config {};

    let onion_service_config = onion_service::Config {
        tor_image: onion_service::ImageConfig {
            pull_policy: run.tor_image_pull_policy.clone(),
            uri: run.tor_image_uri(),
        },
        tor_operator_image: onion_service::ImageConfig {
            pull_policy: run.tor_operator_image_pull_policy.clone(),
            uri: run.tor_operator_image_uri(),
        },
    };

    let tor_ingress_config = tor_ingress::Config {};

    let tor_proxy_config = tor_proxy::Config {
        tor_image: tor_proxy::ImageConfig {
            pull_policy: run.tor_image_pull_policy.clone(),
            uri: run.tor_image_uri(),
        },
        tor_operator_image: tor_proxy::ImageConfig {
            pull_policy: run.tor_operator_image_pull_policy.clone(),
            uri: run.tor_operator_image_uri(),
        },
    };

    let metrics = Metrics::new(meter_provider);

    tokio::select! {
        result = http_server::run(addr) => { result?; },
        () = onion_balance::run_controller(client.clone(), onion_balance_config, metrics.clone()) => {},
        () = onion_key::run_controller(client.clone(), onion_key_config, metrics.clone()) => {},
        () = onion_service::run_controller(client.clone(),onion_service_config, metrics.clone()) => {},
        () = tor_ingress::run_controller(client.clone(), tor_ingress_config, metrics.clone()) => {},
        () = tor_proxy::run_controller(client.clone(), tor_proxy_config, metrics.clone()) => {},
    }

    Ok(())
}

async fn crd_generate(
    _cli: &CliArgs,
    _crd: &CrdArgs,
    generate: &CrdGenerateArgs,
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
        let content = match generate.format {
            CrdGenerateArgsFormat::Helm => helmify(&serde_saphyr::to_string(&crd)?),
            CrdGenerateArgsFormat::Json => serde_json::to_string_pretty(&crd)?,
            CrdGenerateArgsFormat::Yaml => serde_saphyr::to_string(&crd)?,
        };

        if let Some(output) = &generate.output {
            let path = match generate.format {
                CrdGenerateArgsFormat::Json => output.join(format!("{name}.json")),
                CrdGenerateArgsFormat::Helm | CrdGenerateArgsFormat::Yaml => {
                    output.join(format!("{name}.yaml"))
                }
            };

            tokio::fs::write(path, content).await?;
        } else {
            let document = match generate.format {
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

async fn http_wait(_cli: &CliArgs, _http: &HttpArgs, wait: &HttpWaitArgs) -> ExitCode {
    let mut reason = None;

    let result = http_client::wait(
        Duration::from_secs(wait.timeout),
        Duration::from_secs(5),
        || http_client::get(&wait.proxy, &wait.url),
        |error| {
            let error = error.to_string();
            if reason.as_ref() != Some(&error) {
                tracing::info!(url =% wait.url, error =% error, "http wait waiting");
                eprintln!("{error}");
                reason = Some(error);
            }
        },
    )
    .await;

    match result {
        Ok(status_line) => {
            tracing::info!(url =% wait.url, status_line =% status_line, "http wait passed");
            println!("{} answered {status_line}", wait.url);
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(url =% wait.url, error =% error, "http wait failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn markdown_generate(
    _cli: &CliArgs,
    _markdown: &MarkdownArgs,
    generate: &MarkdownGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let content = clap_markdown::help_markdown::<CliArgs>().replace("###### **", "**");

    if let Some(output) = &generate.output {
        tokio::fs::write(output, content).await?;
    } else {
        let mut stdout = tokio::io::stdout();
        stdout.write_all(format!("{content}\n").as_bytes()).await?;
        stdout.flush().await?;
    }

    Ok(())
}

async fn onion_key_generate(
    _cli: &CliArgs,
    _onion_key: &OnionKeyArgs,
    generate: &OnionKeyGenerateArgs,
) -> Result<(), Box<dyn std::error::Error + Send + Sync + 'static>> {
    let expanded_secret_key = ExpandedSecretKey::generate();
    let public_key = PublicKey::from(&expanded_secret_key);

    let hostname = Hostname::from(&public_key);
    let hidden_service_public_key = HiddenServicePublicKey::from(&public_key);
    let hidden_service_secret_key = HiddenServiceSecretKey::from(&expanded_secret_key);

    let directory = generate
        .output
        .as_ref()
        .map_or_else(Default::default, Cow::Borrowed);

    tokio::fs::write(directory.join("hostname"), Vec::<u8>::from(&hostname)).await?;

    tokio::fs::write(
        directory.join("hs_ed25519_public_key"),
        Vec::<u8>::from(&hidden_service_public_key),
    )
    .await?;

    let mut options = tokio::fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    options.mode(0o600);

    let mut secret_key = options
        .open(directory.join("hs_ed25519_secret_key"))
        .await?;
    #[cfg(unix)]
    secret_key
        .set_permissions(std::os::unix::fs::PermissionsExt::from_mode(0o600))
        .await?;
    secret_key
        .write_all(&Vec::<u8>::from(&hidden_service_secret_key))
        .await?;
    secret_key.flush().await?;

    Ok(())
}

async fn resource_wait(
    _cli: &CliArgs,
    _resource: &ResourceArgs,
    wait: &ResourceWaitArgs,
) -> Result<ExitCode, Box<dyn std::error::Error + Send + Sync + 'static>> {
    let client = kube::Client::try_default().await?;
    let namespace = wait
        .namespace
        .clone()
        .unwrap_or_else(|| client.default_namespace().to_string());
    let mut reason = None;

    let result = resource_client::wait(
        &client,
        &namespace,
        &wait.resources,
        Duration::from_secs(wait.timeout),
        Duration::from_secs(5),
        |error| {
            let error = error.to_string();
            if reason.as_ref() != Some(&error) {
                tracing::info!(error =% error, "resource wait waiting");
                eprintln!("{error}");
                reason = Some(error);
            }
        },
    )
    .await;

    match result {
        Ok(messages) => {
            tracing::info!(resources =? wait.resources, "resource wait passed");
            for message in messages {
                println!("{message}");
            }
            Ok(ExitCode::SUCCESS)
        }
        Err(error) => {
            tracing::warn!(error =% error, "resource wait failed");
            eprintln!("{error}");
            Ok(ExitCode::FAILURE)
        }
    }
}

async fn tor_check(_cli: &CliArgs, _tor: &TorArgs, check: &TorCheckArgs) -> ExitCode {
    match tor_check_condition(check).await {
        Ok(message) => {
            tracing::info!(condition =? check.condition, detail =% message, "tor check passed");
            println!("{message}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(condition =? check.condition, error =% error, "tor check failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

async fn tor_check_condition(check: &TorCheckArgs) -> Result<String, ControlError> {
    match &check.tor_control_port {
        TorCheckArgsTorControlPort::Tcp(address) => {
            tor_check_control(Control::connect_tcp(address).await?, &check.condition).await
        }
        TorCheckArgsTorControlPort::Unix(path) => {
            tor_check_control(Control::connect_unix(path).await?, &check.condition).await
        }
    }
}

async fn tor_check_control<S: AsyncRead + AsyncWrite + Unpin>(
    mut control: Control<S>,
    condition: &TorCheckArgsCondition,
) -> Result<String, ControlError> {
    control.authenticate().await?;

    match condition {
        TorCheckArgsCondition::Bootstrapped => {
            let phase = control.bootstrap_phase().await?;
            if phase.progress < 100 {
                return Err(format!("tor is bootstrapping: {phase}").into());
            }
            Ok(format!("tor has bootstrapped: {phase}"))
        }
        TorCheckArgsCondition::EnoughDirInfo => {
            if !control.enough_dir_info().await? {
                return Err("tor does not have enough directory information"
                    .to_string()
                    .into());
            }
            Ok("tor has enough directory information".to_string())
        }
        TorCheckArgsCondition::Responsive => {
            let version = control.version().await?;
            Ok(format!("tor is responsive: {version}"))
        }
    }
}

async fn tor_wait(_cli: &CliArgs, _tor: &TorArgs, wait: &TorCheckArgs) -> ExitCode {
    let mut reason = None;

    loop {
        match tor_check_condition(wait).await {
            Ok(message) => {
                tracing::info!(condition =? wait.condition, detail =% message, "tor wait passed");
                println!("{message}");
                return ExitCode::SUCCESS;
            }
            Err(error) => {
                let error = error.to_string();
                if reason.as_ref() != Some(&error) {
                    tracing::info!(condition =? wait.condition, error =% error, "tor wait waiting");
                    eprintln!("{error}");
                    reason = Some(error);
                }
            }
        }

        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}
