//! What identifies a resource: its name, its owner, and the metadata the operator gives it.

mod config_hash;
mod constants;
mod labels;
mod name;
mod namespace;
mod object;
mod owned_watcher_config;
mod selector_labels;
mod uid;

use std::fmt::Debug;

use crate::{Error, Result};

pub(crate) use config_hash::ConfigHash;
pub(crate) use labels::Labels;
pub(crate) use name::{
    NAME_MAX_LENGTH, RESOURCE_NAME_MAX_LENGTH, ResourceName, ResourceNameBuf, resource_name_rule,
};
pub(crate) use namespace::ResourceNamespace;
pub(crate) use object::Object;
pub(crate) use owned_watcher_config::owned_watcher_config;
pub(crate) use selector_labels::SelectorLabels;
pub(crate) use uid::ResourceUid;

/// Anything the operator reads or applies: its own kinds, and Kubernetes' such as a Deployment.
pub(crate) trait KubernetesResource: kube::ResourceExt<DynamicType = ()> {
    type Spec: PartialEq + Debug;

    /// Whether `object` owns this, by an owner reference with its uid, which only someone who can
    /// change this could have set. Labels don't count, since anyone who can create this could set
    /// them.
    fn belongs_to(&self, object: &impl KubernetesResource) -> Result<bool> {
        let uid = object.try_uid()?;
        Ok(self
            .owner_references()
            .iter()
            .any(|owner| owner.uid == uid.as_str()))
    }

    /// The name that objects made for this resource have, unless its spec names them.
    fn default_name(&self) -> ResourceName<'_> {
        self.try_name()
            .expect(".metadata.name is always set on a live resource")
    }

    /// The name that the Secret of this resource's configuration has, unless its spec names it. Not
    /// the resource's own name, which the Secret of its `OnionKey` often has.
    fn default_secret_name(&self) -> ResourceNameBuf {
        format!(
            "{}-{}",
            self.default_name(),
            Self::kind(&()).to_ascii_lowercase()
        )
        .into()
    }

    fn spec(&self) -> &Self::Spec;

    fn try_name(&self) -> Result<ResourceName<'_>> {
        self.meta()
            .name
            .as_ref()
            .ok_or_else(|| Error::MissingObjectKey(".metadata.name"))
            .map(Into::into)
    }

    fn try_namespace(&self) -> Result<ResourceNamespace<'_>> {
        self.meta()
            .namespace
            .as_ref()
            .ok_or_else(|| Error::MissingObjectKey(".metadata.namespace"))
            .map(Into::into)
    }

    fn try_uid(&self) -> Result<ResourceUid<'_>> {
        self.meta()
            .uid
            .as_ref()
            .ok_or_else(|| Error::MissingObjectKey(".metadata.uid"))
            .map(Into::into)
    }

    fn try_with_owner(mut self, object: &(impl Object + KubernetesResource)) -> Result<Self>
    where
        Self: Sized,
    {
        let (key, value, reference) = object.try_owner_reference()?;
        *self.owner_references_mut() = vec![reference];
        self.labels_mut().insert(key, value);
        Ok(self)
    }
}

impl KubernetesResource for k8s_openapi::api::core::v1::ConfigMap {
    type Spec = Option<std::collections::BTreeMap<String, String>>;

    fn spec(&self) -> &Self::Spec {
        &self.data
    }
}

impl KubernetesResource for k8s_openapi::api::apps::v1::Deployment {
    type Spec = Option<k8s_openapi::api::apps::v1::DeploymentSpec>;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl KubernetesResource for k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscaler {
    type Spec = Option<k8s_openapi::api::autoscaling::v2::HorizontalPodAutoscalerSpec>;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}

impl KubernetesResource for k8s_openapi::api::core::v1::Secret {
    type Spec = Option<std::collections::BTreeMap<String, k8s_openapi::ByteString>>;

    fn spec(&self) -> &Self::Spec {
        &self.data
    }
}

impl KubernetesResource for k8s_openapi::api::core::v1::Service {
    type Spec = Option<k8s_openapi::api::core::v1::ServiceSpec>;

    fn spec(&self) -> &Self::Spec {
        &self.spec
    }
}
