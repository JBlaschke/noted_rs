# WP-60(b) — Security review

Reviewed `991040d5c2c079e11178c9887c2b9ae671d6b400`. High means possible
whole-store exposure or compromise of a reusable credential. Medium means a
security control fails under the stated conditions, with more limited impact
or prerequisites. Evidence is from source control flow and the existing tests;
browser and deployment effects below are reasoned from that evidence.

## Findings

### SEC-1 — High: a public-facing proxy can expose the no-auth dashboard

**Requirement:** D18, §10.1 and the WP-60 threat model reserve no-auth mode for
local use. The listener rule alone does not enforce that boundary across a proxy.

**Evidence:** `crates/noted-server/src/app.rs:50–82` requires users only when
the *backend listener* is non-loopback. It independently adds the host of a
configured public `base_url` to the Host allowlist. The proxy-facing Host then
passes `guard.rs::host_check`; `auth.rs::page_session` and `Auth::lookup`
establish a local identity on an ordinary page GET without a password when the
users list is empty. `auth.rs::check_token` also admits bearerless API requests
in this mode when tokens are empty. The existing non-loopback startup test
checks the bind rule, not whether a public origin may opt into local identity.

**Impact:** A TLS reverse proxy forwarding the allowed public Host to a
loopback backend without users can expose the whole dashboard. Its CSRF token
protects form origin, not access to the store. The API is also open if no tokens
are configured. This requires an externally reachable forwarding deployment;
a standalone loopback listener is still locally bound.

**Remedy:** Require users for an explicitly public origin, even on a loopback
backend. Make no-auth Host policy local-only by default; define a separate,
explicit trust policy if deployments need an authenticating proxy. Validate
the combination at startup and document the proxy boundary.

### SEC-2 — High: credentialed HTTP has no transport guard

**Requirement:** D18 and §10.1 intend TLS for public service and ordinary HTTP
for local use. The client and startup contracts leave that transport boundary
largely to operator configuration.

**Evidence:** `crates/noted-sync/src/remote.rs:94–121,124–145,235–249` accepts
HTTP at any host, constructs a bearer header, and adds it to requests without a
scheme check. `crates/noted/src/cmd/sync.rs::clone` and `::login` use that same
constructor, including for an explicitly configured endpoint. On the dashboard
side, `crates/noted-server/src/app.rs::AppState::for_addr` permits a non-loopback
bind with users and no `base_url`; `auth.rs::cookie` then omits `Secure`.
`crates/noted-server/src/lib.rs::start` serves plain HTTP behind the expected
TLS terminator. Endpoint binding, `HeaderValue::set_sensitive` and disabled
redirects protect different parts of credential handling.

**Impact:** With a non-local cleartext endpoint, a network observer can see a
reusable full-store API token. A directly exposed cleartext dashboard similarly
puts login credentials and the session cookie at risk. The normal HTTPS proxy
deployment with a protected backend channel does not have this exposure.

**Remedy:** Refuse bearer credentials over non-loopback HTTP by default and
retain ordinary loopback HTTP. Require an HTTPS public origin for exposed
password sign-in and make the deployment contract explicit about restricting
the backend listener to the TLS proxy or a protected network.

### SEC-3 — Medium: invalidated sessions can return after credential rollback

**Requirement:** §10.1 says removing the user or changing the password hash
invalidates sessions on restart.

**Evidence:** `crates/noted-server/src/auth.rs::Auth::load` loads all rows from
disk without access to the current users. `Auth::lookup` rejects a row while
its credential fingerprint differs; `Auth::update` prunes only by expiry.
`crates/noted-server/tests/server_security.rs::expiry_and_credential_rotation_reject_old_sessions`
already demonstrates both properties: the rotated config rejects the original
session at lines 523–531, and the original config accepts that session for the
expiry test at lines 532–547. That test changes only the row's expiry before
opening the original config.

**Impact:** An unexpired cookie can regain access when an operator restores
the exact prior credential entry after a rotation or removal. A restart with
the new credentials rejects the session but does not durably revoke it.

**Remedy:** While holding the session ownership lock at startup, discard and
atomically persist removal of rows whose actor/fingerprint no longer matches
the configuration. Fail closed if the revocation cannot be persisted.

### SEC-4 — Medium: dashboard archives can initiate browser network traffic

**Requirement:** D16 and §8 describe a self-contained archive with guarded
asset fetching. §8 permits failed assets to remain as links; it does not
distinguish an explicit link from an automatically loaded subresource.

**Evidence:** `crates/noted-archive/src/inline.rs::Assets::data` returns the
original resolved URL after a failed asset load and `inline_resolved` places
it back into image attributes. The stylesheet fallback likewise writes an
external `href`. The existing
`crates/noted-archive/tests/archive.rs::oversized_asset_warned_once_and_left_as_link`
uses ordinary images and checks that the archived bytes retain the external
URL. `private_addresses_refused_before_get_on_initial_redirect_and_asset`
independently verifies server-side refusal. At delivery,
`crates/noted-server/src/pages/blobs.rs:59–83` sets CSP to `sandbox` only;
`crates/noted-server/src/guard.rs::security_headers` preserves that header.
`crates/noted-server/tests/blobs.rs::archived_fixture_requires_session_and_serves_html_inline`
asserts that exact policy for an ordinary signed-in response.
Sandboxing constrains document privileges, but does not itself restrict
subresource origins.

