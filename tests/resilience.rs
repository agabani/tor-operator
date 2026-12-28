//! Checks that the pods cope with outages and restarts, in the kind cluster of
//! `just test-resilience`.

#[cfg(test)]
mod tests {
    use std::{
        io::Write,
        process::{Command, Stdio},
        time::Duration,
    };

    use k8s_openapi::api::core::v1::{ContainerStatus, Namespace, Pod};
    use kube::{
        Api, Client, Config,
        api::{
            ApiResource, DynamicObject, GroupVersionKind, ListParams, Patch, PatchParams,
            PostParams,
        },
        config::KubeConfigOptions,
        runtime::wait::await_condition,
    };
    use serde_json::{Value, json};
    use tokio::time::{sleep, timeout};

    const CLUSTER: &str = "tor-operator-resilience";

    /// The name of the resources, each in the namespace of its test.
    const NAME: &str = "test";

    /// An `OnionBalance` needs the address of an `OnionService`, but its tor recovers without one.
    const ONION_SERVICE_HOSTNAME: &str =
        "3evpjb3a5qxaubnzodlxlgn3ccp3achwwwtirgpznnl752oyg2oxekid.onion";

    /// Longer than the probes take to fail: 60 seconds for liveness, and 30 for readiness.
    const PROBES_FAIL: Duration = Duration::from_mins(3);

    const TIMEOUT: Duration = Duration::from_mins(5);

    /// Opens tor's control port, with the password `test`.
    const TORRC_CONTROL: &str = "ControlPort 0.0.0.0:9051
HashedControlPassword 16:18B4B09B97CE11E1606DC1A045DB9F8B8C669793A661A50FBE2990AB5A
";

    /// Lets tor go idle after seconds, instead of 30 to 60 minutes.
    const TORRC_IDLE: &str = "CircuitsAvailableTimeout 20\n";

    /// Nothing else wakes its idle tor, so the liveness probe must restart it.
    #[ignore = "needs the cluster of `just test-resilience`"]
    #[tokio::test]
    async fn onion_balance_long_outage_returns_ready() {
        // Arrange
        let cluster = Cluster::connect().await;
        cluster.apply_onion_key().await;
        cluster
            .apply(
                "OnionBalance",
                json!({
                    "onionKey": { "name": NAME },
                    "onionServices": [{ "onionKey": {
                        "hostname": ONION_SERVICE_HOSTNAME,
                    } }],
                    "torrc": { "template": format!("{TORRC_CONTROL}{TORRC_IDLE}") },
                }),
            )
            .await;
        assert!(
            cluster.has_ready("OnionBalance", "True", TIMEOUT).await,
            "not ready before the outage"
        );

        // Act
        let outage = Outage::start_long(&cluster.pod().await).await;
        assert!(
            cluster.has_ready("OnionBalance", "False", TIMEOUT).await,
            "still ready in the outage"
        );
        drop(outage);

        // Assert
        assert!(
            cluster.has_ready("OnionBalance", "True", TIMEOUT).await,
            "not ready after the outage"
        );
    }

    /// Nothing else wakes its idle tor, so the liveness probe must restart it.
    #[ignore = "needs the cluster of `just test-resilience`"]
    #[tokio::test]
    async fn onion_service_long_outage_returns_ready() {
        // Arrange
        let cluster = Cluster::connect().await;
        cluster.apply_onion_key().await;
        cluster.apply_onion_service().await;
        assert!(
            cluster.has_ready("OnionService", "True", TIMEOUT).await,
            "not ready before the outage"
        );

        // Act
        let outage = Outage::start_long(&cluster.pod().await).await;
        assert!(
            cluster.has_ready("OnionService", "False", TIMEOUT).await,
            "still ready in the outage"
        );
        drop(outage);

        // Assert
        assert!(
            cluster.has_ready("OnionService", "True", TIMEOUT).await,
            "not ready after the outage"
        );
    }

    /// A new tor keeps trying to connect, so restarting it would not help.
    #[ignore = "needs the cluster of `just test-resilience`"]
    #[tokio::test]
    async fn onion_service_started_offline_returns_not_restarted() {
        // Arrange
        let cluster = Cluster::connect().await;
        cluster.apply_onion_key().await;

        // Act
        cluster.apply_onion_service().await;
        let pod = cluster.pod().await;
        let _outage = Outage::start(&pod);
        let restarted = cluster
            .tor_becomes(&pod, |tor| tor.restart_count > 0, PROBES_FAIL)
            .await;

        // Assert
        assert!(!restarted, "tor was restarted");
        assert!(
            control(&pod, "GETINFO status/enough-dir-info").contains("enough-dir-info=0"),
            "tor was not offline"
        );
    }

