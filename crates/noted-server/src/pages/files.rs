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
use crate::auth::{CsrfMultipart, FilePart, Part, ReadError, SignedIn, upload_timed_out};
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

/// A file that is being written. The handler ends one it refuses with [`Upload::discard`], so the
/// file is gone and the slot free before it answers. Dropping one on the reactor would unlink a
/// file there, so one that is dropped (the client went away and the request was cancelled) is
/// dropped on a thread of its own, and its slot is freed after the file is gone.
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
    /// Removes the file and frees the slot, on the blocking pool, and returns when both are done.
    async fn discard(mut self, state: &AppState) {
        if let Some(file) = self.0.take() {
            // The job cannot fail: it only drops the file.
            let _ = state.blocking(move |_, _| drop(file)).await;
        }
    }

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

/// Reads the bytes of the `file` part into a temporary file; what it holds is given back before
/// it returns anything but the file.
async fn read_file<D: Future<Output = ()>>(
    state: &AppState,
    mut file: Box<FilePart<'_>>,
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
    let end = pump(
        state,
        &mut file,
        deadline.as_mut(),
        (&mut slot, &mut upload),
        &mut head,
    )
    .await;
    if !matches!(end, Ok(Ok(())))
        && let Some(upload) = upload.take()
    {
        upload.discard(state).await;
    }
    if let Err(received) = end? {
        return Ok(Err(received));
    }
    let Some(upload) = upload else {
        return Ok(Err(Received::Refused(Refusal::NoFile)));
    };
    Ok(Ok(Read { upload, name, head }))
}

/// The chunks of the file, into `upload` (made at the first) and the start of them into `head`.
async fn pump<D: Future<Output = ()>>(
    state: &AppState,
    file: &mut FilePart<'_>,
    mut deadline: Pin<&mut D>,
    (slot, upload): (&mut Option<OwnedSemaphorePermit>, &mut Option<Upload>),
    head: &mut Vec<u8>,
) -> Result<Result<(), Received>, PageError> {
    loop {
        let chunk = tokio::select! {
            biased;
            () = deadline.as_mut() => return Ok(Err(Received::Reply(upload_timed_out()))),
            chunk = file.chunk() => chunk,
        };
        let chunk = match chunk {
            Ok(Some(chunk)) if chunk.is_empty() => continue,
            Ok(Some(chunk)) => chunk,
            Ok(None) => return Ok(Ok(())),
            Err(ReadError::TooLarge) => return Ok(Err(Received::Refused(Refusal::TooLarge))),
            Err(ReadError::Reply(reply)) => return Ok(Err(Received::Reply(reply))),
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
            Ok(current) => *upload = Some(current),
            Err(error) => {
                return store_failure(error).map(|refusal| Err(Received::Refused(refusal)));
            }
        }
    }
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
                return Ok(Received::Reply(upload_timed_out()));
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
        () = deadline.as_mut() => Err(upload_timed_out()),
        complete = form.finish() => complete,
    };
    if let Err(reply) = complete {
        upload.discard(state).await;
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
    attach_with(state, user, raw, form).await
}

