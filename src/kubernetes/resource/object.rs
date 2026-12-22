use std::collections::BTreeMap;

use k8s_openapi::apimachinery::pkg::apis::meta::v1::{Condition, OwnerReference};
use kube::api::{ListParams, Patch, PatchParams};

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

    /// The generation that the status describes.
    fn observed_generation(&self) -> Option<i64>;

    fn patch_params(&self) -> PatchParams {
        PatchParams::apply(APP_KUBERNETES_IO_MANAGED_BY_VALUE).force()
    }

    fn patch_status(&self, status: &Self::Status) -> Patch<serde_json::Value> {
        Patch::Merge(serde_json::json!({
            "status": status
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
            (TOR_AGABANI_CO_UK_PART_OF_KEY.into(), self.try_part_of()?),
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

    /// The uid of the object of this operator that controls this one, such as the `TorIngress` of
    /// an `OnionService`, or else this one's own. Not a label, which anyone who can change this
    /// could set to join another's pods.
    fn try_part_of(&self) -> Result<String>
    where
        Self: KubernetesResource,
    {
        let prefix = format!("{}/", Self::group(&()));
        if let Some(owner) = self
            .owner_references()
            .iter()
            .find(|owner| owner.controller == Some(true) && owner.api_version.starts_with(&prefix))
        {
            return Ok(owner.uid.clone());
        }
        Ok(self.try_uid()?.into())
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

#[cfg(test)]
mod tests {
    use kube::core::ObjectMeta;

    use super::*;
    use crate::controllers::onion_service::OnionService;

    fn onion_service(owner_references: Vec<OwnerReference>) -> OnionService {
        OnionService {
            metadata: ObjectMeta {
                name: Some("web".into()),
                owner_references: Some(owner_references),
                uid: Some("service-uid".into()),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    #[test]
    fn try_label_selector_returns_part_of_its_uid() {
        // Arrange
        let object = onion_service(vec![]);

        // Act
        let actual = object.try_label_selector::<OnionService>().unwrap();

        // Assert
        assert_eq!(
            actual,
            "app.kubernetes.io/component=onion-service,tor.agabani.co.uk/part-of=service-uid"
        );
    }

    #[test]
    fn try_labels_controlled_by_another_kind_returns_part_of_its_uid() {
        // Arrange
        let object = onion_service(vec![OwnerReference {
            api_version: "apps/v1".into(),
            controller: Some(true),
            uid: "deployment-uid".into(),
            ..Default::default()
        }]);

        // Act
        let actual = BTreeMap::from(object.try_labels().unwrap());

        // Assert
        assert_eq!(
            actual
                .get(TOR_AGABANI_CO_UK_PART_OF_KEY)
                .map(String::as_str),
            Some("service-uid")
        );
    }

    #[test]
    fn try_labels_controlled_by_tor_ingress_returns_part_of_its_uid() {
        // Arrange
        let object = onion_service(vec![OwnerReference {
            api_version: "tor.agabani.co.uk/v1".into(),
            controller: Some(true),
            uid: "ingress-uid".into(),
            ..Default::default()
        }]);

        // Act
        let actual = BTreeMap::from(object.try_labels().unwrap());

        // Assert
        assert_eq!(
            actual
                .get(TOR_AGABANI_CO_UK_PART_OF_KEY)
                .map(String::as_str),
            Some("ingress-uid")
        );
    }

    #[test]
    fn try_labels_owned_but_not_controlled_returns_part_of_its_uid() {
        // Arrange
        let object = onion_service(vec![OwnerReference {
            api_version: "tor.agabani.co.uk/v1".into(),
            uid: "ingress-uid".into(),
            ..Default::default()
        }]);

        // Act
        let actual = BTreeMap::from(object.try_labels().unwrap());

        // Assert
        assert_eq!(
            actual
                .get(TOR_AGABANI_CO_UK_PART_OF_KEY)
                .map(String::as_str),
            Some("service-uid")
        );
    }

    #[test]
    fn try_labels_part_of_label_returns_part_of_its_own_uid() {
        // Arrange
        let mut object = onion_service(vec![]);
        object.metadata.labels = Some(BTreeMap::from([(
            TOR_AGABANI_CO_UK_PART_OF_KEY.into(),
            "other-uid".into(),
        )]));

        // Act
        let actual = BTreeMap::from(object.try_labels().unwrap());

        // Assert
        assert_eq!(
            actual
                .get(TOR_AGABANI_CO_UK_PART_OF_KEY)
                .map(String::as_str),
            Some("service-uid")
        );
    }

    #[test]
    fn try_owner_reference_returns_controller() {
        // Arrange
        let object = onion_service(vec![]);

        // Act
        let (_, _, actual) = object.try_owner_reference().unwrap();

        // Assert
        assert_eq!(actual.controller, Some(true));
    }

    #[test]
    fn try_selector_labels_returns_component_instance_and_name() {
        // Arrange
        let object = onion_service(Vec::new());

        // Act
        let actual = object.try_selector_labels().unwrap();

        // Assert
        assert_eq!(
            BTreeMap::from(actual),
            BTreeMap::from([
                (
                    "app.kubernetes.io/component".to_string(),
                    "onion-service".to_string()
                ),
                ("app.kubernetes.io/instance".to_string(), "web".to_string()),
                ("app.kubernetes.io/name".to_string(), "tor".to_string()),
            ])
        );
    }
}
