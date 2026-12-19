//! `POST /items/{id}/files`: attaches an uploaded file to an item (§5.6 "Upload", D45).
//!
//! The extractor [`CsrfMultipart`] has checked the request before this handler runs. The file
//! goes to `Store::blob_writer` piece by piece, so no more than a piece is ever in memory, and
//! it is sealed and attached only when it has arrived whole.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Redirect, Response};
use noted_core::{
    BlobWriter, Expect, ItemId, StoreError, limits,
    ops::{self, OpError, StoredFile},
};
use std::future::Future;
use std::io::Write;
use std::pin::Pin;
use tokio::sync::OwnedSemaphorePermit;

use crate::app::AppState;
use crate::auth::{CsrfMultipart, FilePart, Part, SignedIn};
use crate::pages::item::{self, Draft, ShowQuery, Typed};
use crate::pages::layout::PageError;

/// A file input cannot be refilled, so a refused upload asks for the file again.
const CHOOSE_AGAIN: &str = "choose the file again";

/// The short word for a stored media type that the file card shows (`PDF`, `Text`); a type that
/// has none is shown as it is stored.
pub(super) fn type_word(media_type: &str) -> String {
    match media_type.to_ascii_lowercase().as_str() {
        "application/pdf" => "PDF",
        "image/png" => "PNG",
        "image/jpeg" => "JPEG",
        "image/gif" => "GIF",
        "image/webp" => "WebP",
        "image/svg+xml" => "SVG",
        "text/plain" => "Text",
        "text/markdown" => "Markdown",
        "text/csv" => "CSV",
        "text/html" => "HTML",
        "application/json" => "JSON",
        "application/xml" => "XML",
        "application/zip" => "ZIP",
        "application/gzip" => "gzip",
        "application/msword"
        | "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        | "application/vnd.oasis.opendocument.text" => "Document",
        "application/vnd.ms-powerpoint"
        | "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        | "application/vnd.oasis.opendocument.presentation"
        | "application/vnd.apple.keynote" => "Presentation",
        "application/vnd.ms-excel"
        | "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        | "application/vnd.oasis.opendocument.spreadsheet" => "Spreadsheet",
        "application/octet-stream" => "File",
        _ => return media_type.to_owned(),
    }
    .to_owned()
}

/// A size for people: `812 bytes`, `2.4 MB` (powers of 1000, one decimal below 10).
pub(super) fn size_text(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} byte{}", if bytes == 1 { "" } else { "s" });
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = "kB";
    for next in ["MB", "GB"] {
        if value.round() < 1000.0 {
            break;
        }
        value /= 1000.0;
        unit = next;
    }
    if value < 9.95 {
        format!("{value:.1} {unit}")
    } else {
        format!("{value:.0} {unit}")
    }
}

/// What the handler tells the person when it draws the page again.
enum Refusal {
    Stale,
    TooLarge,
    NoFile,
    Busy,
    Other(String),
}

impl Refusal {
    fn status(&self) -> StatusCode {
        match self {
            Self::Stale => StatusCode::CONFLICT,
            Self::TooLarge => StatusCode::PAYLOAD_TOO_LARGE,
            Self::NoFile | Self::Other(_) => StatusCode::UNPROCESSABLE_ENTITY,
            Self::Busy => StatusCode::SERVICE_UNAVAILABLE,
        }
    }

    fn reason(&self) -> String {
        match self {
            Self::Stale => format!("the item changed since the page was loaded; {CHOOSE_AGAIN}"),
            Self::TooLarge => format!(
                "the file is larger than {} MiB; {CHOOSE_AGAIN}",
                limits::MAX_BLOB_BYTES >> 20
            ),
            Self::NoFile => "choose a file".into(),
            Self::Busy => format!("busy, try again; {CHOOSE_AGAIN}"),
            Self::Other(reason) => format!("{reason}; {CHOOSE_AGAIN}"),
        }
    }
}

/// What came of the request when it did not end in a refusal that the handler draws.
enum Received {
    Stored(StoredFile),
    Refused(Refusal),
    Reply(Response),
}

/// A file that has arrived whole into a temporary file; nothing is written under its name yet.
struct Read {
    upload: Upload,
    name: String,
    head: Vec<u8>,
}

struct UploadFile {
    writer: BlobWriter,
    // Field order matters: the temporary file is closed and removed before the slot is free.
    _slot: OwnedSemaphorePermit,
}

