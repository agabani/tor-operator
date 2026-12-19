mod proxy;

use std::{process::ExitCode, time::Duration};

use clap::Args;
use tokio::time::timeout;

pub use proxy::{Proxy, Url};

use super::retry::retry;

#[derive(Args, Debug)]
pub struct HttpWaitArgs {
    /// URL to request, as `http://HOST[:PORT][/PATH]`
    pub url: Url,

    /// Proxy to request it through, as `socks5h://HOST:PORT` or `http://HOST:PORT`
    #[arg(long)]
    pub proxy: Proxy,

    /// Seconds to keep trying before exiting 1 with the last error
    #[arg(long, default_value_t = 270)]
    pub timeout: u64,
}

pub async fn run(args: &HttpWaitArgs) -> ExitCode {
    match wait(args).await {
        Ok(status_line) => {
            tracing::info!(url =% args.url, status_line =% status_line, "http wait passed");
            println!("{} answered {status_line}", args.url);
            ExitCode::SUCCESS
        }
        Err(error) => {
            tracing::warn!(url =% args.url, error =% error, "http wait failed");
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

/// Requests the URL until it answers with a 2xx status line, which it returns,
/// or the timeout passes.
async fn wait(args: &HttpWaitArgs) -> Result<String, String> {
    let mut last_error = String::new();

    let attempts = retry(
        Duration::from_secs(5),
        || proxy::get(&args.proxy, &args.url),
        |error| {
            tracing::info!(url =% args.url, error =% error, "http wait waiting");
            eprintln!("{error}");
            last_error = format!("; last error: {error}");
        },
    );

    timeout(Duration::from_secs(args.timeout), attempts)
        .await
        .map_err(|_| format!("no answer within {} seconds{last_error}", args.timeout))
}

#[cfg(test)]
mod tests {
    use tokio::{
        io::{AsyncBufReadExt as _, AsyncWriteExt as _, BufReader},
        net::TcpListener,
    };

    use super::*;

    /// Arguments for a proxy that opens a tunnel, then answers with `status`.
    async fn args_answered(status: &'static str, timeout: u64) -> HttpWaitArgs {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let args = args(&listener, timeout);

        tokio::spawn(async move {
            let (stream, _) = listener.accept().await.unwrap();
            let mut stream = BufReader::new(stream);
            for status in ["200 OK", status] {
                let mut line = String::new();
                while line != "\r\n" {
                    line.clear();
                    stream.read_line(&mut line).await.unwrap();
                }
                stream
                    .write_all(format!("HTTP/1.1 {status}\r\n\r\n").as_bytes())
                    .await
                    .unwrap();
            }
        });

        args
    }

    fn args(listener: &TcpListener, timeout: u64) -> HttpWaitArgs {
        HttpWaitArgs {
            proxy: Proxy::HttpTunnel(listener.local_addr().unwrap().to_string()),
            timeout,
            url: "http://example.onion/readyz".parse().unwrap(),
        }
    }

    #[tokio::test]
    async fn run_success_status_returns_success() {
        // Arrange
        let args = args_answered("200 OK", 60).await;

        // Act
        let actual = run(&args).await;

        // Assert
        assert_eq!(actual, ExitCode::SUCCESS);
    }

    #[tokio::test]
    async fn run_unanswered_returns_failure() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

        // Act
        let actual = run(&args(&listener, 0)).await;

        // Assert
        assert_eq!(actual, ExitCode::FAILURE);
    }

    #[tokio::test]
    async fn wait_server_error_returns_timed_out_with_last_error() {
        // Arrange
        let args = args_answered("503 Service Unavailable", 1).await;

        // Act
        let actual = wait(&args).await;

        // Assert
        assert_eq!(
            actual.unwrap_err(),
            "no answer within 1 seconds; last error: http://example.onion/readyz answered HTTP/1.1 503 Service Unavailable"
        );
    }

    #[tokio::test]
    async fn wait_unanswered_returns_timed_out() {
        // Arrange
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();

        // Act
        let actual = wait(&args(&listener, 0)).await;

        // Assert
        assert_eq!(actual.unwrap_err(), "no answer within 0 seconds");
    }
}
