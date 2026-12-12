//! Account contract and disposable MariaDB HTTP tests for ownership, redaction and privilege guards.
use super::*;
use serde_json::json;

/// Explicit nulls remain distinct from omitted fields, and protected profile fields are rejected.
#[test]
fn profile_patch_rejects_mass_assignment() {
    assert!(repository::fields(json!({"password_hash":"x"}), repository::PROFILE, false).is_err());
    assert!(repository::fields(json!({"customer_code":"x"}), repository::PROFILE, false).is_err());
    let fields =
        repository::fields(json!({"first_name":null}), repository::PROFILE, false).unwrap();
    assert!(fields["first_name"].is_null());
    assert!(!fields.contains_key("last_name"));
    assert!(
        repository::fields(
            json!({"date_of_birth":"2026-99-01"}),
            repository::PROFILE,
            false
        )
        .is_err()
    );
    assert!(repository::fields(json!({"avatar_media_id":12}), repository::PROFILE, false).is_err());
}

/// Pagination and new-password policy reject unbounded input before database or Argon2 work.
#[test]
fn bounded_requests() {
    assert!(
        dto::Pagination {
            page: Some(0),
            per_page: None
        }
        .bounds()
        .is_err()
    );
    assert!(
        dto::Pagination {
            page: None,
            per_page: Some(101)
        }
        .bounds()
        .is_err()
    );
    assert!(service::password_policy("short").is_err());
    assert!(service::password_policy("safe_long_password_123").is_ok());
}
