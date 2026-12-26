#![allow(clippy::unwrap_used)]

//! Integration test (GREEN stage, шаг 3): ticket-based pairing.
//!
//! Зеркалит `iroh_round_trip.rs`, но вместо передачи `EndpointAddr` напрямую
//! (как в фазе 0) device B стартует, печатает свой `our_ticket()` — единую
//! строку для pairing — и device A конфигурируется ТОЛЬКО этой строкой
//! (`peer_ticket`, без `peer_addr`). Дополнительно проверяем, что после
//! получения сообщения от A реестр device_id ↔ EndpointId на стороне B
//! содержит правильный CRDT device_id (через `from_device_id` в событии),
//! а не fallback/пустую строку — см. spec шага 3 в системном промпте задачи.
//!
//! Примечание: транспорт теперь автоматически инжектирует `Hello` при
//! подключении. Поэтому B может получить несколько событий до LiveChange.
//! Тест дренирует события до нужного типа вместо предположения о строгом
//! порядке. При этом ключевое требование СОХРАНЕНО: `from_device_id` у
//! `LiveChange` с `origin_device_id: None` должен резолвиться из реестра как
//! `"device-A"`, а не быть пустым/fallback — реестр заполняется auto-Hello.
//!
//! См. также: `.agent/tasks/2026-06-16-iroh-transport/spec.md`.

use kernel::sync_transport::PeerSessionTransport;
use std::time::Duration;

use tokio::sync::mpsc;

use domain::sync_contracts::wire::LanSyncMessage;
use iroh::RelayMode;
use kernel::iroh_transport::{IrohConfig, IrohTransport};
use kernel::sync_bind::SyncBind;
use kernel::sync_transport::{SyncTransport, TransportEvent};

/// Generous hang guard for event drains — the awaited message is the real
/// condition; the cap only bounds a wedged transport under load.
const EVENT_GUARD: Duration = Duration::from_secs(60);

