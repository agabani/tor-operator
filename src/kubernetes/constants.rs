pub const APP_KUBERNETES_IO_COMPONENT_KEY: &str = "app.kubernetes.io/component";

pub const APP_KUBERNETES_IO_INSTANCE_KEY: &str = "app.kubernetes.io/instance";

pub const APP_KUBERNETES_IO_MANAGED_BY_KEY: &str = "app.kubernetes.io/managed-by";
pub const APP_KUBERNETES_IO_MANAGED_BY_VALUE: &str = "tor-operator";

pub const APP_KUBERNETES_IO_NAME_KEY: &str = "app.kubernetes.io/name";
pub const APP_KUBERNETES_IO_NAME_VALUE: &str = "tor";

pub const POD_SECURITY_CONTEXT_FS_GROUP: i64 = 20002;
pub const POD_SECURITY_CONTEXT_RUN_AS_NON_ROOT: bool = true;
pub const POD_SECURITY_CONTEXT_RUN_AS_USER: i64 = 10001;
pub const POD_SECURITY_CONTEXT_SECCOMP_PROFILE_TYPE: &str = "RuntimeDefault";

pub const TOR_AGABANI_CO_UK: &str = "tor.agabani.co.uk";

pub const TOR_AGABANI_CO_UK_OWNED_BY_KEY: &str = "tor.agabani.co.uk/owned-by";

pub const TOR_AGABANI_CO_UK_PART_OF_KEY: &str = "tor.agabani.co.uk/part-of";