    /// A request wakes its idle tor, but only reaches a ready pod.
    #[ignore = "needs the cluster of `just test-resilience`"]
    #[tokio::test]
    async fn tor_proxy_long_outage_returns_ready() {
        // Arrange
        let cluster = Cluster::connect().await;
        cluster
            .apply_tor_proxy(&format!("{TORRC_CONTROL}{TORRC_IDLE}"))
            .await;
        assert!(
            cluster.has_ready("TorProxy", "True", TIMEOUT).await,
            "not ready before the outage"
        );

        // Act
        let _outage = Outage::start_long(&cluster.pod().await).await;

        // Assert
        assert!(
            !cluster.has_ready("TorProxy", "False", PROBES_FAIL).await,
            "not ready in the outage"
        );
    }

    /// A dormant tor would stay dormant after a restart, waiting for a request that only reaches a
    /// ready pod.
    #[ignore = "needs the cluster of `just test-resilience`"]
    #[tokio::test]
    async fn tor_proxy_restarted_while_dormant_returns_ready() {
        // Arrange
        let cluster = Cluster::connect().await;
        cluster.apply_tor_proxy(TORRC_CONTROL).await;
        assert!(
            cluster.has_ready("TorProxy", "True", TIMEOUT).await,
            "not ready before the restart"
        );
        let pod = cluster.pod().await;

        // Act
        control(&pod, "SIGNAL DORMANT\r\nSIGNAL HALT");

        // Assert
        assert!(
            cluster
                .tor_becomes(&pod, |tor| tor.restart_count > 0 && tor.ready, TIMEOUT)
                .await,
            "not ready after the restart"
        );
    }

    /// The cluster, with a new namespace for the test.
    struct Cluster {
        client: Client,
        namespace: String,
    }

    impl Cluster {
        async fn connect() -> Self {
            let options = KubeConfigOptions {
                context: Some(format!("kind-{CLUSTER}")),
                ..Default::default()
            };
            let config = Config::from_kubeconfig(&options).await.unwrap();
            let client = Client::try_from(config).unwrap();
            let namespace = serde_json::from_value(json!({
                "metadata": { "generateName": "test-" },
            }))
            .unwrap();
            let namespace = Api::<Namespace>::all(client.clone())
                .create(&PostParams::default(), &namespace)
                .await
                .unwrap()
                .metadata
                .name
                .unwrap();
            Self { client, namespace }
        }

        fn api(&self, kind: &str) -> Api<DynamicObject> {
            let gvk = GroupVersionKind::gvk("tor.agabani.co.uk", "v1", kind);
            let resource = ApiResource::from_gvk(&gvk);
            Api::namespaced_with(self.client.clone(), &self.namespace, &resource)
        }

        async fn apply(&self, kind: &str, spec: Value) {
            let object = json!({
                "apiVersion": "tor.agabani.co.uk/v1",
                "kind": kind,
                "metadata": { "name": NAME },
                "spec": spec,
            });
            self.api(kind)
                .patch(NAME, &PatchParams::apply(NAME), &Patch::Apply(object))
                .await
                .unwrap();
        }

        async fn apply_onion_key(&self) {
            let spec = json!({ "autoGenerate": true, "secret": { "name": NAME } });
            self.apply("OnionKey", spec).await;
        }

        async fn apply_onion_service(&self) {
            let spec = json!({
                "onionKey": { "name": NAME },
                "ports": [{ "target": "127.0.0.1:80", "virtport": 80 }],
                "torrc": { "template": format!("{TORRC_CONTROL}{TORRC_IDLE}") },
            });
            self.apply("OnionService", spec).await;
        }

        async fn apply_tor_proxy(&self, torrc_template: &str) {
            let spec = json!({
                "deployment": { "replicas": 1 },
                "service": { "ports": [{ "name": "socks", "port": 9050, "protocol": "SOCKS" }] },
                "torrc": { "template": torrc_template },
            });
            self.apply("TorProxy", spec).await;
        }

        /// Whether the resource's `Ready` condition gets the status in time.
        async fn has_ready(&self, kind: &str, status: &str, within: Duration) -> bool {
            let has_status = |object: Option<&DynamicObject>| {
                object
                    .and_then(|object| object.data["status"]["conditions"].as_array())
                    .into_iter()
                    .flatten()
                    .any(|condition| condition["type"] == "Ready" && condition["status"] == status)
            };
            timeout(within, await_condition(self.api(kind), NAME, has_status))
                .await
                .is_ok_and(|result| result.is_ok())
        }

