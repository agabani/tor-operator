use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, OwnerReference};
use kube::api::{DeleteParams, ListParams, Patch, PatchParams};

use super::{
    KubernetesResource, Labels, SelectorLabels,
    constants::{
        APP_KUBERNETES_IO_COMPONENT_KEY, APP_KUBERNETES_IO_INSTANCE_KEY,
        APP_KUBERNETES_IO_MANAGED_BY_KEY, APP_KUBERNETES_IO_MANAGED_BY_VALUE,
        APP_KUBERNETES_IO_NAME_KEY, APP_KUBERNETES_IO_NAME_VALUE, TOR_AGABANI_CO_UK_OWNED_BY_KEY,
        TOR_AGABANI_CO_UK_PART_OF_KEY,
    },
};
use crate::{
    Error, Result,
    kubernetes::{Readiness, readiness},
};

/// One of the operator's own kinds, which has a status and owns other resources.
pub(crate) trait Object: kube::ResourceExt<DynamicType = ()> {
    const APP_KUBERNETES_IO_COMPONENT_VALUE: &'static str;

    type Status: PartialEq + serde::Serialize;

    fn conditions(&self) -> &[Condition];

    fn delete_params(&self) -> DeleteParams {
        DeleteParams::default()
    }

    /// The generation that the status describes.
    fn observed_generation(&self) -> Option<i64>;

    fn patch_params(&self) -> PatchParams {
        PatchParams::apply(APP_KUBERNETES_IO_MANAGED_BY_VALUE).force()
    }

    fn patch_status(&self, status: &Self::Status) -> Patch<serde_json::Value> {
        Patch::Merge(serde_json::json!({
            "status": nullify_removed(serde_json::json!(status), &serde_json::json!(self.status()))
        }))
    }

    fn patch_status_params(&self) -> PatchParams {
        PatchParams::apply(APP_KUBERNETES_IO_MANAGED_BY_VALUE)
    }

    fn readiness(&self) -> Readiness {
        readiness(
            self.meta().generation,
            self.observed_generation(),
            self.conditions(),
        )
    }

    fn status(&self) -> Option<&Self::Status>;

    fn try_owner_reference(&self) -> Result<(String, String, OwnerReference)>
    where
        Self: KubernetesResource,
    {
        let uid = self.try_uid()?;
        Ok((
            TOR_AGABANI_CO_UK_OWNED_BY_KEY.into(),
            uid.into(),
            self.controller_owner_ref(&())
                .ok_or(Error::MissingObjectKey("uid"))?,
        ))
    }

    fn try_owned_list_params(&self) -> Result<ListParams>
    where
        Self: KubernetesResource,
    {
        Ok(ListParams::default().labels(&format!(
            "{TOR_AGABANI_CO_UK_OWNED_BY_KEY}={}",
            self.try_uid()?
        )))
    }

    fn try_labels(&self) -> Result<Labels>
    where
        Self: KubernetesResource,
    {
        Ok(BTreeMap::from([
            (
                APP_KUBERNETES_IO_COMPONENT_KEY.into(),
                Self::APP_KUBERNETES_IO_COMPONENT_VALUE.into(),
            ),
            (
                APP_KUBERNETES_IO_INSTANCE_KEY.into(),
                self.try_name()?.into(),
            ),
            (
                APP_KUBERNETES_IO_MANAGED_BY_KEY.into(),
                APP_KUBERNETES_IO_MANAGED_BY_VALUE.into(),
            ),
            (
                APP_KUBERNETES_IO_NAME_KEY.into(),
                APP_KUBERNETES_IO_NAME_VALUE.into(),
            ),
            (
                TOR_AGABANI_CO_UK_OWNED_BY_KEY.into(),
                self.try_uid()?.into(),
            ),
            (
                TOR_AGABANI_CO_UK_PART_OF_KEY.into(),
                if let Some(part_of) = self.labels().get(TOR_AGABANI_CO_UK_PART_OF_KEY) {
                    part_of.into()
                } else {
                    self.try_uid()?.into()
                },
            ),
        ])
        .into())
    }

    fn try_label_selector<O: Object>(&self) -> Result<String>
    where
        Self: KubernetesResource,
    {
        Ok(format!(
            "{APP_KUBERNETES_IO_COMPONENT_KEY}={},{TOR_AGABANI_CO_UK_PART_OF_KEY}={}",
            O::APP_KUBERNETES_IO_COMPONENT_VALUE,
            self.try_uid()?
        ))
    }

    fn try_selector_labels(&self) -> Result<SelectorLabels>
    where
        Self: KubernetesResource,
    {
        Ok(BTreeMap::from([
            (
                APP_KUBERNETES_IO_COMPONENT_KEY.into(),
                Self::APP_KUBERNETES_IO_COMPONENT_VALUE.into(),
            ),
            (
                APP_KUBERNETES_IO_INSTANCE_KEY.into(),
                self.try_name()?.into(),
            ),
            (
                APP_KUBERNETES_IO_NAME_KEY.into(),
                APP_KUBERNETES_IO_NAME_VALUE.into(),
            ),
        ])
        .into())
    }
}

fn nullify_removed(mut patch: serde_json::Value, stored: &serde_json::Value) -> serde_json::Value {
    if let (serde_json::Value::Object(patch), serde_json::Value::Object(stored)) =
        (&mut patch, stored)
    {
        for (key, stored) in stored {
            let value = match patch.remove(key) {
                Some(value) => nullify_removed(value, stored),
                None => serde_json::Value::Null,
            };
            patch.insert(key.clone(), value);
        }
    }
    patch
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn nullify_removed_missing_fields_returns_null_for_them() {
        // Arrange
        let stored = json!({
            "conditions": [{ "type": "Service" }, { "type": "Initialized" }],
            "hostname": "hostname",
            "replicas": 3,
            "summary": { "Initialized": "Initialized", "Service": "Ready" },
        });
        let patch = json!({
            "conditions": [{ "type": "Port" }, { "type": "Initialized" }],
            "replicas": 3,
            "summary": { "Initialized": "PortNotFound", "Port": "NotFound" },
        });

        // Act
        let actual = nullify_removed(patch, &stored);

        // Assert
        assert_eq!(
            actual,
            json!({
                "conditions": [{ "type": "Port" }, { "type": "Initialized" }],
                "hostname": null,
                "replicas": 3,
                "summary": { "Initialized": "PortNotFound", "Port": "NotFound", "Service": null },
            })
        );
    }

    #[test]
    fn nullify_removed_nothing_stored_returns_the_patch() {
        // Arrange
        let patch = json!({ "replicas": 3, "summary": { "Port": "NotFound" } });

        // Act
        let actual = nullify_removed(patch.clone(), &json!(null));

        // Assert
        assert_eq!(actual, patch);
    }
}
