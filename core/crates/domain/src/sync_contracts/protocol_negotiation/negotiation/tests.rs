use super::*;

fn offer(versions: Option<&[u32]>, capabilities: &[&str]) -> ProtocolOffer {
    let capabilities = capabilities
        .iter()
        .map(|value| (*value).to_owned())
        .collect::<Vec<_>>();
    ProtocolOffer::new(1, versions, Some(&capabilities)).unwrap()
}

#[test]
fn legacy_offer_means_only_its_current_version_and_no_capabilities() {
    let legacy = ProtocolOffer::new(1, None, None).unwrap();
    let modern = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1]);

    let session = negotiate_protocol(&modern, &legacy, true).unwrap();

    assert_eq!(session.version, 1);
    assert!(session.capabilities.is_empty());
}

#[test]
fn only_authenticated_intersection_enables_known_capabilities() {
    let left = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1, "future.cap"]);
    let right = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1, "unknown.cap"]);

    assert_eq!(
        negotiate_protocol(&left, &right, false)
            .unwrap()
            .capabilities,
        BTreeSet::new()
    );
    assert_eq!(
        negotiate_protocol(&left, &right, true)
            .unwrap()
            .capabilities,
        BTreeSet::from([ProtocolCapability::DurableReceiptAckV1])
    );
}

#[test]
fn registry_history_is_required_wire_support_without_claiming_peer_identity() {
    let local = ProtocolOffer::current_with_registry_history(true);
    let remote = offer(None, &["registry_history_v1"]);
    let selected = negotiate_protocol(&local, &remote, false).unwrap();
    assert!(selected
        .capabilities
        .contains(&ProtocolCapability::RegistryHistoryV1));
    assert!(!selected
        .capabilities
        .contains(&ProtocolCapability::DurableReceiptAckV1));

    let legacy = offer(None, &[]);
    let selected = negotiate_protocol(&local, &legacy, false).unwrap();
    assert!(!selected
        .capabilities
        .contains(&ProtocolCapability::RegistryHistoryV1));
}

#[test]
fn selective_policy_is_a_separately_negotiated_capability() {
    let local = ProtocolOffer::current_with_registry_history(true);
    let remote = offer(Some(&[1]), &[SELECTIVE_SYNC_POLICY_V1]);
    let selected = negotiate_protocol(&local, &remote, true).unwrap();
    assert!(selected
        .capabilities
        .contains(&ProtocolCapability::SelectiveSyncPolicyV1));

    let legacy = offer(Some(&[1]), &[]);
    let selected = negotiate_protocol(&local, &legacy, true).unwrap();
    assert!(!selected
        .capabilities
        .contains(&ProtocolCapability::SelectiveSyncPolicyV1));
}

#[test]
fn policy_bound_delivery_requires_selective_policy_support() {
    let local = ProtocolOffer::current_with_registry_history(true);
    let remote = offer(Some(&[1]), &[POLICY_BOUND_DELIVERY_V1]);
    let selected = negotiate_protocol(&local, &remote, true).unwrap();
    assert!(!selected
        .capabilities
        .contains(&ProtocolCapability::SelectiveSyncPolicyV1));
    assert!(!selected
        .capabilities
        .contains(&ProtocolCapability::PolicyBoundDeliveryV1));
}

#[test]
fn mgmt_v1_requires_authenticated_intersection_and_the_opt_in() {
    let default = ProtocolOffer::current_with_registry_history(true);
    assert!(!default.supported_capabilities.contains(MGMT_V1));

    let local = default.with_mgmt_v1();
    assert!(local.supported_capabilities.contains(MGMT_V1));
    let remote = offer(Some(&[1]), &[MGMT_V1]);
    // Unauthenticated negotiation never selects mgmt_v1, so management
    // frames are never sent to a peer whose offer was not HMAC-proven.
    assert!(!negotiate_protocol(&local, &remote, false)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::MgmtV1));
    assert!(negotiate_protocol(&local, &remote, true)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::MgmtV1));

    // A peer that did not opt in (old build) is excluded by the intersection.
    let legacy = offer(Some(&[1]), &[TASK_MERGE_BOOTSTRAP_V2]);
    assert!(!negotiate_protocol(&local, &legacy, true)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::MgmtV1));
}

#[test]
fn task_merge_bootstrap_v2_requires_authenticated_capability_negotiation() {
    let default = ProtocolOffer::current_with_registry_history(true);
    assert!(!default
        .supported_capabilities
        .contains(TASK_MERGE_BOOTSTRAP_V2));

    let local = default.with_task_merge_bootstrap_v2();
    let remote = offer(Some(&[1]), &[TASK_MERGE_BOOTSTRAP_V2]);
    assert!(!negotiate_protocol(&local, &remote, false)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::TaskMergeBootstrapV2));
    assert!(negotiate_protocol(&local, &remote, true)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::TaskMergeBootstrapV2));

    let legacy = offer(Some(&[1]), &["task_merge_operations_v1"]);
    assert!(!negotiate_protocol(&local, &legacy, true)
        .unwrap()
        .capabilities
        .contains(&ProtocolCapability::TaskMergeBootstrapV2));
}

