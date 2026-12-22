// Local zbus 6 port (tests added); see PATCHES.md.
//!
//! Error utilities
//!

use secret_service::Error as ServiceError;

use keyring_core::error::Error;

/// Map underlying secret-service errors to keyring errors with
/// appropriate annotation.
pub fn decode_error(err: ServiceError) -> Error {
    match err {
        ServiceError::Locked => no_access(err),
        ServiceError::NoResult => no_access(err),
        ServiceError::Prompt => no_access(err),
        _ => platform_failure(err),
    }
}

pub fn empty_target() -> Error {
    Error::Invalid("target".to_string(), "cannot be empty".to_string())
}

pub fn platform_failure(err: ServiceError) -> Error {
    Error::PlatformFailure(wrap(err))
}

fn no_access(err: ServiceError) -> Error {
    Error::NoStorageAccess(wrap(err))
}

fn wrap(err: ServiceError) -> Box<dyn std::error::Error + Send + Sync> {
    Box::new(err)
}

// These tests need no Secret Service: the rest of this crate's tests (`tests.rs`) talk to one.
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_locked_missing_or_dismissed_target_is_no_storage_access() {
        for error in [
            ServiceError::Locked,
            ServiceError::NoResult,
            ServiceError::Prompt,
        ] {
            assert!(matches!(decode_error(error), Error::NoStorageAccess(_)));
        }
    }

    #[test]
    fn every_other_secret_service_error_is_a_platform_failure() {
        for error in [
            ServiceError::Unavailable,
            ServiceError::PromptDisconnected,
            ServiceError::Crypto("test"),
            ServiceError::Zbus(zbus::Error::Unsupported),
        ] {
            assert!(matches!(decode_error(error), Error::PlatformFailure(_)));
        }
    }

    #[test]
    fn a_store_configuration_is_refused_before_any_connection_is_made() {
        let configuration = std::collections::HashMap::from([("anything", "anything")]);
        assert!(matches!(
            crate::Store::new_with_configuration(&configuration),
            Err(Error::NotSupportedByStore(_))
        ));
    }
}