/// Дренирует события пока не найдёт `MessageReceived` с нужным `from_device_id`
/// и типом сообщения (определяется предикатом), либо не истечёт таймаут.
async fn find_message<F>(
    rx: &mut mpsc::UnboundedReceiver<TransportEvent>,
    timeout: Duration,
    predicate: F,
) -> Option<(String, LanSyncMessage)>
where
    F: Fn(&str, &LanSyncMessage) -> bool,
{
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        if remaining.is_zero() {
            return None;
        }
        match tokio::time::timeout(remaining, rx.recv()).await {
            Ok(Some(
                TransportEvent::MessageReceived {
                    from_device_id,
                    msg,
                }
                | TransportEvent::MessageReceivedFromTransport {
                    from_device_id,
                    msg,
                    ..
                },
            )) => {
                if predicate(&from_device_id, &msg) {
                    return Some((from_device_id, msg));
                }
                // Не тот тип/from — продолжаем дренировать.
            }
            Ok(Some(_)) => {} // Connected / Disconnected — игнорируем
            Ok(None) => return None,
            Err(_) => return None,
        }
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn iroh_ticket_pairing_round_trip() {
    // 1. B стартует первым, как точка приёма.
    let (b_events_tx, mut b_events_rx) = mpsc::unbounded_channel::<TransportEvent>();

    let transport_b = IrohTransport::new(IrohConfig {
        device_id: "device-B".to_string(),
        device_name: "Device B".to_string(),
        space_id: "test-space-iroh-ticket-pairing".to_string(),
        secret_key: None,
        peer_addr: None,
        peer_ticket: None,
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    });

    transport_b
        .start(b_events_tx)
        .await
        .expect("transport B start");

    // 2. B производит ticket-строку для самой себя.
    let ticket_b = transport_b
        .our_ticket()
        .await
        .expect("transport B should produce a ticket after start()");
    assert!(!ticket_b.is_empty(), "ticket string must not be empty");

    // 3. A стартует, зная B ТОЛЬКО через ticket-строку (без peer_addr).
    let (a_events_tx, mut a_events_rx) = mpsc::unbounded_channel::<TransportEvent>();

    let transport_a = IrohTransport::new(IrohConfig {
        device_id: "device-A".to_string(),
        device_name: "Device A".to_string(),
        space_id: "test-space-iroh-ticket-pairing".to_string(),
        secret_key: None,
        peer_addr: None,
        peer_ticket: Some(ticket_b),
        relay_mode: Some(RelayMode::Disabled),
        auth_secret: None,
        bind: SyncBind::Loopback,
        bind_port: None,
    });

    transport_a
        .start(a_events_tx)
        .await
        .expect("transport A start");

    // 4. Ждём auto-инжектированного Hello от A (транспорт инжектирует его
    // при подключении, до любого явного send()). Это гарантирует, что реестр
    // device_id ↔ EndpointId заполнен до LiveChange.
    let (hello_from, _hello_msg) = find_message(&mut b_events_rx, EVENT_GUARD, |from, msg| {
        from == "device-A" && matches!(msg, LanSyncMessage::Hello { .. })
    })
    .await
    .expect("B must receive Hello from A (auto-injected by transport)");

    // A only learns B's endpoint id when B's Hello arrives — wait
    // for it before binding, and before asserting registry resolution below.
    find_message(&mut a_events_rx, EVENT_GUARD, |from, msg| {
        from == "device-B" && matches!(msg, LanSyncMessage::Hello { .. })
    })
    .await
    .expect("A must receive Hello from B (auto-injected by transport)");

    // data frames only flow to endpoints bound as authenticated
    // (pairing consent at the SyncSession layer). These transport-level tests
    // stand in for both sides having consented — the registry knows each
    // endpoint↔device pair once the injected Hellos have arrived.
    transport_a
        .bind_peer_for_control("device-B", &transport_b.endpoint_id().unwrap().to_string())
        .expect("A binds B");
    transport_b
        .bind_peer_for_control("device-A", &transport_a.endpoint_id().unwrap().to_string())
        .expect("B binds A");
    transport_a
        .mark_peer_data_ready("device-B", &transport_b.endpoint_id().unwrap().to_string())
        .expect("A admits B for data");
    transport_b
        .mark_peer_data_ready("device-A", &transport_a.endpoint_id().unwrap().to_string())
        .expect("B admits A for data");

    assert_eq!(hello_from, "device-A", "hello must carry real device_id");

    // 5. A отправляет live_change БЕЗ origin_device_id — на этом сообщении
    // from_device_id обязан прийти из реестра (EndpointId пира → device_id из
    // Hello), а не из самого сообщения и не быть пустым/fallback.
    let test_entity = kernel::types::SyncEntity {
        entity_type: "object".to_string(),
        id: "test-entity-iroh-ticket-001".to_string(),
        data: {
            let mut m = serde_json::Map::new();
            m.insert(
                "title".to_string(),
                serde_json::Value::String("Iroh ticket pairing test task".to_string()),
            );
            m.insert("typeId".to_string(), serde_json::json!("core.note"));
            m.insert("typeVersion".to_string(), serde_json::json!("0.1.0"));
            m
        },
        hlc: "2026-06-16T00:00:00.000Z:000001:device-A".to_string(),
        deleted: None,
        origin_device_id: None,
        origin_seq: None,
    };

    let msg = LanSyncMessage::LiveChange {
        policy_identity: None,
        change_id: "change-iroh-ticket-test-001".to_string(),
        entity: test_entity,
        origin_device_id: None, // намеренно None — registry должен резолвить
    };

    transport_a.send(msg).expect("A send live_change");

    let (live_change_from, received) = find_message(&mut b_events_rx, EVENT_GUARD, |from, msg| {
        from == "device-A"
            && matches!(msg, LanSyncMessage::LiveChange {
                    entity,
                    ..
                } if entity.id == "test-entity-iroh-ticket-001")
    })
    .await
    .expect("timed out waiting for iroh message");

    assert_eq!(
        live_change_from, "device-A",
        "registry must resolve real CRDT device_id, not empty/fallback"
    );
    assert!(
        matches!(
            &received,
            LanSyncMessage::LiveChange { entity, .. } if entity.id == "test-entity-iroh-ticket-001"
        ),
        "expected LiveChange for test-entity-iroh-ticket-001, got {received:?}"
    );

    transport_a.stop().await;
    transport_b.stop().await;
}