#[test]
fn invalid_and_disjoint_offers_fail_deterministically() {
    assert_eq!(
        ProtocolOffer::new(1, Some(&[]), None),
        Err(ProtocolNegotiationError::InvalidVersionOffer)
    );
    assert_eq!(
        ProtocolOffer::new(1, Some(&[1, 1]), None),
        Err(ProtocolNegotiationError::InvalidVersionOffer)
    );
    assert_eq!(
        ProtocolOffer::new(1, Some(&[2]), None),
        Err(ProtocolNegotiationError::InvalidVersionOffer)
    );
    assert_eq!(
        ProtocolOffer::new(1, None, Some(&["bad capability".into()])),
        Err(ProtocolNegotiationError::InvalidCapabilityOffer)
    );

    let local = offer(Some(&[1]), &[]);
    let remote = ProtocolOffer::new(2, Some(&[2]), None).unwrap();
    assert_eq!(
        negotiate_protocol(&local, &remote, true),
        Err(ProtocolNegotiationError::NoCommonVersion)
    );
}

#[test]
fn negotiation_hmac_binds_offers_and_selection() {
    let initiator = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1]);
    let responder = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1]);
    let selected = negotiate_protocol(&initiator, &responder, true).unwrap();
    let transcript = ProtocolSelectionTranscript {
        space_id: "space",
        initiator_device_id: "device-a",
        responder_device_id: "device-b",
        initiator_nonce: "nonce-a",
        responder_nonce: "nonce-b",
        initiator_offer: &initiator,
        responder_offer: &responder,
        selection: &selected,
    };
    let proof = compute_negotiation_selection_hmac("secret", &transcript);
    assert_eq!(proof.len(), 64);
    assert_eq!(
        proof,
        compute_negotiation_selection_hmac("secret", &transcript)
    );

    let changed = ProtocolOffer::new(1, Some(&[1]), None).unwrap();
    let changed_transcript = ProtocolSelectionTranscript {
        responder_offer: &changed,
        ..transcript
    };
    assert_ne!(
        proof,
        compute_negotiation_selection_hmac("secret", &changed_transcript)
    );
}

#[test]
fn responder_selection_requires_matching_offers_and_proof() {
    let initiator = ProtocolOffer::current(true);
    let responder = ProtocolOffer::current(true);
    let selected = negotiate_protocol(&initiator, &responder, true).unwrap();
    let selected_ids = selected
        .capabilities
        .iter()
        .map(|capability| capability.wire_id().to_owned())
        .collect::<Vec<_>>();
    let transcript = ProtocolSelectionTranscript {
        space_id: "space",
        initiator_device_id: "initiator",
        responder_device_id: "responder",
        initiator_nonce: "nonce-a",
        responder_nonce: "nonce-b",
        initiator_offer: &initiator,
        responder_offer: &responder,
        selection: &selected,
    };
    let proof = compute_negotiation_selection_hmac("secret", &transcript);

    assert_eq!(
        validate_protocol_selection(
            &initiator,
            selected.version,
            Some(&responder.version_ids()),
            Some(&responder.capability_ids()),
            Some(&selected_ids),
            Some("secret"),
            "space",
            "initiator",
            "responder",
            Some("nonce-a"),
            Some("nonce-b"),
            Some(&proof),
        ),
        Ok(selected.clone())
    );
    assert_eq!(
        validate_protocol_selection(
            &initiator,
            selected.version,
            Some(&responder.version_ids()),
            Some(&responder.capability_ids()),
            Some(&[]),
            Some("secret"),
            "space",
            "initiator",
            "responder",
            Some("nonce-a"),
            Some("nonce-b"),
            Some(&proof),
        ),
        Err(ProtocolNegotiationError::InvalidSelection)
    );
}

#[test]
fn legacy_selection_has_no_semantic_capabilities() {
    let local = ProtocolOffer::current_with_registry_history(true);
    let selected = validate_protocol_selection(
        &local,
        1,
        None,
        None,
        None,
        None,
        "space",
        "initiator",
        "responder",
        None,
        None,
        None,
    )
    .unwrap();
    assert_eq!(selected.version, 1);
    assert!(selected.capabilities.is_empty());
}

#[test]
fn pairing_auth_signal_is_advertised_but_never_selected() {
    let signaled =
        ProtocolOffer::current_with_registry_history(true).with_pairing_negotiation_auth();
    assert!(signaled
        .supported_capabilities
        .contains(PAIRING_NEGOTIATION_AUTH_V1));
    // Not a ProtocolCapability: parse rejects it, so it can never enter a
    // negotiated selection no matter how the negotiation is authenticated.
    assert!(ProtocolCapability::parse(PAIRING_NEGOTIATION_AUTH_V1).is_none());

    let plain = ProtocolOffer::current_with_registry_history(true);
    for authenticated in [false, true] {
        let with_signal = negotiate_protocol(&signaled, &plain, authenticated)
            .unwrap()
            .capabilities;
        let without_signal = negotiate_protocol(&plain, &plain, authenticated)
            .unwrap()
            .capabilities;
        assert_eq!(
            with_signal, without_signal,
            "the signal must not change the negotiated set (authenticated={authenticated})"
        );
        assert!(!with_signal
            .iter()
            .any(|capability| capability.wire_id() == PAIRING_NEGOTIATION_AUTH_V1));
    }
}

