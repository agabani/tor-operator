use k8s_openapi::api::core::v1::Container;

/// The image of a container the operator adds to a pod.
pub struct ImageConfig {
    pub pull_policy: String,
    pub uri: String,
}

/// Sets the image and pull policy that the customer didn't.
pub(crate) fn default_image(container: &mut Container, image: &ImageConfig) {
    container.image.get_or_insert_with(|| image.uri.clone());
    container
        .image_pull_policy
        .get_or_insert_with(|| image.pull_policy.clone());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image() -> ImageConfig {
        ImageConfig {
            pull_policy: "IfNotPresent".into(),
            uri: "operator:tag".into(),
        }
    }

    #[test]
    fn default_image_customer_image_returns_kept() {
        // Arrange
        let customer = Container {
            image: Some("customer:tag".into()),
            image_pull_policy: Some("Always".into()),
            ..Default::default()
        };
        let mut actual = customer.clone();

        // Act
        default_image(&mut actual, &image());

        // Assert
        assert_eq!(actual, customer);
    }

    #[test]
    fn default_image_unset_returns_the_operators() {
        // Arrange
        let mut actual = Container::default();

        // Act
        default_image(&mut actual, &image());

        // Assert
        assert_eq!(
            actual,
            Container {
                image: Some("operator:tag".into()),
                image_pull_policy: Some("IfNotPresent".into()),
                ..Default::default()
            }
        );
    }
}