        /// The resource's pod, once it has an IP address.
        async fn pod(&self) -> Pod {
            let pods = Api::<Pod>::namespaced(self.client.clone(), &self.namespace);
            timeout(TIMEOUT, async {
                loop {
                    let list = pods.list(&ListParams::default()).await.unwrap();
                    let has_ip = |pod: &Pod| {
                        pod.status
                            .as_ref()
                            .is_some_and(|status| status.pod_ip.is_some())
                    };
                    if let Some(pod) = list.items.into_iter().find(has_ip) {
                        break pod;
                    }
                    sleep(Duration::from_millis(100)).await;
                }
            })
            .await
            .expect("no pod")
        }

        /// Whether the pod's `tor` container gets the status in time.
        async fn tor_becomes(
            &self,
            pod: &Pod,
            has_status: fn(&ContainerStatus) -> bool,
            within: Duration,
        ) -> bool {
            let pods = Api::<Pod>::namespaced(self.client.clone(), &self.namespace);
            let tor_has_status = |pod: Option<&Pod>| {
                pod.and_then(|pod| pod.status.as_ref()?.container_statuses.as_ref())
                    .into_iter()
                    .flatten()
                    .any(|container| container.name == "tor" && has_status(container))
            };
            let name = pod.metadata.name.as_deref().unwrap();
            timeout(within, await_condition(pods, name, tor_has_status))
                .await
                .is_ok_and(|result| result.is_ok())
        }
    }

    /// Keeps a pod from the Tor network until it is dropped.
    struct Outage {
        pod_ip: String,
    }

    impl Outage {
        fn start(pod: &Pod) -> Self {
            let outage = Self {
                pod_ip: pod_ip(pod),
            };
            outage.firewall("--insert");
            outage
        }

        /// Brings tor to where a day without the Tor network does: idle, and then without enough
        /// directory information. tor has none of the relay descriptors that it uses without
        /// microdescriptors, and changing `FetchDirInfoEarly` makes it notice.
        async fn start_long(pod: &Pod) -> Self {
            wait_for_tor(pod, "dormant=1").await;
            let outage = Self::start(pod);
            control(pod, "SETCONF FetchDirInfoEarly=1 UseMicrodescriptors=0");
            wait_for_tor(pod, "dormant=1 status/enough-dir-info=0").await;
            outage
        }

        /// Changes the rule on the cluster's node that drops the pod's traffic to the internet.
        fn firewall(&self, change: &str) {
            let rule = format!(
                "iptables --wait {change} FORWARD --source {} ! --destination 10.0.0.0/8 --jump DROP",
                self.pod_ip
            );
            node(&rule, "");
        }
    }

    impl Drop for Outage {
        fn drop(&mut self) {
            self.firewall("--delete");
        }
    }

    /// Sends a command to the control port of a pod's tor, and returns the answer.
    fn control(pod: &Pod, command: &str) -> String {
        let answer = node(
            &format!("exec 3<>/dev/tcp/{}/9051; cat >&3; cat <&3", pod_ip(pod)),
            &format!("AUTHENTICATE \"test\"\r\n{command}\r\nQUIT\r\n"),
        );
        assert!(
            !answer.is_empty() && answer.lines().all(|line| line.starts_with("250")),
            "{answer}"
        );
        answer
    }

    /// Runs a shell command on the cluster's node, and returns its output.
    fn node(command: &str, input: &str) -> String {
        let mut child = Command::new("docker")
            .args(["exec", "--interactive", &format!("{CLUSTER}-control-plane")])
            .args(["timeout", "10", "bash", "-c", command])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(input.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(output.status.success(), "{command} failed");
        String::from_utf8(output.stdout).unwrap()
    }

    fn pod_ip(pod: &Pod) -> String {
        pod.status.as_ref().unwrap().pod_ip.clone().unwrap()
    }

    /// Waits for tor's answers to `dormant` and `status/enough-dir-info`, joined by a space, to
    /// have the text.
    async fn wait_for_tor(pod: &Pod, text: &str) {
        timeout(TIMEOUT, async {
            while !control(pod, "GETINFO dormant status/enough-dir-info")
                .replace("\r\n250-", " ")
                .contains(text)
            {
                sleep(Duration::from_secs(1)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("tor did not get to {text}"));
    }
}
