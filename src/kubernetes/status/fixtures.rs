use k8s_openapi::{
    apimachinery::pkg::apis::meta::v1::{Condition, Time},
    jiff::Timestamp,
};

/// A condition set by generation 1, one second after the epoch.
pub(crate) fn condition(type_: &str, status: &str, reason: &str, message: &str) -> Condition {
    Condition {
        last_transition_time: Time(Timestamp::from_second(1).unwrap()),
        message: message.into(),
        observed_generation: Some(1),
        reason: reason.into(),
        status: status.into(),
        type_: type_.into(),
    }
}
