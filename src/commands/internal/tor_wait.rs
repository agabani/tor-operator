use std::{process::ExitCode, time::Duration};

use super::{
    retry::retry,
    tor_check::{self, TorCheckArgs},
};

pub async fn run(args: &TorCheckArgs) -> ExitCode {
    let message = retry(
        Duration::from_secs(1),
        || tor_check::condition(args),
        |error| {
            tracing::info!(condition =? args.condition, error =% error, "tor wait waiting");
            eprintln!("{error}");
        },
    )
    .await;

    tracing::info!(condition =? args.condition, detail =% message, "tor wait passed");
    println!("{message}");
    ExitCode::SUCCESS
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncReadExt as _, AsyncWriteExt as _},
        net::TcpListener,
    };

    use super::*;
    use crate::commands::internal::tor_check::{
        TorCheckArgsCondition, TorCheckArgsTorControlPort, tests::AUTHENTICATED,
    };

    #[tokio::test]
    async fn run_not_enough_dir_info_then_enough_returns_success() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = TorCheckArgs {
            condition: TorCheckArgsCondition::EnoughDirInfo,
            tor_control_port: TorCheckArgsTorControlPort::Tcp(
                listener.local_addr().unwrap().to_string(),
            ),
        };
        let tor = tokio::spawn(async move {
            for enough in [0, 1] {
                let (mut stream, _) = listener.accept().await.unwrap();
                stream
                    .write_all(
                        format!("{AUTHENTICATED}250-status/enough-dir-info={enough}\r\n250 OK\r\n")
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