**Impact:** Viewing an archive can contact third parties or destinations on
the viewer's network, subject to browser policy. This can reveal archive
opens and loses the offline property. The browser traffic is separate from
the checked server fetch; it does not show a server-side address-check bypass.

**Remedy:** Keep the sandbox and add a default-deny resource policy for
archive documents, allowing the inlined data resources and styles they need.
Represent failed loads as inert placeholders or explicit links. Apply the
delivery policy to synced blobs too, since their origin is not established by
the response MIME type.

### SEC-5 — Medium: local archive open has no untrusted-content boundary

**Requirement:** D16 and §8 treat archives as captured remote content and
give browser delivery a sandbox. The TUI open contract in §9 does not
specify equivalent isolation for local delivery.

**Evidence:** `crates/noted-tui/src/worker.rs::StoreJobs::open_blob` verifies
the bytes, fetches a verified lazy copy if necessary, then returns the raw
filesystem path. `crates/noted-tui/src/app.rs:514,847–862` turns `BlobReady`
into an OS file open. No MIME or presentation decision is applied at handoff.
The byte hash establishes integrity, not provenance or safe rendering.
`crates/noted-archive/src/lib.rs:175–200` also intentionally accepts helper
HTML as written and preserves non-HTML response bodies. The existing
`crates/noted/tests/local.rs::archive_transfers_between_clones_and_opens_offline`
checks the local path and bytes, not isolation in the selected viewer.

**Impact:** Where the OS selects a viewer that interprets the archive as an
active document, an ordinary TUI open can run with that viewer's local-file
and network policies instead of the dashboard's sandbox and download rules.
The effect depends on the OS, file association and content type.

**Remedy:** Open untrusted archives through a controlled offline preview with
the same isolation and type policy as the dashboard, or expose unsafe types
only as explicit saves. Keep verified lazy fetching independent of the
presentation decision.

### SEC-6 — Medium: dashboard archive work lacks a host-owned ceiling

**Requirement:** D22 and §8 bound archive resource use. §4.5 makes the byte
budget configurable in a synced document; the design does not specify a host
ceiling for the server's execution budget.

**Evidence:** `crates/noted-server/src/pages/item.rs::resource_post` submits
archive work to the general blocking pool and reads `[archive].max_bytes`
from synced `noted.toml`. `crates/noted-archive/src/lib.rs::ArchiveOptions::from_config`
copies that value into the total decoded download budget; `Download::get`
applies a per-fetch cap. The final blob cap at `archive_url_with:202–209`
does not cap aggregate downloads or simultaneous jobs. There is no archive
admission limit before the blocking submission. Also,
`crates/noted-archive/src/fetch.rs::HttpFetcher::resolve_with_timeout` bounds
the caller's wait but leaves the resolver thread running until the OS lookup
returns. The host approval check on argv in `ArchiveOptions::from_config`
does not cover these budgets.

**Impact:** Concurrent archives, high synced byte budgets or slow resolver
work can create memory, network and thread pressure on the dashboard, even
when individual fetches obey their bounds. This is a resource isolation gap
for work requested by signed-in users.

**Remedy:** Clamp synced preferences to an operator-owned aggregate budget,
limit concurrent archive work before spawning blocking jobs, and use bounded
resolver capacity whose slots remain charged until the underlying work ends.

### SEC-7 — Medium: pending blob uploads occupy shared blocking workers

**Requirement:** D19/D22 keep store operations off the reactor and bound
request resource use. §7.1 specifies a byte limit, with no separate policy
for upload time or concurrent in-flight writers.

**Evidence:** `crates/noted-server/src/api.rs::put_blob` joins the receipt of
the network body with an `AppState::blocking` job. The job opens a temporary
writer and waits in `rx.blocking_recv()` between chunks. Neither that path nor
`crates/noted-server/src/app.rs::AppState::blocking` has an upload deadline or
admission bound. The one-slot channel bounds buffering, and the end marker
and drop behavior prevent publishing an incomplete body. Shutdown's grace
period in `crates/noted-server/src/lib.rs::start` only applies on shutdown.

**Impact:** Slow or hung authorized transfers that are still below the byte
limit can tie up workers shared with page reads, other store work and password
checks. Enough simultaneous stalled work can prevent ordinary use while the
server remains up.

**Remedy:** Reserve bounded upload capacity before opening a temporary writer,
and apply a body idle or absolute deadline that closes the channel and drops
the writer without publishing. Keep short store/auth work serviceable when
the upload budget is occupied.

### SEC-8 — Medium: archive URLs can copy credentials into logs and artifacts

