//! Fetching missing content files from one peer and serving its requests.
//! Every session kind owns one exchange per peer and sends what it returns.

use std::collections::VecDeque;
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};
use domain::sync_storage::{IncomingContentFile, SyncRuntimeStorage, CONTENT_FILE_CHUNK_BYTES};
use tokio::time::Instant;

/// Looking for references reads every object, so arriving changes are batched.
const SCAN_AT_MOST_EVERY: Duration = Duration::from_secs(1);
/// Covers references that no message from this peer announced.
const SCAN_AT_LEAST_EVERY: Duration = Duration::from_secs(60);
/// A relay is asked for a file before the file reaches the relay.
const RETRY_AFTER: Duration = Duration::from_secs(5);
/// An unanswered request is given up and asked again.
const STALLED_AFTER: Duration = Duration::from_secs(60);

struct Incoming {
    sha256: String,
    file: Box<dyn IncomingContentFile>,
    received: u64,
    total: Option<u64>,
    asked_at: Instant,
}

#[derive(Default)]
pub struct ContentFileExchange {
    queue: VecDeque<String>,
    unavailable: Vec<String>,
    incoming: Option<Incoming>,
    scanned_at: Option<Instant>,
    changed: bool,
    retry_at: Option<Instant>,
}

impl ContentFileExchange {
    /// Note a message from the peer that may bring new references.
    pub fn observe(&mut self, message: &LanSyncMessage) {
        if matches!(
            message,
            LanSyncMessage::SyncChanges { .. }
                | LanSyncMessage::LiveChange { .. }
                | LanSyncMessage::TaskMergeBatch { .. }
                | LanSyncMessage::AmChanges { .. }
        ) {
            self.note_changes();
        }
    }

    /// Objects changed: look for new references soon.
    pub fn note_changes(&mut self) {
        self.changed = true;
    }

    /// Call about once a second; returns a request when one is due.
    pub async fn poll<S>(&mut self, storage: &S) -> Option<LanSyncMessage>
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        if let Some(incoming) = &self.incoming {
            if incoming.asked_at.elapsed() < STALLED_AFTER {
                return None;
            }
            self.changed = true;
            self.incoming = None;
        }
        let scan_due = self.scanned_at.is_none_or(|at| {
            at.elapsed() >= SCAN_AT_LEAST_EVERY
                || (self.changed && at.elapsed() >= SCAN_AT_MOST_EVERY)
        });
        if scan_due {
            self.scanned_at = Some(Instant::now());
            self.changed = false;
            match storage.missing_content_files().await {
                Ok(missing) => {
                    self.unavailable.clear();
                    self.retry_at = None;
                    self.queue = missing.into();
                }
                Err(error) => eprintln!("[ContentFiles] scan failed: {error}"),
            }
        }
        if self.retry_at.is_some_and(|at| at <= Instant::now()) {
            self.retry_at = None;
            self.queue.extend(self.unavailable.drain(..));
        }
        self.next_request(storage).await
    }

    /// Handle a frame from an admitted peer and return the frame to send back.
    pub async fn handle<S>(
        &mut self,
        storage: &S,
        peer_device_id: &str,
        frame: ContentFileFrame,
    ) -> Option<LanSyncMessage>
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        if !matches!(
            storage.sync_session_is_admitted(peer_device_id).await,
            Ok(true)
        ) {
            return None;
        }
        match frame {
            ContentFileFrame::Request { sha256, offset } => {
                Some(serve(storage, peer_device_id, sha256, offset).await)
            }
            ContentFileFrame::Chunk {
                sha256,
                offset,
                total_size,
                data,
            } => {
                let mut incoming = self.take_incoming(&sha256)?;
                match append(&mut incoming, offset, total_size, &data) {
                    Ok(false) => {
                        let offset = incoming.received;
                        self.incoming = Some(incoming);
                        Some(frame_message(ContentFileFrame::Request { sha256, offset }))
                    }
                    Ok(true) => {
                        let file = incoming.file;
                        let committed = tokio::task::spawn_blocking(move || file.commit()).await;
                        if let Err(error) = committed.map_err(|e| e.to_string()).and_then(|r| r) {
                            eprintln!("[ContentFiles] {sha256} rejected: {error}");
                            self.set_aside(sha256);
                        }
                        self.next_request(storage).await
                    }
                    Err(error) => {
                        eprintln!("[ContentFiles] {sha256} rejected: {error}");
                        self.set_aside(sha256);
                        self.next_request(storage).await
                    }
                }
            }
            ContentFileFrame::Unavailable { sha256 } => {
                self.take_incoming(&sha256)?;
                self.set_aside(sha256);
                self.next_request(storage).await
            }
        }
    }

    /// The transfer a reply belongs to; replies to anything else are stale.
    fn take_incoming(&mut self, sha256: &str) -> Option<Incoming> {
        self.incoming.take_if(|incoming| incoming.sha256 == sha256)
    }

    fn set_aside(&mut self, sha256: String) {
        self.unavailable.push(sha256);
        self.retry_at
            .get_or_insert_with(|| Instant::now() + RETRY_AFTER);
    }

    async fn next_request<S>(&mut self, storage: &S) -> Option<LanSyncMessage>
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        while let Some(sha256) = self.queue.pop_front() {
            match storage.receive_content_file(&sha256).await {
                Ok(file) => {
                    self.incoming = Some(Incoming {
                        sha256: sha256.clone(),
                        file,
                        received: 0,
                        total: None,
                        asked_at: Instant::now(),
                    });
                    return Some(frame_message(ContentFileFrame::Request {
                        sha256,
                        offset: 0,
                    }));
                }
                Err(error) => eprintln!("[ContentFiles] cannot receive {sha256}: {error}"),
            }
        }
        None
    }
}

/// Write one chunk; `true` once the announced size has arrived.
fn append(incoming: &mut Incoming, offset: u64, total: u64, data: &str) -> Result<bool, String> {
    if offset != incoming.received || incoming.total.is_some_and(|known| known != total) {
        return Err("chunk out of order".into());
    }
    let bytes = BASE64.decode(data).map_err(|error| error.to_string())?;
    let received = offset + bytes.len() as u64;
    if bytes.is_empty() || bytes.len() > CONTENT_FILE_CHUNK_BYTES || received > total {
        return Err("chunk has a wrong size".into());
    }
    incoming.file.write(&bytes)?;
    incoming.received = received;
    incoming.total = Some(total);
    incoming.asked_at = Instant::now();
    Ok(received == total)
}

async fn serve<S>(storage: &S, peer: &str, sha256: String, offset: u64) -> LanSyncMessage
where
    S: SyncRuntimeStorage + ?Sized,
{
    match storage.content_file_chunk(peer, &sha256, offset).await {
        Ok(Some(chunk)) => frame_message(ContentFileFrame::Chunk {
            data: BASE64.encode(&chunk.bytes),
            total_size: chunk.total_size,
            sha256,
            offset,
        }),
        Ok(None) => frame_message(ContentFileFrame::Unavailable { sha256 }),
        Err(error) => {
            eprintln!("[ContentFiles] cannot serve {sha256}: {error}");
            frame_message(ContentFileFrame::Unavailable { sha256 })
        }
    }
}

fn frame_message(frame: ContentFileFrame) -> LanSyncMessage {
    LanSyncMessage::ContentFile { frame }
}
