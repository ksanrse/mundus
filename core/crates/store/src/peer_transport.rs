use std::collections::HashMap;

use rusqlite::Transaction;

use crate::device_registry::PEER_TRANSPORT_KINDS_KEY;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportKindPinError {
    Conflict,
    Unsupported(String),
    Storage(String),
}

/// Additively pin the transport family beside the existing opaque key map.
/// The key map remains authoritative for iroh compatibility; this companion
/// lets a future dispatcher reject a cross-transport identity change.
pub fn persist_transport_kind_pin(
    transaction: &Transaction<'_>,
    device_id: &str,
    transport_kind: &str,
) -> Result<(), TransportKindPinError> {
    if !matches!(transport_kind, "iroh" | "tailcat") {
        return Err(TransportKindPinError::Unsupported(
            transport_kind.to_owned(),
        ));
    }
    let raw = crate::sync_kv::get_sync_kv(transaction, PEER_TRANSPORT_KINDS_KEY)
        .map_err(TransportKindPinError::Storage)?;
    let mut kinds: HashMap<String, String> = raw
        .map(|raw| serde_json::from_str(&raw))
        .transpose()
        .map_err(|error| TransportKindPinError::Storage(error.to_string()))?
        .unwrap_or_default();
    if kinds
        .get(device_id)
        .is_some_and(|existing| existing != transport_kind)
    {
        return Err(TransportKindPinError::Conflict);
    }
    kinds.insert(device_id.to_owned(), transport_kind.to_owned());
    let encoded = serde_json::to_string(&kinds)
        .map_err(|error| TransportKindPinError::Storage(error.to_string()))?;
    crate::sync_kv::set_sync_kv(transaction, PEER_TRANSPORT_KINDS_KEY, &encoded)
        .map_err(TransportKindPinError::Storage)
}

#[cfg(test)]
mod tests {
    use super::{persist_transport_kind_pin, TransportKindPinError};
    use crate::device_registry::{PEER_TRANSPORT_KEYS_KEY, PEER_TRANSPORT_KINDS_KEY};
    use rusqlite::Connection;

    #[test]
    fn kind_pin_is_additive_and_does_not_change_the_key_map() {
        let mut connection = Connection::open_in_memory().expect("database opens");
        connection
            .execute_batch("CREATE TABLE sync_kv(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .expect("sync key-value schema initializes");
        let transaction = connection.transaction().expect("transaction opens");
        crate::device_registry::persist_transport_key_pin(&transaction, "peer-a", "key-a")
            .expect("key pin");

        persist_transport_kind_pin(&transaction, "peer-a", "iroh").expect("kind pin");
        persist_transport_kind_pin(&transaction, "peer-a", "iroh").expect("idempotent kind pin");

        assert_eq!(
            crate::sync_kv::get_sync_kv(&transaction, PEER_TRANSPORT_KEYS_KEY)
                .expect("key map reads")
                .as_deref(),
            Some(r#"{"peer-a":"key-a"}"#)
        );
        assert_eq!(
            crate::sync_kv::get_sync_kv(&transaction, PEER_TRANSPORT_KINDS_KEY)
                .expect("kind map reads")
                .as_deref(),
            Some(r#"{"peer-a":"iroh"}"#)
        );
    }

    #[test]
    fn kind_pin_refuses_transport_replacement() {
        let mut connection = Connection::open_in_memory().expect("database opens");
        connection
            .execute_batch("CREATE TABLE sync_kv(key TEXT PRIMARY KEY, value TEXT NOT NULL)")
            .expect("sync key-value schema initializes");
        let transaction = connection.transaction().expect("transaction opens");
        persist_transport_kind_pin(&transaction, "peer-a", "iroh").expect("first kind");

        assert_eq!(
            persist_transport_kind_pin(&transaction, "peer-a", "tailcat"),
            Err(TransportKindPinError::Conflict)
        );
        assert!(persist_transport_kind_pin(&transaction, "peer-b", "other").is_err());
    }
}
