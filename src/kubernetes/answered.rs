use std::time::Duration;

use crate::{Error, Result};

pub(crate) const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

/// Waits for Kubernetes to answer `request`, but not forever: a lost connection can look like a
/// slow answer, and would keep the resource from ever reconciling again.
pub(crate) async fn answered<T>(request: impl Future<Output = kube::Result<T>>) -> Result<T> {
    let answer = tokio::time::timeout(REQUEST_TIMEOUT, Box::pin(request))
        .await
        .map_err(|_| Error::RequestTimeout)?;

    Ok(answer?)
}
