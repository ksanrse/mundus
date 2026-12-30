//! How much work a file exchange costs: reads of every object, downloads and
//! announcements.

use std::time::Instant;

use ::domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};
use ::domain::sync_storage::{ContentFileReceipt, CONTENT_FILE_GRANT_TTL};
use ::sync::content_file_exchange::ContentFileExchange;

use super::*;

/// Accepts a policy on `holder` that sends `peer` tasks only.
async fn withhold_notes(holder: &Device, peer: &str) {
    let tasks_only = SyncProfile {
        profile_id: "tasks-only".into(),
        device_id: peer.into(),
        revision: 1,
        name: "tasks only".into(),
        active: true,
        rules: vec![SyncProfileRule {
            resource_kind: "type".into(),
            resource_id: "core.task".into(),
            mode: ::domain::selective_sync::SyncMode::Full,
            filter: ::domain::selective_sync::FilterV1::match_all(),
        }],
    };
    holder
        .storage
        .accept_peer_sync_policy(peer, 1, &tasks_only.digest(), true, &tasks_only.rules)
        .await
        .unwrap();
}

fn requested(message: Option<LanSyncMessage>) -> Option<String> {
    match message {
        Some(LanSyncMessage::ContentFile {
            frame: ContentFileFrame::Request { sha256, .. },
        }) => Some(sha256),
        _ => None,
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn text_without_links_never_reads_every_object_again() {
    let a = Device::new("device-a").await;
    let storage = a.storage.arc();
    let mut exchange = ContentFileExchange::default();
    a.note("first", 1, None).await;
    assert!(exchange.poll(storage.as_ref()).await.is_none());
    assert_eq!(exchange.full_scans(), 1);
    for counter in 2..6 {
        a.note("typed", counter, None).await;
        assert!(exchange.poll(storage.as_ref()).await.is_none());
    }
    let absent = ContentHash::parse(&"a".repeat(64)).unwrap();
    a.note("typed", 6, Some(&absent)).await;
    let request = exchange.poll(storage.as_ref()).await;
    assert_eq!(requested(request), Some(absent.to_string()));
    assert_eq!(exchange.full_scans(), 1);
    // A download under way holds its file open.
    drop(exchange);
    close([a]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_large_file_is_checked_once_until_the_policy_or_time_changes() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    let hash = a.put(7, 16 * 1024 * 1024);
    a.note("large", 1, Some(&hash)).await;
    let storage = a.storage.arc();
    let mut exchange = ContentFileExchange::default();
    let start = Instant::now();
    a.storage.set_clock_for_test(start);
    let part = |part: u64| ContentFileFrame::Request {
        sha256: hash.to_string(),
        offset: part * 256 * 1024,
    };
    let chunk_of = |reply| {
        matches!(
            reply,
            Some(LanSyncMessage::ContentFile {
                frame: ContentFileFrame::Chunk { .. }
            })
        )
    };
    for index in 0..64 {
        let reply = exchange.handle(storage.as_ref(), b.id, part(index)).await;
        assert!(chunk_of(reply));
    }
    assert_eq!(exchange.permission_checks(), 1);

    let almost = CONTENT_FILE_GRANT_TTL - Duration::from_nanos(1);
    a.storage.set_clock_for_test(start + almost);
    assert!(chunk_of(
        exchange.handle(storage.as_ref(), b.id, part(1)).await
    ));
    assert_eq!(exchange.permission_checks(), 1);
    a.storage.set_clock_for_test(start + CONTENT_FILE_GRANT_TTL);
    assert!(chunk_of(
        exchange.handle(storage.as_ref(), b.id, part(2)).await
    ));
    assert_eq!(exchange.permission_checks(), 2);

    withhold_notes(&a, b.id).await;
    let reply = exchange.handle(storage.as_ref(), b.id, part(3)).await;
    assert!(matches!(
        reply,
        Some(LanSyncMessage::ContentFile {
            frame: ContentFileFrame::Unavailable { .. }
        })
    ));
    // A download under way holds its file open.
    drop(exchange);
    close([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_policy_change_stops_a_transfer_under_way() {
    let (a, b) = (Device::new("device-a").await, Device::new("device-b").await);
    a.pair(&b).await;
    // Sixteen parts take less than the time a grant stands for.
    let hash = a.put(8, 4 * 1024 * 1024);
    a.note("revoked", 1, Some(&hash)).await;
    let (server, upstream) = a.serve().await;
    let (port, log) = proxy(upstream, |text| {
        if text.contains("\"kind\":\"chunk\"") {
            Pass::Delay(text)
        } else {
            Pass::Forward(text)
        }
    })
    .await;
    let client = b.connect(&a, port);

    until("two chunks", || {
        frames(&log.lock().unwrap(), "chunk").count() >= 2
    })
    .await;
    withhold_notes(&a, b.id).await;
    until("a refusal", || {
        frames(&log.lock().unwrap(), "unavailable").count() > 0
    })
    .await;
    assert!(frames(&log.lock().unwrap(), "chunk").count() < 16);
    assert!(!b.has(&hash));
    client.stop_and_join().await;
    server.stop().await;
    close([a, b]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_two_peers_offer_is_downloaded_and_announced_once() {
    let mut events = kernel::events::subscribe();
    let (a, b, c) = (
        Device::new("device-a").await,
        Device::new("device-b").await,
        Device::new("device-c").await,
    );
    b.pair(&a).await;
    b.pair(&c).await;
    let hash = a.put(9, 700_000);
    assert_eq!(c.put(9, 700_000), hash);
    a.note("from-a", 1, Some(&hash)).await;
    c.note("from-c", 2, Some(&hash)).await;
    let (first_server, first_port) = a.serve().await;
    let (second_server, second_port) = c.serve().await;
    let slow = |text: String| {
        if text.contains("\"kind\":\"chunk\"") {
            Pass::Delay(text)
        } else {
            Pass::Forward(text)
        }
    };
    let (first_port, first_log) = proxy(first_port, slow).await;
    let (second_port, second_log) = proxy(second_port, slow).await;
    let first = b.connect(&a, first_port);
    let second = b.connect(&c, second_port);

    until("the file", || b.has(&hash)).await;
    // Longer than the wait of the connection that found the file taken.
    tokio::time::sleep(Duration::from_secs(7)).await;
    let chunks = [&first_log, &second_log]
        .map(|log| frames(&log.lock().unwrap(), "chunk").count())
        .iter()
        .sum::<usize>();
    assert_eq!(chunks, 3);
    let mut announced = 0;
    while let Ok(event) = events.try_recv() {
        announced += usize::from(event["sha256"] == hash.as_str());
    }
    assert_eq!(announced, 1);
    first.stop_and_join().await;
    second.stop_and_join().await;
    first_server.stop().await;
    second_server.stop().await;
    close([a, b, c]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_file_stored_meanwhile_is_neither_requested_nor_announced() {
    let mut events = kernel::events::subscribe();
    let a = Device::new("device-a").await;
    let bytes = b"uploaded while it was coming from a peer";
    let mut sent = a.storage.files().begin().unwrap();
    sent.write(bytes).unwrap();
    let hash = sent.commit().unwrap().hash;
    std::fs::remove_file(a.storage.files().path(&hash)).unwrap();
    let receipt = a.storage.receive_content_file(hash.as_str()).await.unwrap();
    let ContentFileReceipt::Start(mut incoming) = receipt else {
        panic!("an absent file is received");
    };
    let mut upload = a.storage.files().begin().unwrap();
    upload.write(bytes).unwrap();
    upload.commit().unwrap();
    incoming.write(bytes).unwrap();
    incoming.commit().unwrap();

    assert!(matches!(
        a.storage.receive_content_file(hash.as_str()).await.unwrap(),
        ContentFileReceipt::Present
    ));
    while let Ok(event) = events.try_recv() {
        assert_ne!(event["sha256"], hash.as_str());
    }
    close([a]).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn one_download_of_a_file_is_under_way_at_a_time() {
    let a = Device::new("device-a").await;
    let hash = "b".repeat(64);
    let receive = || a.storage.receive_content_file(&hash);
    let first = receive().await.unwrap();
    assert!(matches!(first, ContentFileReceipt::Start(_)));
    assert!(matches!(receive().await.unwrap(), ContentFileReceipt::Busy));
    drop(first);
    assert!(matches!(
        receive().await.unwrap(),
        ContentFileReceipt::Start(_)
    ));
    close([a]).await;
}
