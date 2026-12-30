use super::*;

/// A registry change made after this side took its digest, but before the peer
/// answered, is in neither the digest nor the exchanged pages.
#[tokio::test]
async fn change_made_inside_the_exchange_window_reaches_the_peer_once_ready() {
    let transport = Arc::new(FakeTransport::default());
    let (coordinator, _) = coordinator(transport.clone());
    coordinator
        .begin_peer("device-a", "endpoint-a", false)
        .await;
    for frame in [
        RegistryFrame::SyncStart {
            session_id: "session".into(),
        },
        RegistryFrame::EventsPage {
            session_id: "session".into(),
            page_index: 0,
            page_count: 1,
            events: Vec::new(),
        },
    ] {
        coordinator
            .handle_registry_frame("device-a", "endpoint-a", frame, &[])
            .await
            .unwrap();
    }
    let change = event("third-device", RegistryOperation::Disable);
    let published = coordinator
        .publish_delta(std::slice::from_ref(&change), &[], None, &[])
        .await;
    assert_eq!(published.operation_error, None);
    assert!(
        updates(&transport).is_empty(),
        "nothing before the peer is ready"
    );

    let ready = coordinator
        .handle_registry_frame(
            "device-a",
            "endpoint-a",
            RegistryFrame::SyncReady {
                session_id: "session".into(),
                digest: "a".repeat(64),
            },
            &[],
        )
        .await
        .unwrap();

    assert!(ready.became_ready);
    assert_eq!(updates(&transport), vec![("session".to_owned(), change)]);
}

fn updates(transport: &FakeTransport) -> Vec<(String, RegistryEvent)> {
    let sends = transport.sends.lock().unwrap();
    sends
        .iter()
        .filter_map(|(_, message)| match message {
            LanSyncMessage::RegistryEventUpdate { session_id, event } => {
                Some((session_id.clone(), event.clone()))
            }
            _ => None,
        })
        .collect()
}
