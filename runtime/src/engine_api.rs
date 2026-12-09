use std::collections::HashMap;
use std::convert::Infallible;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use bytes::Bytes;
use http_body_util::combinators::BoxBody;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE};
use hyper::service::service_fn;
use hyper::HeaderMap;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{json, Value};
use thiserror::Error;
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use tokio::sync::Notify;

use crate::protocol_usage::ProtocolUsageStore;
use crate::protocol_version::{
    Compatibility, ProtocolVersion, API_VERSION, API_VERSION_CURRENT, PROTOCOL_VERSION,
};

// 32 MiB — `dictation.speech.transcribe` ships base64 WAV in the JSON body
// (~43 KiB/s at 16 kHz mono), so the old 1 MiB cap 413'd any recording
// longer than ~24 s. 32 MiB covers ~12 min of dictation.
const MAX_HTTP_BODY_BYTES: usize = 32 * 1024 * 1024;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
// Wire header names stay `x-kosmos-*`: pinned component builds
// (dictation and the Manager builds already installed) send exactly
// these names — persisted contract, see docs/brand-legacy-identifiers.md.
const CLIENT_PID_HEADER: &str = "x-kosmos-client-pid";
const API_VERSION_HEADER: &str = "x-kosmos-api-version";
// The class header is neutral now; the pre-rename name stays on the accepted
// list while shipped clients still send it (`brand::MANAGER_CLIENT_CLASSES`).
const CLIENT_CLASS_HEADER: &str = crate::brand::CLIENT_CLASS_HEADER;
const LEGACY_CLIENT_CLASS_HEADER: &str = crate::brand::LEGACY_CLIENT_CLASS_HEADER;
const CLIENT_VERSION_HEADER: &str = "x-kosmos-client-version";

// BoxBody so the launch `events` route can answer with a long-lived SSE
// stream while every other handler keeps returning buffered bodies.
type HttpResponse = Response<BoxBody<Bytes, Infallible>>;

fn boxed(bytes: impl Into<Bytes>) -> BoxBody<Bytes, Infallible> {
    Full::new(bytes.into()).boxed()
}

const MAX_IN_FLIGHT_HTTP_OPERATIONS: usize = 128;
const MAX_ACTIVE_HTTP_CONNECTIONS: usize = 128;
const SHUTDOWN_DEADLINE: Duration = Duration::from_secs(5);

mod handlers;
mod lifecycle;
mod server;

use lifecycle::*;
pub use server::{EngineApiError, EngineApiServer, EngineApiShutdownHandle};
