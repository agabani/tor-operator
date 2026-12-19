use kube::runtime::watcher::Config;

use super::constants::{APP_KUBERNETES_IO_MANAGED_BY_KEY, APP_KUBERNETES_IO_MANAGED_BY_VALUE};

pub(crate) fn owned_watcher_config() -> Config {
    Config::default().labels(&format!(
        "{APP_KUBERNETES_IO_MANAGED_BY_KEY}={APP_KUBERNETES_IO_MANAGED_BY_VALUE}"
    ))
}

#[cfg(test)]
mod tests {
    use super::owned_watcher_config;

    #[test]
    fn owned_watcher_config_returns_the_managed_by_label_selector() {
        // Act
        let actual = owned_watcher_config();

        // Assert
        assert_eq!(
            actual.label_selector.as_deref(),
            Some("app.kubernetes.io/managed-by=tor-operator")
        );
    }
}
