use super::task::{settle, Publish, WriterTask};
use crate::db::command::commands::{
    AcknowledgeAmOutboundCommand, ApplyAmInboundChangesCommand, CrdtEnrollCommand,
    CrdtMutateCommand, ReconcileAmHelloCommand,
};
use crate::db::DbError;
use ::crdt::DocKey;
use ::domain::sync_storage::AmInboundOutcome;
use ::store::crdt_docs::{
    advance_confirmed_heads_in_tx, apply_crdt_mutation_in_tx, apply_inbound_am_changes_in_tx,
    enroll_object_in_tx, list_docs, parse_family, reconcile_peer_heads_in_tx,
    resolve_runtime_adapter, CrdtStoreError, InboundApplyOutcome,
};
use ::store::writer::{SqliteWriter, TransactionFailure};
use chrono::Utc;
use std::collections::HashSet;
use tokio::sync::oneshot;

fn now_iso() -> String {
    Utc::now().to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
}

fn map_crdt_failure(failure: TransactionFailure<CrdtStoreError>) -> DbError {
    match failure {
        TransactionFailure::Begin(err) | TransactionFailure::Commit(err) => {
            DbError::Storage(err.to_string())
        }
        TransactionFailure::Operation(err) => match err {
            CrdtStoreError::StaleConflictDigest { .. } | CrdtStoreError::TaskMergeActive(_) => {
                DbError::Conflict(err.to_string())
            }
            CrdtStoreError::Contract(crdt::ContractError::SyncPolicyBlocked { .. }) => {
                DbError::Permission(err.to_string())
            }
            CrdtStoreError::DocNotFound(_)
            | CrdtStoreError::ObjectNotFound(_)
            | CrdtStoreError::Contract(_)
            | CrdtStoreError::Codec(_) => DbError::Invalid(err.to_string()),
            CrdtStoreError::ActorMismatch { .. } => DbError::Conflict(err.to_string()),
            CrdtStoreError::Sql(msg) => DbError::Storage(msg),
        },
    }
}

pub(in crate::db::command) struct ReconcileAmHelloTask {
    pub command: ReconcileAmHelloCommand,
    pub reply: oneshot::Sender<Result<(), DbError>>,
}

impl WriterTask for ReconcileAmHelloTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { command, reply } = *self;
        let now = now_iso();
        let result = writer
            .immediate(|tx| {
                let mut seen: HashSet<(String, String, String)> = HashSet::new();
                for remote in &command.remote_docs {
                    let family = parse_family(&remote.doc_key.family)?;
                    let key = DocKey {
                        family,
                        entity_type: remote.doc_key.entity_type.clone(),
                        entity_id: remote.doc_key.entity_id.clone(),
                    };
                    seen.insert((
                        remote.doc_key.family.clone(),
                        remote.doc_key.entity_type.clone(),
                        remote.doc_key.entity_id.clone(),
                    ));
                    reconcile_peer_heads_in_tx(
                        tx,
                        &command.peer_device_id,
                        &key,
                        &remote.heads,
                        &now,
                    )?;
                }
                for local in list_docs(tx)? {
                    let fam = ::store::crdt_docs::family_as_str(local.key.family).to_string();
                    if !seen.contains(&(
                        fam,
                        local.key.entity_type.clone(),
                        local.key.entity_id.clone(),
                    )) {
                        reconcile_peer_heads_in_tx(
                            tx,
                            &command.peer_device_id,
                            &local.key,
                            &[],
                            &now,
                        )?;
                    }
                }
                Ok::<(), CrdtStoreError>(())
            })
            .map_err(map_crdt_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}

pub(in crate::db::command) struct ApplyAmInboundChangesTask {
    pub command: ApplyAmInboundChangesCommand,
    pub reply: oneshot::Sender<Result<AmInboundOutcome, DbError>>,
}

impl WriterTask for ApplyAmInboundChangesTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { command, reply } = *self;
        let now = now_iso();
        let result = writer
            .immediate(|tx| {
                let family = parse_family(&command.frame.doc_key.family)?;
                let key = DocKey {
                    family,
                    entity_type: command.frame.doc_key.entity_type.clone(),
                    entity_id: command.frame.doc_key.entity_id.clone(),
                };
                let adapter = resolve_runtime_adapter(tx, &key.entity_type)?;
                let outcome = apply_inbound_am_changes_in_tx(
                    tx,
                    adapter.as_ref(),
                    &command.peer_device_id,
                    &key,
                    &command.local_device_id,
                    &command.frame.base_heads,
                    &command.frame.through_heads,
                    &command.frame.changes,
                    &command.frame.digest,
                    command.frame.chunk.as_ref(),
                    &now,
                )?;
                Ok::<AmInboundOutcome, CrdtStoreError>(match outcome {
                    InboundApplyOutcome::Applied { through_heads } => {
                        AmInboundOutcome::Applied { through_heads }
                    }
                    InboundApplyOutcome::BufferedChunk => AmInboundOutcome::BufferedChunk,
                    InboundApplyOutcome::RejectedBadDigest => AmInboundOutcome::RejectedBadDigest,
                })
            })
            .map_err(map_crdt_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}

