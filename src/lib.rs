//! A Kubernetes operator that publishes services at onion addresses, and sends
//! the traffic of workloads through Tor.

pub mod cli;
pub mod commands;
pub mod controllers;
mod error;
mod kubernetes;
pub mod telemetry;
pub mod tor;

pub use error::{Error, Result};
