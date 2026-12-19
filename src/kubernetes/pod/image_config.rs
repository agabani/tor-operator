/// The image of a container the operator adds to a pod.
pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}
