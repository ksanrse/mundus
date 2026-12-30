//! `PUT /v1/files` and `GET /v1/files/<sha256>`: raw bytes, streamed both ways.

use hyper::body::Frame;
use hyper::header::CONTENT_LENGTH;
use kernel::content_files::{ContentFileError, ContentFiles, ContentHash, MAX_FILE_BYTES};
use tokio::io::AsyncReadExt;

use super::*;

/// Longest pause between two parts of an upload.
const UPLOAD_IDLE_TIMEOUT: Duration = REQUEST_TIMEOUT;
const DOWNLOAD_CHUNK_BYTES: usize = 64 * 1024;

pub(super) async fn handle_file_put(
    request: Request<Incoming>,
    files: ContentFiles,
) -> HttpResponse {
    let declared = request
        .headers()
        .get(CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if declared.is_some_and(|length| length > MAX_FILE_BYTES) {
        return file_failure(ContentFileError::TooLarge);
    }
    let mut pending = match files.begin() {
        Ok(pending) => pending,
        Err(error) => return file_failure(error),
    };
    let mut body = request.into_body();
    loop {
        let frame = match tokio::time::timeout(UPLOAD_IDLE_TIMEOUT, body.frame()).await {
            Ok(Some(Ok(frame))) => frame,
            Ok(None) => break,
            Ok(Some(Err(_))) => return failure(StatusCode::BAD_REQUEST, "incomplete body"),
            Err(_) => return failure(StatusCode::REQUEST_TIMEOUT, "upload stalled"),
        };
        if let Some(bytes) = frame.data_ref() {
            if let Err(error) = pending.write(bytes) {
                return file_failure(error);
            }
        }
    }
    match tokio::task::spawn_blocking(move || pending.commit()).await {
        Ok(Ok(stored)) => json_response(
            StatusCode::OK,
            json!({ "ok": true, "data": {
                "sha256": stored.hash.as_str(),
                "sizeBytes": stored.size_bytes,
            } }),
        ),
        Ok(Err(error)) => file_failure(error),
        Err(_) => failure(StatusCode::INTERNAL_SERVER_ERROR, "file storage failed"),
    }
}

pub(super) async fn handle_file_get(address: &str, files: ContentFiles) -> HttpResponse {
    let Some(hash) = ContentHash::parse(address) else {
        return failure(StatusCode::BAD_REQUEST, "invalid file address");
    };
    let opened = async {
        let file = tokio::fs::File::open(files.path(&hash)).await?;
        let length = file.metadata().await?.len();
        Ok::<_, std::io::Error>((file, length))
    };
    let (file, length) = match opened.await {
        Ok(opened) => opened,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return failure(StatusCode::NOT_FOUND, "file not found")
        }
        Err(error) => return file_failure(error.into()),
    };
    // A read error ends the stream short of Content-Length, which hyper turns
    // into a broken connection rather than a truncated success.
    let chunks = futures_util::stream::unfold(file.take(length), |mut file| async move {
        let mut chunk = vec![0; DOWNLOAD_CHUNK_BYTES];
        match file.read(&mut chunk).await {
            Ok(0) | Err(_) => None,
            Ok(read) => {
                chunk.truncate(read);
                Some((Ok(Frame::data(Bytes::from(chunk))), file))
            }
        }
    });
    let mut response = Response::new(BoxBody::new(http_body_util::StreamBody::new(chunks)));
    let headers = response.headers_mut();
    headers.insert(CONTENT_LENGTH, length.into());
    headers.insert(
        CONTENT_TYPE,
        hyper::header::HeaderValue::from_static("application/octet-stream"),
    );
    response
}

fn file_failure(error: ContentFileError) -> HttpResponse {
    let status = match error {
        ContentFileError::Empty | ContentFileError::HashMismatch => StatusCode::BAD_REQUEST,
        ContentFileError::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
        ContentFileError::Io(ref io) => {
            tracing::error!(error = %io, "file storage failed");
            return failure(StatusCode::INTERNAL_SERVER_ERROR, "file storage failed");
        }
    };
    failure(status, &error.to_string())
}

fn failure(status: StatusCode, message: &str) -> HttpResponse {
    json_response(status, json!({ "ok": false, "error": message }))
}
