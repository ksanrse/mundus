#![allow(clippy::unwrap_used)]

use kernel::canonical_types::definitions::canonical_type_registrations;

#[test]
fn definitions_are_the_registry_hash_authority() {
    assert_eq!(canonical_type_registrations().unwrap().len(), 11);
}