pub(in crate::db::command) struct AcknowledgeAmOutboundTask {
    pub command: AcknowledgeAmOutboundCommand,
    pub reply: oneshot::Sender<Result<bool, DbError>>,
}

impl WriterTask for AcknowledgeAmOutboundTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { command, reply } = *self;
        let now = now_iso();
        let result = writer
            .immediate(|tx| {
                let family = parse_family(&command.doc_key.family)?;
                let key = DocKey {
                    family,
                    entity_type: command.doc_key.entity_type.clone(),
                    entity_id: command.doc_key.entity_id.clone(),
                };
                advance_confirmed_heads_in_tx(
                    tx,
                    &command.peer_device_id,
                    &key,
                    &command.through_heads,
                    Some(&command.batch_digest),
                    &now,
                )
            })
            .map_err(map_crdt_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}

pub(in crate::db::command) struct CrdtEnrollTask {
    pub command: CrdtEnrollCommand,
    pub reply: oneshot::Sender<Result<(String, bool), DbError>>,
}

impl WriterTask for CrdtEnrollTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { command, reply } = *self;
        let now = now_iso();
        let result = writer
            .immediate(|tx| {
                let resolved_type = match command.type_id.as_deref() {
                    Some(t) => t.to_string(),
                    None => ::store::objects::get_object(tx, &command.object_id)
                        .map_err(CrdtStoreError::Sql)?
                        .map(|o| o.type_id)
                        .ok_or_else(|| CrdtStoreError::ObjectNotFound(command.object_id.clone()))?,
                };
                let adapter = resolve_runtime_adapter(tx, &resolved_type)?;
                let reg = adapter.registration();
                let key = DocKey {
                    family: reg.family,
                    entity_type: reg.type_id.clone(),
                    entity_id: command.object_id.clone(),
                };
                let enrolled = enroll_object_in_tx(
                    tx,
                    adapter.as_ref(),
                    &key,
                    &command.local_device_id,
                    &now,
                )?;
                Ok::<(String, bool), CrdtStoreError>((reg.type_id.clone(), enrolled))
            })
            .map_err(map_crdt_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}

pub(in crate::db::command) struct CrdtMutateTask {
    pub command: CrdtMutateCommand,
    pub reply: oneshot::Sender<Result<String, DbError>>,
}

impl WriterTask for CrdtMutateTask {
    fn run(
        self: Box<Self>,
        writer: &mut SqliteWriter,
        on_error: &mut dyn FnMut(&DbError),
    ) -> (Result<(), DbError>, Publish) {
        let Self { command, reply } = *self;
        let now = now_iso();
        let result = writer
            .immediate(|tx| {
                let resolved_type = match command.type_id.as_deref() {
                    Some(t) => t.to_string(),
                    None => ::store::objects::get_object(tx, &command.object_id)
                        .map_err(CrdtStoreError::Sql)?
                        .map(|o| o.type_id)
                        .ok_or_else(|| CrdtStoreError::ObjectNotFound(command.object_id.clone()))?,
                };
                let adapter = resolve_runtime_adapter(tx, &resolved_type)?;
                let reg = adapter.registration();
                let key = DocKey {
                    family: reg.family,
                    entity_type: reg.type_id.clone(),
                    entity_id: command.object_id.clone(),
                };
                let _bytes = apply_crdt_mutation_in_tx(
                    tx,
                    adapter.as_ref(),
                    &key,
                    &command.local_device_id,
                    &command.mutation,
                    command.expected_conflict_digest.as_deref(),
                    &now,
                )?;
                Ok::<String, CrdtStoreError>(reg.type_id.clone())
            })
            .map_err(map_crdt_failure);
        settle(result, reply, on_error)
    }

    fn cancel_before_start(self: Box<Self>) {
        let _ = self.reply.send(Err(DbError::CancelledBeforeStart));
    }

    fn receiver_closed(&self) -> bool {
        self.reply.is_closed()
    }
}
