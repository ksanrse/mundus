//! Receipt identity for authenticated entity deliveries.
//!
//! The inbox receipt key must cover every field that distinguishes two
//! deliveries of the same entity revision. Sequenced usage entities are
//! served one copy per usage-log ref: every copy shares the entity hlc but
//! carries its own origin device and sequence, so for those entities the
//! origin pair joins the identity and each copy receipts under its own key.
//! Anything else — including usage copies that arrive without a complete
//! origin pair — keeps the legacy key byte for byte, so receipts written by
//! older versions stay valid and re-deliveries keep deduplicating.

use sha2::{Digest, Sha256};

use crate::types::{is_sequenced_usage_entity, SyncEntity};

/// Stable identity for the durable receipt of one authenticated entity
/// revision. Length-prefixing keeps component boundaries unambiguous.
pub fn entity_inbox_message_id(peer_device_id: &str, entity: &SyncEntity) -> String {
    if let Some(key) = origin_aware_key(peer_device_id, entity) {
        return key;
    }
    legacy_key(peer_device_id, entity)
}

/// The origin-aware key, only for sequenced usage entities that carry a
/// complete origin pair. A partial pair is treated as absent: the copy
/// falls back to the legacy key instead of inventing an identity.
fn origin_aware_key(peer_device_id: &str, entity: &SyncEntity) -> Option<String> {
    if !is_sequenced_usage_entity(&entity.entity_type) {
        return None;
    }
    let (Some(origin_device_id), Some(origin_seq)) = (&entity.origin_device_id, entity.origin_seq)
    else {
        return None;
    };
    let origin_seq = origin_seq.to_string();
    let mut hasher = Sha256::new();
    for component in [
        "entity-inbox-v2",
        peer_device_id,
        entity.entity_type.as_str(),
        entity.id.as_str(),
        entity.hlc.as_str(),
        origin_device_id.as_str(),
        origin_seq.as_str(),
    ] {
        push_component(&mut hasher, component);
    }
    Some(format!("entity:v2:{:x}", hasher.finalize()))
}

/// The pre-origin key format. Kept byte-identical on purpose: receipts
/// persisted by older versions are still honored for these deliveries.
fn legacy_key(peer_device_id: &str, entity: &SyncEntity) -> String {
    let mut hasher = Sha256::new();
    for component in [
        peer_device_id,
        entity.entity_type.as_str(),
        entity.id.as_str(),
        entity.hlc.as_str(),
    ] {
        push_component(&mut hasher, component);
    }
    format!("entity:{:x}", hasher.finalize())
}

fn push_component(hasher: &mut Sha256, component: &str) {
    hasher.update((component.len() as u64).to_be_bytes());
    hasher.update(component.as_bytes());
}

#[cfg(test)]
mod tests {
    use super::entity_inbox_message_id;
    use crate::types::SyncEntity;

    fn entity(entity_type: &str, id: &str, hlc: &str) -> SyncEntity {
        SyncEntity {
            entity_type: entity_type.into(),
            id: id.into(),
            data: serde_json::Map::new(),
            hlc: hlc.into(),
            deleted: None,
            origin_device_id: None,
            origin_seq: None,
        }
    }

    fn usage_day(id: &str, hlc: &str, device: Option<&str>, seq: Option<u64>) -> SyncEntity {
        SyncEntity {
            origin_device_id: device.map(str::to_owned),
            origin_seq: seq,
            ..entity("usage_day", id, hlc)
        }
    }

    #[test]
    fn legacy_key_is_preserved_byte_for_byte() {
        // The exact key an older version persisted for this delivery.
        assert_eq!(
            entity_inbox_message_id("peer", &entity("object", "id-1", "hlc-1")),
            "entity:39e1e96a889887856dd2ac05c363cffc1ba5ce7af69dec35ea188b685313d914"
        );
        assert_eq!(
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", None, None)),
            "entity:305d11b2d6de2263043c67fa23b8ea652983993a39ff8a3e5533cc534f3c322a"
        );
        // Component boundaries stay unambiguous.
        assert_ne!(
            entity_inbox_message_id("peer", &entity("object", "id-1", "hlc-1")),
            entity_inbox_message_id("peer", &entity("obj", "ectid-1", "hlc-1"))
        );
    }

    #[test]
    fn origin_pair_is_ignored_outside_sequenced_usage() {
        let plain = entity("object", "id-1", "hlc-1");
        let with_origin = SyncEntity {
            origin_device_id: Some("peer".into()),
            origin_seq: Some(7),
            ..plain.clone()
        };
        assert_eq!(
            entity_inbox_message_id("peer", &plain),
            entity_inbox_message_id("peer", &with_origin)
        );
    }

    #[test]
    fn a_partial_origin_pair_falls_back_to_the_legacy_key() {
        let legacy = entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", None, None));
        assert_eq!(
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", Some("peer"), None)),
            legacy
        );
        assert_eq!(
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", None, Some(1))),
            legacy
        );
    }

    #[test]
    fn every_origin_seq_gets_its_own_receipt_key() {
        let first =
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", Some("peer"), Some(1)));
        assert_eq!(
            first,
            "entity:v2:c30503632919a2f1bd9a764507d4bc6e65135c7a846100019cda3a2b5781fa9f"
        );
        let second =
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", Some("peer"), Some(2)));
        assert_eq!(
            second,
            "entity:v2:d19a7a356dbeb519b7c88736a7aa4cc33862b0fb773d5a55a474573e667508d8"
        );
        assert_ne!(first, second);
        let other_device =
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", Some("other"), Some(1)));
        assert_eq!(
            other_device,
            "entity:v2:31a10b5e486b957105bf4b8ec19f3845c0c82eb8d8017a4679250636ca5ce030"
        );
        assert_ne!(first, other_device);
        // Same delivery, same key: re-delivery deduplicates.
        assert_eq!(
            first,
            entity_inbox_message_id("peer", &usage_day("day-1", "hlc-1", Some("peer"), Some(1)))
        );
    }
}