/// A file that is being written. Dropping it on the reactor would unlink a file there, so an
/// abandoned one is dropped on a thread of its own, and its slot is freed after the file is gone.
struct Upload(Option<UploadFile>);

impl Drop for Upload {
    fn drop(&mut self) {
        if let Some(file) = self.0.take() {
            // When no thread can be made, the closure and so the file are dropped right here.
            let _ = std::thread::Builder::new()
                .name("noted-upload-cleanup".into())
                .spawn(move || drop(file));
        }
    }
}

impl Upload {
    // Only the blocking jobs below take the file out of the guard.
    fn append(mut self, chunk: &[u8]) -> Result<Self, StoreError> {
        let Some(mut file) = self.0.take() else {
            return Err(StoreError::Io(std::io::Error::other("unfinished upload")));
        };
        if chunk.len() as u64 > limits::MAX_BLOB_BYTES - file.writer.size() {
            return Err(StoreError::TooLarge {
                limit: limits::MAX_BLOB_BYTES,
            });
        }
        file.writer.write_all(chunk)?;
        self.0 = Some(file);
        Ok(self)
    }

    fn seal(
        mut self,
        store: &noted_core::Store,
        name: &str,
        head: &[u8],
    ) -> Result<StoredFile, OpError> {
        let file = self
            .0
            .take()
            .ok_or_else(|| StoreError::Io(std::io::Error::other("unfinished upload")))?;
        let UploadFile { writer, _slot } = file;
        ops::seal_file(store, writer, name, head)
    }
}

fn store_failure(error: StoreError) -> Result<Refusal, PageError> {
    match error {
        StoreError::TooLarge { .. } => Ok(Refusal::TooLarge),
        other => Err(PageError::Store(other)),
    }
}

/// Reads the bytes of the `file` part into the store and seals them.
async fn read_file<D: Future<Output = ()>>(
    state: &AppState,
    mut file: FilePart<'_>,
    mut deadline: Pin<&mut D>,
) -> Result<Result<Read, Received>, PageError> {
    let name = match file.file_name.as_deref() {
        Some(name) if !name.trim().is_empty() => name.to_owned(),
        _ => return Ok(Err(Received::Refused(Refusal::NoFile))),
    };
    let Ok(slot) = state.upload_slot() else {
        return Ok(Err(Received::Refused(Refusal::Busy)));
    };
    let mut slot = Some(slot);
    let mut upload: Option<Upload> = None;
    let mut head = Vec::with_capacity(limits::FILE_HEAD_BYTES);
    loop {
        let chunk = tokio::select! {
            biased;
            () = deadline.as_mut() => {
                return Ok(Err(Received::Reply(
                    (StatusCode::REQUEST_TIMEOUT, "the upload took too long").into_response(),
                )));
            }
            chunk = file.chunk() => chunk,
        };
        let chunk = match chunk {
            Ok(Some(chunk)) if chunk.is_empty() => continue,
            Ok(Some(chunk)) => chunk,
            Ok(None) => break,
            Err(error) if error.status() == StatusCode::PAYLOAD_TOO_LARGE => {
                return Ok(Err(Received::Refused(Refusal::TooLarge)));
            }
            Err(error) => return Ok(Err(Received::Reply(error.into_response()))),
        };
        head.extend_from_slice(&chunk[..chunk.len().min(limits::FILE_HEAD_BYTES - head.len())]);
        let current = match upload.take() {
            Some(current) => current,
            None => {
                let slot = slot
                    .take()
                    .ok_or_else(|| PageError::BadRequest("upload".into()))?;
                state
                    .blocking(move |store, _| {
                        store.blob_writer().map(|writer| {
                            Upload(Some(UploadFile {
                                writer,
                                _slot: slot,
                            }))
                        })
                    })
                    .await?
            }
        };
        match state.blocking(move |_, _| current.append(&chunk)).await {
            Ok(current) => upload = Some(current),
            Err(error) => {
                return store_failure(error).map(|refusal| Err(Received::Refused(refusal)));
            }
        }
    }
    let Some(upload) = upload else {
        return Ok(Err(Received::Refused(Refusal::NoFile)));
    };
    Ok(Ok(Read { upload, name, head }))
}