**Requirement:** The repo's credential-handling rule excludes secrets from
logs. §8 specifies source provenance and asset warnings without defining safe
URL display or persistence.

**Evidence:** `crates/noted-core/src/item.rs::is_http_url` accepts an authority
with userinfo. `crates/noted-archive/src/lib.rs::Download::addresses` checks
scheme and destinations but does not reject userinfo; `Download::get` carries
the effective URL forward, and archive errors can format the full URL.
`crates/noted-archive/src/inline.rs:94–96,391–396` formats the full asset URL
into warnings and writes the effective source URL into the HTML comment.
`crates/noted/src/cmd/archive.rs:64–67` logs those warnings; the generated
HTML is published through `crates/noted-archive/src/lib.rs:209–218` as a
syncable blob.

**Impact:** URL userinfo or sensitive query parameters, including ones in a
fetched page's asset URLs or in a redirect's effective URL, can leave their
original context and persist in diagnostics or syncable archive provenance.
This is separate from the sync client's redaction of its own API bearer.

**Remedy:** Reject userinfo at the archive URL boundary, including redirects
and assets. Use a credential-safe URL representation for warnings, errors
and generated provenance (including removing query and fragment where not
needed). Keep request URLs separate from those rendered into diagnostics or
written into generated archives.

## Coverage and limits

- **Routing, auth and session lifecycle.** Traced `app.rs::router_with_api`
  into the Host check, page identity and bearer middleware, then `auth.rs`
  from password verification and lockout through persisted sessions, logout
  and `events.rs::page_events`. `crates/noted-server/tests/server_security.rs`
  covers signed-out dashboard and API, ordinary sign-in, stored hashes and
  mode, restart, logout, expiry, credential rotation, SSE termination and lock
  ownership. The health sequence and static assets are intentionally public.
- **Form origins and Host.** Audited the route table's mutating page
  extractors and `pages/login.rs::login`; both `CsrfForm` and login call the
  state-aware `guard.rs::request_same_site`. It requires at least one browser
  origin signal, requires both to agree when supplied, and compares the
  configured scheme and Host/effective port. `server_security.rs` covers Host
  and form checks; `tree_items.rs::authenticated_editor_round_trip_and_stage_tick`
  covers ordinary signed-in writes.
- **Markdown.** `render.rs::render_markdown` sanitizes completed HTML before
  `pages/item.rs::detail` inserts it. `crates/noted-server/tests/render.rs`
  covers raw HTML in `sanitized_markup_and_literal_code`, and the deliberate
  sanitizer additions in `markdown_extensions`. Resource links rendered
  separately require HTTP(S) and are escaped by maud.
- **Archive fetch, configuration and publication.** Traced the CLI, TUI and
  dashboard through `ArchiveOptions` and `archive_url_with`, then through
  hash-conditional `ops::set_archive`. The default HTTP path checks every
  address for each page, redirect and asset hop, gives the connector only
  checked addresses, and disables proxy and automatic redirects. The
  dashboard clears helper argv unless server configuration allows private
  fetching; the complete host-approved argv must also match.
  `crates/noted-archive/tests/{archive,command,http}.rs` cover pinned fetches,
  destination refusal, argv approval, byte accounting, deadlines, helper
  supervision and keeping blob bytes on metadata write failure.
  `crates/noted-server/tests/tree_items.rs::resource_forms_recover_from_refusal_and_edit_during_download`
  covers the dashboard's publishing precondition.
- **Blob delivery.** Traced `pages/blobs.rs::blob`,
  `api.rs::{get_blob,put_blob,blob_response}`, `Store::open_blob` and
  `noted_sync::remote::fetch_blob`. The dashboard uses a raw `Uri`, method and
  headers here rather than the §5.6 `Path<String>` sketch, so it can require
  canonical hash spelling and handle HEAD/ranges.
  `crates/noted-server/tests/{blobs,sync_api}.rs` cover ordinary signed-in and
  signed-out fixture delivery, sandbox/nosniff, MIME/attachment policy, and
  verified streaming. The TUI's corresponding open path is covered in SEC-5.
- **Credential storage and sync client.** Traced
  `crates/noted/src/cmd/{server_admin,sync}.rs`,
  `crates/noted-sync/src/{remote,state}.rs` and server config/auth. Admin
  writes hash-only config under an advisory lock. The client reads the token
  from private state, binds it to a canonical endpoint and disables redirects.
  `crates/noted/tests/{server_commands,sync_commands}.rs` and
  `crates/noted-sync/tests/transport.rs` cover token admin, display/endpoint
  validation, private storage/binding and replacement.

Runtime evidence comes from the existing workspace tests using in-process
routers, loopback fixtures and canned responses. The known-good archive
fixture also passed a focused run: signed-out requests redirect to login;
ordinary sign-in permits a GET that delivers the exact fixture bytes with the
sandbox header. Browser/OS rendering, production proxies and TLS deployment,
live DNS/egress, dependency advisories and internals, and the behavior of
operator-selected archive helpers were not independently verified. No new
requests, payloads, or test fixtures were added.
