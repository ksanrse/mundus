//! B is interrupted after it stores what A sent and before it saves its vector.
//! It comes back before C has delivered a newer edit to A. B's old copy must not
//! overwrite that edit. All edits are the product's local write operations.

use super::*;
use ::domain::sync_storage::SyncEntityReadPort;
use ::store::writer::SqliteWriter;

fn writer(storage: &TestStorage) -> SqliteWriter {
    SqliteWriter::open(storage.database.path().to_str().unwrap()).unwrap()
}

fn write_link(storage: &TestStorage, device: &str, id: &str, value: &str) {
    let link = ::domain::types::ObjectLink {
        id: id.into(),
        source_object_id: NOTE.into(),
        target_object_id: NOTE.into(),
        link_type: value.into(),
        created_at: "2026-09-08T00:00:00Z".into(),
    };
    writer(storage)
        .upsert_object_link(link, Some(device.into()))
        .expect("local link write");
}

fn delete_link(storage: &TestStorage, device: &str, id: &str) {
    writer(storage)
        .delete_object_link(id.into(), Some(device.into()))
        .expect("local link delete");
}

fn write_app(storage: &TestStorage, device: &str, id: &str, value: &str) {
    let mut data = tracked_app_entity(id, device, 1).data;
    data.insert("displayName".into(), value.into());
    data.insert("id".into(), id.into());
    let tracked_app = serde_json::from_value(serde_json::Value::Object(data)).unwrap();
    writer(storage)
        .apply_tracked_app_mutation(::store::tracked_app_mutation::TrackedAppMutation::Upsert(
            Box::new(::store::tracked_app_mutation::TrackedAppUpsert {
                tracked_app,
                device_id: device.into(),
            }),
        ))
        .unwrap_or_else(|_| panic!("local app write"));
}

/// The text field `value` of entity `id`, if the device still has the entity.
async fn holds(storage: &TestStorage, id: &str, value: &str) -> bool {
    let entities = storage.load_entities(&Default::default()).await.unwrap();
    entities
        .iter()
        .any(|entity| entity.id == id && entity.data.values().any(|v| v.as_str() == Some(value)))
}

type Write = fn(&TestStorage, &str, &str, &str);

/// `edit` is C's change to `x`; `value` of `None` means C deletes it.
async fn old_copy_returns_first(write: Write, edit: Option<&str>) {
    let pair = Pair::start().await;
    let (c, endpoint_c) = make_storage_with_identity("device-c").await;
    pair_storages(
        &pair.a,
        "device-a",
        &pair.endpoint_a,
        &c,
        "device-c",
        &endpoint_c,
    )
    .await;
    write(&pair.a, "device-a", "x", "Before");
    write(&pair.a, "device-a", "y", "Second");

    // Fails any vector save that covers `y`: B stores `x`, then is interrupted.
    pair.b.execute_sql(
        "CREATE TRIGGER interrupt BEFORE INSERT ON sync_kv
         WHEN NEW.key = 'lan_sync.version_vector' AND NEW.value LIKE '%\"y\"%'
         BEGIN SELECT RAISE(ABORT, 'interrupted'); END;",
    );
    let client = pair.connect_b();
    wait_until("B stores the first copy", async || {
        holds(&pair.b, "x", "Before").await
    })
    .await;
    client.stop_and_join().await;
    pair.b.execute_sql("DROP TRIGGER interrupt;");

    let client = pair.connect(&c, "device-c");
    wait_until("C has the originals", async || {
        holds(&c, "y", "Second").await && pair.a.snapshot_complete("device-c")
    })
    .await;
    client.stop_and_join().await;
    match edit {
        Some(value) => write(&c, "device-c", "x", value),
        None => delete_link(&c, "device-c", "x"),
    }

    // `z` follows `x` in B's snapshot, so A has seen B's `x` once `z` arrives.
    write(&pair.b, "device-b", "z", "Marker");
    let client = pair.connect_b();
    wait_until("A receives B's snapshot", async || {
        holds(&pair.a, "z", "Marker").await
    })
    .await;
    client.stop_and_join().await;

    let client = pair.connect(&c, "device-c");
    wait_until("A receives the change from C", async || match edit {
        Some(value) => holds(&pair.a, "x", value).await,
        None => !holds(&pair.a, "x", "Before").await,
    })
    .await;
    client.stop_and_join().await;
    pair.stop().await;
    c.shutdown().await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_edit_survives_an_old_copy_from_an_interrupted_peer() {
    old_copy_returns_first(write_link, Some("After")).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn link_delete_survives_an_old_copy_from_an_interrupted_peer() {
    old_copy_returns_first(write_link, None).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn tracked_app_edit_survives_an_old_copy_from_an_interrupted_peer() {
    old_copy_returns_first(write_app, Some("After")).await;
}
