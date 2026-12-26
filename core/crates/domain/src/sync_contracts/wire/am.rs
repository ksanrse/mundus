use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const AM_BATCH_DIGEST_DOMAIN: &[u8] = b"ark-am-batch-v1\0";
pub const AM_CHANGE_DIGEST_DOMAIN: &[u8] = b"ark-am-change-v1\0";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AmDocKey {
    pub family: String,
    pub entity_type: String,
    pub entity_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmDocHeads {
    pub doc_key: AmDocKey,
    pub type_version: String,
    pub schema_hash: String,
    pub heads: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AmChangeChunk {
    pub index: u32,
    pub total: u32,
    pub change_digest: String,
}

/// Computes the domain-separated SHA-256 digest for an `am_changes` batch:
/// `sha256("ark-am-batch-v1\0" || canonical(heads) || changes)`.
pub fn compute_am_batch_digest(
    base_heads: &[String],
    through_heads: &[String],
    changes: &[String],
) -> String {
    let mut base_sorted = base_heads.to_vec();
    base_sorted.sort();
    let mut through_sorted = through_heads.to_vec();
    through_sorted.sort();

    let mut hasher = Sha256::new();
    hasher.update(AM_BATCH_DIGEST_DOMAIN);
    for h in &base_sorted {
        hasher.update((h.len() as u32).to_be_bytes());
        hasher.update(h.as_bytes());
    }
    hasher.update([0xff_u8]);
    for h in &through_sorted {
        hasher.update((h.len() as u32).to_be_bytes());
        hasher.update(h.as_bytes());
    }
    hasher.update([0xff_u8]);
    for c in changes {
        hasher.update((c.len() as u32).to_be_bytes());
        hasher.update(c.as_bytes());
    }
    format!("sha256:{:x}", hasher.finalize())
}

/// Computes the domain-separated SHA-256 digest for a complete raw Automerge
/// change (used to verify reassembled chunked >1 MiB transfers).
pub fn compute_am_change_digest(raw_change_bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(AM_CHANGE_DIGEST_DOMAIN);
    hasher.update(raw_change_bytes);
    format!("sha256:{:x}", hasher.finalize())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_contracts::wire::{deserialize_message, serialize_message, LanSyncMessage};

    #[test]
    fn am_wire_variants_round_trip_snake_case() {
        let doc_key = AmDocKey {
            family: "object".into(),
            entity_type: "object".into(),
            entity_id: "tag-1".into(),
        };
        let hello = LanSyncMessage::AmHello {
            doc_keys: vec![AmDocHeads {
                doc_key: doc_key.clone(),
                type_version: "0.1.0".into(),
                schema_hash: "sha256:abc".into(),
                heads: vec!["aGVsbG8".into()],
            }],
        };
        let raw_hello = serialize_message(&hello);
        assert!(raw_hello.contains("\"type\":\"am_hello\""));
        assert_eq!(deserialize_message(&raw_hello), Some(hello));

        let digest = compute_am_batch_digest(
            &["h1".into()],
            &["h2".into(), "h3".into()],
            &["Y2hhbmdl".into()],
        );
        let changes = LanSyncMessage::AmChanges {
            doc_key: doc_key.clone(),
            type_version: "0.1.0".into(),
            schema_hash: "sha256:abc".into(),
            base_heads: vec!["h1".into()],
            through_heads: vec!["h3".into(), "h2".into()],
            changes: vec!["Y2hhbmdl".into()],
            digest: digest.clone(),
            is_last: true,
            chunk: Some(AmChangeChunk {
                index: 0,
                total: 2,
                change_digest: compute_am_change_digest(b"raw-change"),
            }),
        };
        let raw_changes = serialize_message(&changes);
        assert!(raw_changes.contains("\"type\":\"am_changes\""));
        assert_eq!(deserialize_message(&raw_changes), Some(changes));

        let ack = LanSyncMessage::AmAck {
            doc_key,
            through_heads: vec!["h2".into(), "h3".into()],
            applied: true,
            batch_digest: digest,
        };
        let raw_ack = serialize_message(&ack);
        assert!(raw_ack.contains("\"type\":\"am_ack\""));
        assert_eq!(deserialize_message(&raw_ack), Some(ack));
    }

    #[test]
    fn batch_digest_is_canonical_over_head_order() {
        let d1 = compute_am_batch_digest(
            &["b".into(), "a".into()],
            &["y".into(), "x".into()],
            &["c1".into()],
        );
        let d2 = compute_am_batch_digest(
            &["a".into(), "b".into()],
            &["x".into(), "y".into()],
            &["c1".into()],
        );
        assert_eq!(d1, d2);
        assert!(d1.starts_with("sha256:"));
    }
}