/// The handler, under the deadline that the extractor started.
async fn attach_with(
    state: AppState,
    user: SignedIn,
    raw: String,
    mut form: CsrfMultipart,
) -> Result<Response, PageError> {
    let id = item::id(&raw)?;
    let mut deadline = std::pin::pin!(tokio::time::sleep_until(form.deadline()));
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

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{
        Router,
        body::{Body, Bytes},
        extract::DefaultBodyLimit,
        http::{Request, header},
        routing::post,
    };
    use futures_util::StreamExt;
    use noted_core::Store;
    use std::collections::BTreeSet;
    use std::convert::Infallible;
    use std::path::Path as FsPath;
    use std::time::Duration;
    use tower::ServiceExt;

    const ITEM: &str = "01M8RQKRF80000000000000001";
    const BOUNDARY: &str = "fake-boundary-unit";

    #[test]
    fn sizes_are_in_powers_of_1000() {
        for (bytes, text) in [
            (0, "0 bytes"),
            (1, "1 byte"),
            (999, "999 bytes"),
            (1000, "1.0 kB"),
            (2_400, "2.4 kB"),
            (9_940, "9.9 kB"),
            (9_950, "10 kB"),
            (812_000, "812 kB"),
            (999_499, "999 kB"),
            (999_500, "1.0 MB"),
            (2_400_000, "2.4 MB"),
            (64 * 1024 * 1024, "67 MB"),
            (5_000_000_000, "5.0 GB"),
        ] {
            assert_eq!(size_text(bytes), text, "{bytes}");
        }
    }

    #[test]
    fn a_stored_type_has_a_word_or_is_shown_as_it_is() {
        assert_eq!(type_word("application/pdf"), "PDF");
        assert_eq!(type_word("Application/PDF"), "PDF");
        assert_eq!(type_word("text/plain"), "Text");
        assert_eq!(
            type_word("application/vnd.openxmlformats-officedocument.wordprocessingml.document"),
            "Document"
        );
        assert_eq!(type_word("application/octet-stream"), "File");
        assert_eq!(
            type_word("application/x-fake-type"),
            "application/x-fake-type"
        );
    }

    fn copy(src: &FsPath, dst: &FsPath) {
        std::fs::create_dir_all(dst).unwrap();
        for entry in std::fs::read_dir(src).unwrap() {
            let entry = entry.unwrap();
            let target = dst.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                copy(&entry.path(), &target);
            } else {
                std::fs::copy(entry.path(), target).unwrap();
            }
        }
    }

    fn paths(root: &FsPath) -> BTreeSet<String> {
        fn walk(dir: &FsPath, root: &FsPath, out: &mut BTreeSet<String>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let rel = path
                    .strip_prefix(root)
                    .unwrap()
                    .to_string_lossy()
                    .into_owned();
                if rel == ".noted" {
                    continue;
                }
                if path.is_dir() {
                    walk(&path, root, out);
                } else {
                    out.insert(rel);
                }
            }
        }
        let mut out = BTreeSet::new();
        walk(root, root, &mut out);
        out
    }

    fn part(name: &str, value: &str) -> Bytes {
        Bytes::from(format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n"
        ))
    }

    /// The handler with a deadline that a test can wait for.
    async fn short(
        State(state): State<AppState>,
        user: SignedIn,
        Path(raw): Path<String>,
        request: Request<Body>,
    ) -> Response {
        match CsrfMultipart::open(request, &state, Duration::from_millis(400)).await {
            Ok(form) => attach_with(state, user, raw, form).await.into_response(),
            Err(reply) => reply,
        }
    }

    /// A store copy, the state over it, and a session that has seen the item's page.
    struct Setup {
        dir: tempfile::TempDir,
        state: AppState,
        cookie: String,
        csrf: String,
        hash: String,
        before: BTreeSet<String>,
    }

    async fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        copy(
            &FsPath::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-v12"),
            dir.path(),
        );
        let state = AppState::new(&crate::ServeConfig {
            store: Store::open(dir.path()).unwrap(),
            bind: "127.0.0.1:0".into(),
            config: Default::default(),
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap();
        let app = crate::router(state.clone());
        let get = |path: &str, cookie: Option<&str>| {
            let mut request = Request::get(path).header("host", "localhost");
            if let Some(cookie) = cookie {
                request = request.header(header::COOKIE, cookie);
            }
            request.body(Body::empty()).unwrap()
        };
        let listing = app.clone().oneshot(get("/items", None)).await.unwrap();
        let cookie = listing.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_owned();
        let page = app
            .clone()
            .oneshot(get(&format!("/items/{ITEM}"), Some(&cookie)))
            .await
            .unwrap();
        let page = axum::body::to_bytes(page.into_body(), 1 << 22)
            .await
            .unwrap();
        let doc = dom_query::Document::from(std::str::from_utf8(&page).unwrap());
        let form = doc.select("form[data-upload]");
        let value = |name: &str| {
            form.select(&format!("input[name={name}]"))
                .attr("value")
                .unwrap()
                .to_string()
        };
        let (csrf, hash) = (value("csrf"), value("hash"));
        let before = paths(dir.path());
        Setup {
            dir,
            state,
            cookie,
            csrf,
            hash,
            before,
        }
    }

    /// Posts `chunks` and then a body that never ends, to the handler with the 400 ms deadline.
    async fn stalled(setup: &Setup, chunks: Vec<Bytes>) -> Response {
        let body = Body::from_stream(
            futures_util::stream::iter(chunks.into_iter().map(Ok::<_, Infallible>))
                .chain(futures_util::stream::pending()),
        );
        let route = Router::new()
            .route("/up/{id}", post(short))
            .layer(DefaultBodyLimit::max(
                (limits::MAX_BLOB_BYTES + limits::MAX_FORM_BYTES) as usize,
            ))
            .with_state(setup.state.clone());
        let request = Request::post(format!("/up/{ITEM}"))
            .header("host", "localhost")
            .header(header::COOKIE, &setup.cookie)
            .header("origin", "http://localhost")
            .header(
                header::CONTENT_TYPE,
                format!("multipart/form-data; boundary={BOUNDARY}"),
            )
            .body(body)
            .unwrap();
        let started = std::time::Instant::now();
        let response = tokio::time::timeout(Duration::from_secs(20), route.oneshot(request))
            .await
            .expect("the deadline ended the request")
            .unwrap();
        assert!(
            started.elapsed() < Duration::from_secs(15),
            "the deadline is 400 ms, the answer took {:?}",
            started.elapsed()
        );
        response
    }

    async fn is_a_timeout(response: Response) {
        assert_eq!(response.status(), StatusCode::REQUEST_TIMEOUT);
        let text = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(&text[..], b"the upload took too long");
    }

    /// What an upload held is given back by the time the handler has answered: its temporary
    /// file is gone and both slots are free. There is no waiting here, on purpose: the answer
    /// must follow the release, or a client that tries again at once could be told that the
    /// server is busy.
    fn nothing_is_held(setup: &Setup) {
        assert_eq!(
            paths(setup.dir.path()),
            setup.before,
            "nothing was left, not even a temporary file"
        );
        let slots: Vec<_> = (0..limits::MAX_BLOB_UPLOADS)
            .map(|_| {
                setup
                    .state
                    .upload_slot()
                    .expect("the slot of the timed out upload is free")
            })
            .collect();
        assert_eq!(slots.len(), limits::MAX_BLOB_UPLOADS);
        assert!(setup.state.upload_slot().is_err());
    }

    fn the_head(setup: &Setup) -> Vec<Bytes> {
        let mut head = Vec::new();
        for (name, value) in [
            ("csrf", &setup.csrf),
            ("hash", &setup.hash),
            ("title", &"Stalled".to_owned()),
        ] {
            head.extend_from_slice(&part(name, value));
        }
        head.extend_from_slice(
            format!(
                "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"stalled.bin\"\r\n\r\n"
            )
            .as_bytes(),
        );
        head.extend_from_slice(&[b's'; 64 * 1024]);
        vec![Bytes::from(head)]
    }

    #[tokio::test]
    async fn a_body_that_stops_arriving_times_out_and_leaves_nothing() {
        let setup = setup().await;
        let response = stalled(&setup, the_head(&setup)).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }

    #[tokio::test]
    async fn a_body_that_stalls_after_the_file_times_out_and_holds_nothing() {
        let setup = setup().await;
        let mut chunks = the_head(&setup);
        // The file ends where another part begins, and that part's header never ends.
        chunks.push(Bytes::from(format!(
            "\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; na"
        )));
        let response = stalled(&setup, chunks).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }

    #[tokio::test]
    async fn a_body_that_stalls_in_the_preamble_times_out_and_holds_nothing() {
        let setup = setup().await;
        let response = stalled(&setup, vec![Bytes::from_static(b"a preamble that goes on")]).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }

    #[tokio::test]
    async fn a_body_that_stalls_in_the_first_header_block_times_out_and_holds_nothing() {
        let setup = setup().await;
        let head = format!("--{BOUNDARY}\r\nContent-Disposition: form-data; na");
        let response = stalled(&setup, vec![Bytes::from(head)]).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }

    #[tokio::test]
    async fn a_body_that_stalls_inside_the_csrf_part_times_out_and_holds_nothing() {
        let setup = setup().await;
        let half = &setup.csrf[..setup.csrf.len() / 2];
        let head =
            format!("--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"csrf\"\r\n\r\n{half}");
        let response = stalled(&setup, vec![Bytes::from(head)]).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }

    #[tokio::test]
    async fn a_body_that_stalls_between_parts_after_the_token_times_out_and_holds_nothing() {
        let setup = setup().await;
        // The token part is complete once the next boundary has begun: the extractor is done
        // and the handler waits for the header block of the second part.
        let head = format!(
            "{}--{BOUNDARY}\r\nContent-Disposition: form-data; na",
            std::str::from_utf8(&part("csrf", &setup.csrf)).unwrap()
        );
        let response = stalled(&setup, vec![Bytes::from(head)]).await;
        is_a_timeout(response).await;
        nothing_is_held(&setup);
    }
}