#[test]
fn pairing_auth_signal_survives_offer_validation_and_round_trips() {
    let signaled =
        ProtocolOffer::current_with_registry_history(true).with_pairing_negotiation_auth();
    let ids = signaled.capability_ids();
    let reparsed = ProtocolOffer::new(1, Some(&[1]), Some(&ids)).unwrap();
    assert_eq!(reparsed.capability_ids(), ids);
    assert!(reparsed
        .supported_capabilities
        .contains(PAIRING_NEGOTIATION_AUTH_V1));
}

static LOG_CAPTURED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn capture_log(_level: crate::sync_contracts::sync_log::Level, line: &str) {
    LOG_CAPTURED.lock().unwrap().push(line.to_owned());
}

#[test]
fn negotiated_set_log_lists_capability_names_and_auth_flag() {
    let local = offer(Some(&[1]), &[REGISTRY_HISTORY_V1, TASK_MERGE_BOOTSTRAP_V2]);
    let remote = offer(Some(&[1]), &[REGISTRY_HISTORY_V1, TASK_MERGE_BOOTSTRAP_V2]);
    let protocol = negotiate_protocol(&local, &remote, true).unwrap();

    let previous = crate::sync_contracts::sync_log::swap_sink(capture_log);
    crate::sync_contracts::sync_log::emit_negotiated_set("peer-device", &protocol, true);
    // A repeat inside the window is suppressed.
    crate::sync_contracts::sync_log::emit_negotiated_set("peer-device", &protocol, true);
    crate::sync_contracts::sync_log::swap_sink(previous);

    let lines = LOG_CAPTURED.lock().unwrap();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert!(line.contains("registry_history_v1"));
    assert!(line.contains("task_merge_bootstrap_v2"));
    assert!(line.contains("auth=true"));
    assert!(line.contains("peer-device"));
}

#[test]
fn negotiated_set_log_never_contains_secret_material() {
    const CANARY_SECRET: &str = "canary-secret-value-9f8e7d6c";
    let initiator = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1]);
    let responder = offer(Some(&[1]), &[DURABLE_RECEIPT_ACK_V1]);
    let selected = negotiate_protocol(&initiator, &responder, true).unwrap();
    let selected_ids = selected
        .capabilities
        .iter()
        .map(|capability| capability.wire_id().to_owned())
        .collect::<Vec<_>>();
    let transcript = ProtocolSelectionTranscript {
        space_id: "space",
        initiator_device_id: "initiator",
        responder_device_id: "responder",
        initiator_nonce: "nonce-a",
        responder_nonce: "nonce-b",
        initiator_offer: &initiator,
        responder_offer: &responder,
        selection: &selected,
    };
    let proof = compute_negotiation_selection_hmac(CANARY_SECRET, &transcript);

    let validated = validate_protocol_selection(
        &initiator,
        selected.version,
        Some(&responder.version_ids()),
        Some(&responder.capability_ids()),
        Some(&selected_ids),
        Some(CANARY_SECRET),
        "space",
        "initiator",
        "responder",
        Some("nonce-a"),
        Some("nonce-b"),
        Some(&proof),
    )
    .unwrap();

    let previous = crate::sync_contracts::sync_log::swap_sink(capture_log);
    crate::sync_contracts::sync_log::emit_negotiated_set("responder", &validated, true);
    crate::sync_contracts::sync_log::swap_sink(previous);

    let lines = LOG_CAPTURED.lock().unwrap();
    assert_eq!(lines.len(), 1);
    let line = &lines[0];
    assert!(!line.contains(CANARY_SECRET));
    assert!(!line.contains(proof.as_str()));
    assert!(!line.contains("nonce-a"));
    assert!(line.contains("durable_receipt_ack_v1"));
    assert!(line.contains("auth=true"));
}

#[test]
fn legacy_selection_logs_an_empty_capability_set() {
    let local = ProtocolOffer::current_with_registry_history(true);
    let validated = validate_protocol_selection(
        &local,
        1,
        None,
        None,
        None,
        None,
        "space",
        "initiator",
        "responder",
        None,
        None,
        None,
    )
    .unwrap();

    let previous = crate::sync_contracts::sync_log::swap_sink(capture_log);
    crate::sync_contracts::sync_log::emit_negotiated_set("legacy-peer", &validated, false);
    crate::sync_contracts::sync_log::swap_sink(previous);

    let lines = LOG_CAPTURED.lock().unwrap();
    assert_eq!(lines.len(), 1);
    assert!(lines[0].contains("caps=[]"));
    assert!(lines[0].contains("auth=false"));
}
