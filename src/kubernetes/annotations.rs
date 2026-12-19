use std::{borrow::Cow, collections::BTreeMap, ops::Deref};

use super::Annotation;

#[derive(Default, Clone)]
pub struct Annotations(BTreeMap<String, String>);

impl Annotations {
    pub fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn add<'a, A>(mut self, annotation: &'a A) -> Self
    where
        A: Annotation<'a>,
        &'a A: 'a + Into<Cow<'a, str>>,
    {
        let (key, value) = annotation.to_tuple();
        self.0.insert(key, value);
        self
    }

    pub fn add_opt<'a, A>(mut self, annotation: Option<&'a A>) -> Self
    where
        A: Annotation<'a>,
        &'a A: 'a + Into<Cow<'a, str>>,
    {
        if let Some((key, value)) = annotation.map(Annotation::to_tuple) {
            self.0.insert(key, value);
        }
        self
    }

    /// Adds the entries of `other` that this does not already have.
    #[must_use]
    pub fn append_reverse(mut self, other: Option<&BTreeMap<String, String>>) -> Self {
        for (key, value) in other.into_iter().flatten() {
            self.0.entry(key.clone()).or_insert_with(|| value.clone());
        }
        self
    }
}

impl Deref for Annotations {
    type Target = BTreeMap<String, String>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<BTreeMap<String, String>> for Annotations {
    fn from(value: BTreeMap<String, String>) -> Self {
        Self(value)
    }
}

impl From<Annotations> for BTreeMap<String, String> {
    fn from(value: Annotations) -> Self {
        value.0
    }
}

impl From<&Annotations> for BTreeMap<String, String> {
    fn from(value: &Annotations) -> Self {
        value.0.clone()
    }
}