/// Reads the whole request: the fields, then the file, then that the body is complete, and only
/// then names the file in the store; a body that is cut short leaves nothing but a removed
/// temporary file.
async fn receive<D: Future<Output = ()>>(
    state: &AppState,
    form: &mut CsrfMultipart,
    mut deadline: Pin<&mut D>,
) -> Result<Received, PageError> {
    let received = loop {
        let part = tokio::select! {
            biased;
            () = deadline.as_mut() => {
                return Ok(Received::Reply(
                    (StatusCode::REQUEST_TIMEOUT, "the upload took too long").into_response(),
                ));
            }
            part = form.next_part() => part,
        };
        match part {
            Err(reply) => break Err(Received::Reply(reply)),
            Ok(Part::Field) => continue,
            Ok(Part::End) => break Err(Received::Refused(Refusal::NoFile)),
            Ok(Part::File(file)) => break read_file(state, file, deadline.as_mut()).await?,
        }
    };
    let Read { upload, name, head } = match received {
        Ok(read) => read,
        Err(received) => return Ok(received),
    };
    let complete = tokio::select! {
        biased;
        () = deadline.as_mut() => {
            return Ok(Received::Reply(
                (StatusCode::REQUEST_TIMEOUT, "the upload took too long").into_response(),
            ));
        }
        complete = form.finish() => complete,
    };
    if let Err(reply) = complete {
        return Ok(Received::Reply(reply));
    }
    match state
        .blocking(move |store, _| upload.seal(store, &name, &head))
        .await
    {
        Ok(stored) => Ok(Received::Stored(stored)),
        Err(OpError::Store(error)) => store_failure(error).map(Received::Refused),
        Err(error) => Ok(Received::Refused(Refusal::Other(error.to_string()))),
    }
}

/// `POST /items/{id}/files`: stores the uploaded file and attaches it to the item (D45).
pub async fn attach_file(
    State(state): State<AppState>,
    user: SignedIn,
    Path(raw): Path<String>,
    form: CsrfMultipart,
) -> Result<Response, PageError> {
    attach_with(
        state,
        user,
        raw,
        form,
        tokio::time::sleep(limits::BLOB_UPLOAD_TIMEOUT),
    )
    .await
}

async fn attach_with(
    state: AppState,
    user: SignedIn,
    raw: String,
    mut form: CsrfMultipart,
    deadline: impl Future<Output = ()>,
) -> Result<Response, PageError> {
    let id = item::id(&raw)?;
    let mut deadline = std::pin::pin!(deadline);
    state
        .blocking(move |store, _| item::load(store, id).map(|_| ()))
        .await?;
    let received = receive(&state, &mut form, deadline.as_mut()).await?;
    let fields = form.fields().clone();
    let refusal = match received {
        Received::Reply(reply) => return Ok(reply),
        Received::Refused(refusal) => refusal,
        Received::Stored(stored) => {
            let hash = fields.hash.as_deref().and_then(|h| h.parse().ok());
            match attach(&state, &user, id, stored, fields.title.clone(), hash).await? {
                Ok(rid) => {
                    return Ok(Redirect::to(&format!("/items/{id}#resource-{rid}")).into_response());
                }
                Err(refusal) => refusal,
            }
        }
    };
    let draft = Draft {
        status: refusal.status(),
        reason: refusal.reason(),
        hash: fields.hash,
        typed: Typed::Attach {
            title: fields.title,
        },
    };
    item::render_item(
        state,
        user,
        id,
        ShowQuery::default(),
        draft.status,
        Some(draft),
    )
    .await
}

/// Adds the resource, as the version the form showed; a refusal is something to say on the page.
async fn attach(
    state: &AppState,
    user: &SignedIn,
    id: ItemId,
    stored: StoredFile,
    title: Option<String>,
    hash: Option<noted_core::Hash>,
) -> Result<Result<String, Refusal>, PageError> {
    let Some(hash) = hash else {
        return Ok(Err(Refusal::Other("invalid item version".into())));
    };
    let actor = user.actor.clone();
    let written = state
        .blocking(move |store, _| {
            ops::attach_file(store, &id, &stored, title, Expect::Hash(hash), &actor)
        })
        .await;
    match written {
        Ok((rid, _)) => Ok(Ok(rid)),
        Err(error) if error.is_stale() => Ok(Err(Refusal::Stale)),
        Err(OpError::NotFound(_)) => Err(PageError::NotFound),
        Err(error @ OpError::Store(_)) => Err(error.into()),
        Err(error) => Ok(Err(Refusal::Other(error.to_string()))),
    }
}
