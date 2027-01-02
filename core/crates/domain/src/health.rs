//! Vendor-neutral vocabularies shared across health objects, metrics, and connectors.

/// Canonical `core.workout` `props.activity` values enforced at connector boundaries.
pub const CANONICAL_WORKOUT_ACTIVITIES: &[&str] = &[
    "run",
    "walk",
    "hike",
    "cycle",
    "swim",
    "strength",
    "cross-trainer",
    "crossfit",
    "hiit",
    "rowing",
    "yoga",
    "pilates",
    "dance",
    "ski",
    "snowboard",
    "skate",
    "climb",
    "boxing",
    "martial-arts",
    "tennis",
    "badminton",
    "basketball",
    "football",
    "volleyball",
    "golf",
    "triathlon",
    "stretching",
    "meditation",
    "other",
];

/// Returns true when `activity` is a member of [`CANONICAL_WORKOUT_ACTIVITIES`].
pub fn is_canonical_workout_activity(activity: &str) -> bool {
    CANONICAL_WORKOUT_ACTIVITIES.contains(&activity)
}

/// Canonical `source_devices.device_kind` values.
pub const CANONICAL_DEVICE_KINDS: &[&str] = &[
    "watch",
    "band",
    "ring",
    "phone",
    "scale",
    "bp_monitor",
    "chest_strap",
    "cgm",
    "app",
    "unknown",
];

/// Returns true when `kind` is a member of [`CANONICAL_DEVICE_KINDS`].
pub fn is_canonical_device_kind(kind: &str) -> bool {
    CANONICAL_DEVICE_KINDS.contains(&kind)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_vocabularies_accept_known_and_reject_vendor_values() {
        assert!(is_canonical_workout_activity("run"));
        assert!(is_canonical_workout_activity("martial-arts"));
        assert!(is_canonical_workout_activity("other"));
        assert!(!is_canonical_workout_activity("RUNNING"));
        assert!(!is_canonical_workout_activity("outdoor_running"));

        assert!(is_canonical_device_kind("watch"));
        assert!(is_canonical_device_kind("bp_monitor"));
        assert!(is_canonical_device_kind("unknown"));
        assert!(!is_canonical_device_kind("smartwatch"));
    }
}
