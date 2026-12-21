//! A Kubernetes operator that publishes services at onion addresses, and sends
//! the traffic of workloads through Tor.

pub mod cli;
pub mod commands;
mod controllers;
mod error;
mod hex;
mod kubernetes;
pub mod telemetry;
#[cfg(test)]
mod temp_dir;
mod tor;

pub use error::{Error, Result};
