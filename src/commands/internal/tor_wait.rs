use std::{process::ExitCode, time::Duration};

use super::tor_check::{self, TorCheckArgs};

pub async fn run(args: &TorCheckArgs) -> ExitCode {
    let mut reason = None;

    loop {
        match tor_check::condition(args).await {
            Ok(message) => {
                tracing::info!(condition =? args.condition, detail =% message, "tor wait passed");
                println!("{message}");
                return ExitCode::SUCCESS;
            }
            Err(error) => {
                let error = error.to_string();
                if reason.as_ref() != Some(&error) {
                    tracing::info!(condition =? args.condition, error =% error, "tor wait waiting");
                    eprintln!("{error}");
                    reason = Some(error);
                }
            }
        }

        tokio::time::sleep(Duration::from_secs(1)).await;
    }
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    use super::*;
    use crate::commands::internal::tor_check::{TorCheckArgsCondition, TorCheckArgsTorControlPort};

    const AUTHENTICATED: &str = concat!(
        "250-PROTOCOLINFO 1\r\n",
        "250-AUTH METHODS=NULL\r\n",
        "250-VERSION Tor=\"0.0.0\"\r\n",
        "250 OK\r\n",
        "250 OK\r\n",
    );

    #[tokio::test]
    async fn run_bootstrapping_then_bootstrapped_returns_success() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::Bootstrapped,
            tor_control_port: TorCheckArgsTorControlPort::Tcp(
                listener.local_addr().unwrap().to_string(),
            ),
        };
        let tor = tokio::spawn(async move {
            for progress in [50, 100] {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream
                    .write_all(
                        format!(
                            "{AUTHENTICATED}250-status/bootstrap-phase=NOTICE BOOTSTRAP PROGRESS={progress} TAG=a_tag SUMMARY=\"A summary\"\r\n250 OK\r\n"
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
                let mut requests = String::new();
                stream.read_to_string(&mut requests).await.unwrap();
            }
        });

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(actual, ExitCode::SUCCESS);
        tor.await.unwrap();
    }
}
