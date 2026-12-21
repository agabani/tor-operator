use schemars::Schema;
use serde_json::{Map, Value};

/// Removes the descriptions inside a field of a Kubernetes type, keeping the field's own.
/// Kubernetes documents its types already, and repeating that in every CRD would take the chart
/// past the size Helm can install.
pub(crate) fn kubernetes_type(schema: &mut Schema) {
    if let Some(object) = schema.as_object_mut() {
        subschemas(object)
            .into_iter()
            .for_each(without_descriptions);
    }
}

fn subschemas(object: &mut Map<String, Value>) -> Vec<&mut Value> {
    let mut subschemas = Vec::new();
    for (key, value) in object {
        match key.as_str() {
            "additionalProperties" | "items" | "not" => subschemas.push(value),
            "allOf" | "anyOf" | "oneOf" => {
                subschemas.extend(value.as_array_mut().into_iter().flatten());
            }
            "patternProperties" | "properties" => {
                subschemas.extend(value.as_object_mut().into_iter().flat_map(Map::values_mut));
            }
            _ => {}
        }
    }
    subschemas
}

fn without_descriptions(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    object.remove("description");
    subschemas(object)
        .into_iter()
        .for_each(without_descriptions);
}

#[cfg(test)]
mod tests {
    use schemars::json_schema;

    use super::*;

    #[test]
    fn kubernetes_type_nested_descriptions_returns_them_removed() {
        // Arrange
        let mut actual = json_schema!({
            "additionalProperties": {"description": "a"},
            "anyOf": [{"description": "b"}],
            "items": {"description": "c", "properties": {"d": {"description": "d"}}},
            "not": {"description": "e"},
            "patternProperties": {"^f": {"description": "f"}},
        });

        // Act
        kubernetes_type(&mut actual);

        // Assert
        assert_eq!(
            actual,
            json_schema!({
                "additionalProperties": {},
                "anyOf": [{}],
                "items": {"properties": {"d": {}}},
                "not": {},
                "patternProperties": {"^f": {}},
            })
        );
    }

    #[test]
    fn kubernetes_type_own_description_returns_it_kept() {
        // Arrange
        let mut actual = json_schema!({"description": "own", "type": "object"});

        // Act
        kubernetes_type(&mut actual);

        // Assert
        assert_eq!(
            actual,
            json_schema!({"description": "own", "type": "object"})
        );
    }

    #[test]
    fn kubernetes_type_property_named_description_returns_it_kept() {
        // Arrange
        let mut actual = json_schema!({
            "properties": {"description": {"description": "text", "type": "string"}},
        });

        // Act
        kubernetes_type(&mut actual);

        // Assert
        assert_eq!(
            actual,
            json_schema!({"properties": {"description": {"type": "string"}}})
        );
    }
}
