//! Fetching missing content files from one peer and serving its requests.
//! Every session kind owns one exchange per peer and sends what it returns.

use std::collections::{HashMap, VecDeque};
use std::time::Duration;

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine as _;
use domain::sync_contracts::wire::{ContentFileFrame, LanSyncMessage};
use domain::sync_storage::{
    ContentFileCursor, ContentFileGrant, ContentFileReceipt, IncomingContentFile,
    SyncRuntimeStorage, CONTENT_FILE_CHUNK_BYTES,
};
use tokio::time::Instant;

/// Reading every object covers anything the change positions missed.
const FULL_SCAN_EVERY: Duration = Duration::from_secs(30 * 60);
/// A relay is asked for a file before the file reaches the relay. The wait
/// doubles with each refusal: refusing costs the holder a look at its objects.
const RETRY_AFTER: Duration = Duration::from_secs(5);
const RETRY_AT_MOST: Duration = Duration::from_secs(5 * 60);
/// An unanswered request is given up and asked again.
const STALLED_AFTER: Duration = Duration::from_secs(60);

struct Incoming {
    sha256: String,
    file: Box<dyn IncomingContentFile>,
    received: u64,
    total: Option<u64>,
    asked_at: Instant,
}

struct Wait {
    /// `None` while the file is queued or being received again.
    until: Option<Instant>,
    delay: Duration,
}

#[derive(Default)]
pub struct ContentFileExchange {
    queue: VecDeque<String>,
    waiting: HashMap<String, Wait>,
    incoming: Option<Incoming>,
    cursor: Option<ContentFileCursor>,
    full_scan_at: Option<Instant>,
    full_scans: u64,
    /// The peer's right to the file it is downloading from here.
    grant: Option<ContentFileGrant>,
    permission_checks: u64,
    /// The peer's request that arrived before this side could answer it.
    early: Option<(String, ContentFileFrame)>,
}

impl ContentFileExchange {
    /// How many times every object was read for this peer.
    pub fn full_scans(&self) -> u64 {
        self.full_scans
    }

    /// How many times every object was read to decide what this peer may get.
    pub fn permission_checks(&self) -> u64 {
        self.permission_checks
    }

    /// Keep a request that came before the session could answer it: each side
    /// becomes ready on its own, and a dropped request costs `STALLED_AFTER`.
    /// A peer has one request out at a time, so one place is enough.
    pub fn hold(&mut self, peer_device_id: &str, frame: ContentFileFrame) {
        if matches!(frame, ContentFileFrame::Request { .. }) {
            self.early = Some((peer_device_id.to_owned(), frame));
        }
    }

    /// Call about once a second once the session can exchange files; returns
    /// the answer to a held request, or a request when one is due.
    pub async fn poll<S>(&mut self, storage: &S) -> Option<LanSyncMessage>
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        if let Some((peer_device_id, frame)) = self.early.take() {
            return self.handle(storage, &peer_device_id, frame).await;
        }
        if let Some(incoming) = &self.incoming {
            if incoming.asked_at.elapsed() < STALLED_AFTER {
                return None;
            }
            self.queue.push_back(incoming.sha256.clone());
            self.incoming = None;
        }
        self.scan(storage).await;
        for (sha256, wait) in &mut self.waiting {
            if wait.until.is_some_and(|until| until <= Instant::now()) {
                wait.until = None;
                self.queue.push_back(sha256.clone());
            }
        }
        self.next_request(storage).await
    }

    async fn scan<S>(&mut self, storage: &S)
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        let due = self
            .full_scan_at
            .is_none_or(|at| at.elapsed() >= FULL_SCAN_EVERY);
        let since = if due { None } else { self.cursor };
        match storage.missing_content_files(since).await {
            Ok(scan) => {
                self.cursor = Some(scan.cursor);
                if scan.full {
                    self.full_scans += 1;
                    self.full_scan_at = Some(Instant::now());
                }
                for sha256 in scan.missing {
                    if !self.queue.contains(&sha256) && !self.waiting.contains_key(&sha256) {
                        self.queue.push_back(sha256);
                    }
                }
            }
            Err(error) => eprintln!("[ContentFiles] scan failed: {error}"),
        }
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
                Some(self.serve(storage, peer_device_id, sha256, offset).await)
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
                        match committed.map_err(|e| e.to_string()).and_then(|r| r) {
                            Ok(()) => {
                                self.waiting.remove(&sha256);
                            }
                            Err(error) => {
                                eprintln!("[ContentFiles] {sha256} rejected: {error}");
                                self.set_aside(sha256);
                            }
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
        let delay = self
            .waiting
            .get(&sha256)
            .map_or(RETRY_AFTER, |wait| (wait.delay * 2).min(RETRY_AT_MOST));
        let until = Some(Instant::now() + delay);
        self.waiting.insert(sha256, Wait { until, delay });
    }

    async fn next_request<S>(&mut self, storage: &S) -> Option<LanSyncMessage>
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        while let Some(sha256) = self.queue.pop_front() {
            match storage.receive_content_file(&sha256).await {
                Ok(ContentFileReceipt::Start(file)) => {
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
                Ok(ContentFileReceipt::Present) => {
                    self.waiting.remove(&sha256);
                }
                // Look again soon, in case the other peer gives up.
                Ok(ContentFileReceipt::Busy) => {
                    let until = Some(Instant::now() + RETRY_AFTER);
                    let delay = RETRY_AFTER;
                    self.waiting.insert(sha256, Wait { until, delay });
                }
                Err(error) => {
                    eprintln!("[ContentFiles] cannot receive {sha256}: {error}");
                    self.set_aside(sha256);
                }
            }
        }
        None
    }

    async fn serve<S>(
        &mut self,
        storage: &S,
        peer: &str,
        sha256: String,
        offset: u64,
    ) -> LanSyncMessage
    where
        S: SyncRuntimeStorage + ?Sized,
    {
        // A new transfer is always checked afresh.
        let grant = self.grant.take().filter(|_| offset > 0);
        let checked_at = grant.as_ref().map(|grant| grant.checked_at);
        match storage
            .content_file_chunk(peer, &sha256, offset, grant)
            .await
        {
            Ok(Some(chunk)) => {
                if checked_at != Some(chunk.grant.checked_at) {
                    self.permission_checks += 1;
                }
                self.grant = Some(chunk.grant);
                frame_message(ContentFileFrame::Chunk {
                    data: BASE64.encode(&chunk.bytes),
                    total_size: chunk.total_size,
                    sha256,
                    offset,
                })
            }
            Ok(None) => frame_message(ContentFileFrame::Unavailable { sha256 }),
            Err(error) => {
                eprintln!("[ContentFiles] cannot serve {sha256}: {error}");
                frame_message(ContentFileFrame::Unavailable { sha256 })
            }
        }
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

fn frame_message(frame: ContentFileFrame) -> LanSyncMessage {
    LanSyncMessage::ContentFile { frame }
}
