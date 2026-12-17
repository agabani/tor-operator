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
