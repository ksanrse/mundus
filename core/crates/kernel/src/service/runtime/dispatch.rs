use super::*;

pub(crate) async fn handle_request(
    state: &Arc<ServiceState>,
    request: Request,
) -> Result<Value, String> {
    match request {
        Request::UpsertTrackedApp {
            tracked_app,
            device_id,
        } => usage::upsert_tracked_app(state, tracked_app, device_id).await,
        Request::DeleteTrackedApp { id, device_id } => {
            usage::delete_tracked_app(state, id, device_id).await
        }

        Request::UpsertUsageSession {
            usage_session,
            device_id,
        } => usage::upsert_usage_session(state, usage_session, device_id).await,
        Request::DeleteUsageSession { id, device_id } => {
            usage::delete_usage_session(state, id, device_id).await
        }
        Request::UpsertUsageEvent {
            usage_event,
            device_id,
        } => usage::upsert_usage_event(state, usage_event, device_id).await,
        Request::DeleteUsageEvent { id, device_id } => {
            usage::delete_usage_event(state, id, device_id).await
        }
        Request::UpsertUsageSpan { usage_span } => {
            usage::upsert_usage_span(state, usage_span).await
        }
        Request::UpsertUsageSpansBatch { usage_spans } => {
            usage::upsert_usage_spans_batch(state, usage_spans).await
        }
        Request::GetUsageTitleTotal { query } => usage::get_usage_title_total(state, query).await,
        Request::GetUsageAnalytics {
            range_days,
            from_ms,
            to_ms,
            top_apps_limit,
            recent_sessions_limit,
        } => {
            usage_analytics::get_usage_analytics(
                state,
                range_days,
                from_ms,
                to_ms,
                top_apps_limit,
                recent_sessions_limit,
            )
            .await
        }
        Request::ListRecentUsageProcesses { limit } => {
            usage::list_recent_usage_processes(state, limit).await
        }
        Request::SearchUsageProcesses { query, limit } => {
            usage::search_usage_processes(state, query, limit).await
        }
        Request::CompactUsageSyncLog {
            older_than_days,
            batch_limit,
            device_id,
        } => usage::compact_usage_sync_log(state, older_than_days, batch_limit, device_id).await,
        Request::UsageSummary {
            bindings,
            range_start,
            range_end,
        } => usage::get_usage_summary(state, bindings, range_start, range_end).await,
        Request::UsageAppLabels { app_ids } => usage::get_usage_app_labels(state, app_ids).await,
        Request::UsageTimeline {
            day,
            device_id,
            offset,
            limit,
            include_titles,
        } => usage::get_usage_timeline(state, day, device_id, offset, limit, include_titles).await,
        Request::UsageTimelineRange {
            from_day,
            to_day,
            device_id,
            include_titles,
        } => {
            usage::get_usage_timeline_range(state, from_day, to_day, device_id, include_titles)
                .await
        }

        Request::ObjectsList(params) => objects::list(state, params).await,
        Request::MetricsAppend { samples } => metrics::append_metrics(state, samples).await,
        Request::MetricsQuery(params) => metrics::query_metrics(state, params).await,
        Request::MetricsSeries { source, device_id } => {
            metrics::list_metric_series(state, source, device_id).await
        }
        Request::MetricsCatalog => metrics::metrics_catalog().await,
        Request::MetricsDevicesList { source } => metrics::list_source_devices(state, source).await,
        Request::MetricsDevicesUpsert(input) => metrics::upsert_source_device(state, input).await,
        Request::EstimateDataVolume { scopes } => {
            objects::estimate_data_volume(state, scopes).await
        }
        Request::ListRunningTimeEntries { source } => {
            objects::list_running_time_entries(state, source).await
        }
        Request::GetObject { id } => objects::get_object(state, id).await,
        Request::GetObjectWriteSnapshot { id } => {
            objects::get_object_write_snapshot(state, id).await
        }
        Request::TaskMergeConflicts { object_id, unit } => {
            objects::task_merge_conflicts(state, object_id, unit).await
        }
        Request::TaskMergeAppend {
            merge_operation,
            expected_conflict_digest,
        } => objects::task_merge_append(state, merge_operation, expected_conflict_digest).await,
        Request::CrdtEnroll {
            object_id,
            type_id,
            device_id,
        } => crdt_objects::crdt_enroll(state, object_id, type_id, device_id).await,
        Request::CrdtPut {
            object_id,
            type_id,
            mutation,
            device_id,
        } => crdt_objects::crdt_put(state, object_id, type_id, mutation, device_id).await,
        Request::CrdtConflicts { object_id, type_id } => {
            crdt_objects::crdt_conflicts(state, object_id, type_id).await
        }
        Request::CrdtResolve(p) => {
            crdt_objects::crdt_resolve(
                state,
                p.object_id,
                p.type_id,
                p.conflict_digest,
                p.resolution_id,
                p.intent_id,
                p.seen_variant_digests,
                p.choice,
                p.expected_conflict_digest,
                p.device_id,
            )
            .await
        }
        Request::UpsertObject {
            object,
            expected_snapshot,
            operation_id,
            device_id,
        } => {
            objects::upsert_object(state, object, expected_snapshot, operation_id, device_id).await
        }
        Request::UpsertObjectsBatch { objects, device_id } => {
            objects::upsert_objects_batch(state, objects, device_id).await
        }
        Request::DeleteObject {
            id,
            expected_snapshot,
            operation_id,
            device_id,
        } => objects::delete_object(state, id, expected_snapshot, operation_id, device_id).await,

        Request::TypesList => types::types_list(state).await,
        Request::TypesRegister {
            type_id,
            version,
            schema,
            name,
            app_id,
        } => types::types_register(state, type_id, version, schema, name, app_id).await,
        Request::TypesGet { type_id, version } => types::types_get(state, type_id, version).await,
        Request::TypesListVersions { type_id } => types::types_list_versions(state, type_id).await,
        Request::TypesResolveAlias { alias } => types::types_resolve_alias(state, alias).await,
        Request::ListObjectLinks => types::list_object_links(state).await,
        Request::UpsertObjectLink {
            object_link,
            device_id,
        } => types::upsert_object_link(state, object_link, device_id).await,
        Request::UpsertObjectLinksBatch {
            object_links,
            device_id,
        } => types::upsert_object_links_batch(state, object_links, device_id).await,
        Request::DeleteObjectLink { id, device_id } => {
            types::delete_object_link(state, id, device_id).await
        }
        Request::ReplaceObjectLink {
            object_link,
            device_id,
        } => types::replace_object_link(state, object_link, device_id).await,

        Request::GetSyncKv { key } => system::get_sync_kv(state, key).await,
        Request::SetSyncKv { key, value } => system::set_sync_kv(state, key, value).await,
        Request::ClearAll => system::clear_all(state).await,
        Request::DbBackup { dest_path } => system::db_backup(state, dest_path).await,
        Request::DbBackupList => system::db_backup_list(state).await,
        Request::DbBackupValidate { backup_id } => {
            system::db_backup_validate(state, backup_id).await
        }
        Request::DbBackupRestore { backup_id } => system::db_backup_restore(state, backup_id).await,
        Request::CleanupContentFiles => system::cleanup_content_files(state).await,
        Request::StorageBreakdown => system::storage_breakdown(state).await,
        Request::StartSync(params) => system::start_sync(state, params).await,
        Request::StopSync => system::stop_sync(state).await,
        Request::BroadcastChange { entity } => system::broadcast_change(state, entity).await,
        Request::GetConnectedPeers => system::get_connected_peers(state).await,
        Request::GetSyncSnapshot => system::get_sync_snapshot(state).await,
        Request::NodeStatus { node, op } => handle_node_status(state, node, op).await,
        Request::NodeOp { node, op, params } => handle_node_op(state, node, &op, params).await,
        Request::SyncPolicyGet => system::sync_policy_get(state).await,
        Request::SyncPolicySet {
            profile_id,
            name,
            active,
            expected_revision,
            rules,
        } => {
            system::sync_policy_set(state, profile_id, name, active, expected_revision, rules).await
        }
        Request::DeviceRegistrySnapshot => system::device_registry_snapshot(state).await,
        Request::DeviceRegistryRename {
            target_device_id,
            display_name,
        } => system::device_registry_rename(state, target_device_id, display_name).await,
        Request::DeviceRegistryDisable { target_device_id } => {
            system::device_registry_disable(state, target_device_id).await
        }
        Request::DisconnectPeer { device_id } => system::disconnect_peer(state, device_id).await,
        Request::ConnectWithPairingCode { pairing_code, bind } => {
            system::connect_with_pairing_code(state, pairing_code, bind).await
        }
        Request::AcceptPairing { device_id } => system::accept_pairing(state, device_id).await,
        Request::DeclinePairing { device_id } => system::decline_pairing(state, device_id).await,
        Request::CancelPairing => system::cancel_pairing(state).await,
        Request::LeaveSpace => system::leave_space(state).await,
        Request::AddSeedPeer { addresses } => system::add_seed_peer(state, addresses).await,
        Request::GetOwnAddresses { port } => system::own_addresses(state, port).await,
        Request::GetHostDeviceName => system::host_device_name(state).await,
        Request::GetOwnIrohTicket => system::get_own_iroh_ticket(state).await,
        Request::ShowPairingCode { bind } => system::show_pairing_code(state, bind).await,

        // Test-only fault injection: proves the worker recovers from a
        // panicking request instead of dying silently.
        #[cfg(test)]
        #[allow(clippy::panic)]
        Request::TestPanic => panic!("mundus-core-service test panic injection"),
    }
}
