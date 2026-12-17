//! Versioned WordPress mapping policies shared by importers and batch diagnostics.
//! Source identities remain location-scoped; dependencies never authorize synthetic mappings.

use serde::{Deserialize, Serialize};

/// Classify a check without treating missing prerequisite imports as valid source data.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValidationState {
    Ready,
    PendingPrerequisite,
    Invalid,
}

/// Policies embedded in the binary so release behavior cannot drift with the working directory.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MappingPolicies {
    pub version: u32,
    pub duplicate_username: String,
    pub duplicate_email: String,
    pub missing_mapping: String,
    pub changed_source: String,
    pub changed_fingerprint: String,
    pub dangling_target: String,
}

/// Load only the currently supported policy combination; unknown rules fail closed.
pub fn policies() -> Result<MappingPolicies, String> {
    let policy: MappingPolicies = toml::from_str(include_str!("../../../mapping-wp/policies.toml"))
        .map_err(|_| "invalid embedded mapping policies".to_string())?;
    if policy.version != 1
        || policy.duplicate_username != "error"
        || policy.duplicate_email != "allow"
        || policy.missing_mapping != "pending_prerequisite"
        || policy.changed_source != "separate_identity"
        || policy.changed_fingerprint != "error"
        || policy.dangling_target != "error"
    {
        return Err("unsupported mapping policy; no imports authorized".into());
    }
    Ok(policy)
}

/// Preserve the legacy diagnostic while tagging a missing prerequisite unambiguously.
pub fn blocked_dependency(kind: &str, id: u64) -> String {
    format!("[blocked_dependency] missing {kind} mapping for source ID {id}")
}

/// Classify aggregated importer errors conservatively: mixed failures stay invalid.
pub fn validation_state(error: &str) -> ValidationState {
    let mut dependency = false;
    for line in error.lines().filter(|line| !line.trim().is_empty()) {
        if line.contains("[blocked_dependency]") {
            dependency = true;
        } else if !(line.ends_with("failed validation after scanning all orders:")
            || (line.contains("order(s) failed validation after scanning all ")
                && line.ends_with(" orders:"))
            || (line.ends_with(" SEO entities failed preflight:")
                && line
                    .split_whitespace()
                    .next()
                    .is_some_and(|n| n.parse::<u64>().is_ok())))
        {
            return ValidationState::Invalid;
        }
    }
    if dependency {
        ValidationState::PendingPrerequisite
    } else {
        ValidationState::Invalid
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Duplicate emails are explicitly allowed while identity conflicts remain blocked.
    #[test]
    fn embedded_policies_match_approved_plan() {
        let rules = policies().unwrap();
        assert_eq!(rules.duplicate_email, "allow");
        assert_eq!(rules.duplicate_username, "error");
    }

    /// Multiple missing prerequisites differ from aggregates containing invalid data.
    #[test]
    fn classify_single_and_aggregated_errors() {
        assert_eq!(
            validation_state(&blocked_dependency("users", 1)),
            ValidationState::PendingPrerequisite
        );
        let orders = format!(
            "2 order(s) failed validation after scanning all 2 orders:\norder source ID 1: {}\norder source ID 2: {}",
            blocked_dependency("users", 1),
            blocked_dependency("products", 2)
        );
        assert_eq!(
            validation_state(&orders),
            ValidationState::PendingPrerequisite
        );
        assert_eq!(
            validation_state(&format!("{orders}\norder source ID 3: invalid price")),
            ValidationState::Invalid
        );
        assert_eq!(
            validation_state("missing users mapping for source ID 1"),
            ValidationState::Invalid
        );
        assert_eq!(validation_state(""), ValidationState::Invalid);
        assert_eq!(
            validation_state("user source ID 1: target username collision"),
            ValidationState::Invalid
        );
        assert_eq!(
            validation_state(&format!(
                "1 SEO entities failed preflight:\nSEO post source ID 1: {}",
                blocked_dependency("posts", 1)
            )),
            ValidationState::PendingPrerequisite
        );
    }
}
