use std::collections::HashMap;
use std::io::Read;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

use noted_archive::{
    ArchiveError, ArchiveOptions, Fetch, FetchRequest, FetchResponse, archive_url, archive_url_with,
};
use noted_core::{DocPath, Expect, Hash, Store, limits};

const ORIGIN: &str = "https://site.test/";

#[derive(Default)]
struct Canned {
    routes: HashMap<String, FetchResponse>,
    requests: Mutex<Vec<FetchRequest>>,
    delay: Duration,
}

impl Canned {
    fn route(&mut self, path: &str, status: u16, location: Option<&str>, ty: &str, body: &[u8]) {
        self.routes.insert(
            path.into(),
            FetchResponse {
                status,
                location: location.map(str::to_owned),
                content_type: Some(ty.into()),
                body: body.to_vec(),
            },
        );
    }
    fn ok(&mut self, path: &str, ty: &str, body: &[u8]) {
        self.route(path, 200, None, ty, body);
    }
    fn redirect(&mut self, path: &str, to: &str) {
        self.route(path, 302, Some(to), "text/plain", b"");
    }
}

impl Fetch for Canned {
    fn resolve(&self, host: &str) -> Result<Vec<IpAddr>, ArchiveError> {
        let mut addrs = vec!["8.8.8.8".parse().unwrap()];
        if host == "mixed.test" {
            addrs.push("127.0.0.1".parse().unwrap());
        }
        Ok(addrs)
    }
    fn get(&self, req: &FetchRequest) -> Result<FetchResponse, ArchiveError> {
        self.requests.lock().unwrap().push(req.clone());
        let response = self
            .routes
            .get(req.url.path())
            .unwrap_or_else(|| panic!("unexpected GET {}", req.url));
        std::thread::sleep(self.delay);
        Ok(response.clone())
    }
}

fn store() -> (tempfile::TempDir, Store) {
    let dir = tempfile::tempdir().unwrap();
    let s = Store::init(dir.path(), "archive test").unwrap();
    (dir, s)
}

fn bytes(s: &Store, hash: &Hash) -> Vec<u8> {
    let mut out = Vec::new();
    s.open_blob(hash)
        .unwrap()
        .unwrap()
        .read_to_end(&mut out)
        .unwrap();
    out
}

#[test]
fn redirected_html_and_stylesheet_use_effective_bases_and_deduplicate() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    net.redirect("/", "docs/article");
    net.ok("/docs/article", "Text/HTML; charset=UTF-8", br#"<title>  Example </title><meta http-equiv=' ReFrEsH ' content='0'><script>active()</script><link rel='StyleSheet' media='print' href='main.css'><link rel='shortcut icon' href='../static/a.png'><p onmouseover='active()' style="background:url(../static/b.png)"><img src='../static/a.png' onerror='active()'><img src='../static/a.png'>"#);
    net.redirect("/docs/main.css", "../assets/css/site.css");
    net.ok(
        "/assets/css/site.css",
        "text/css",
        br#"p{background:url('../../static/a.png')} q{content:'</style>'}"#,
    );
    net.ok("/static/a.png", "image/png", b"a");
    net.ok("/static/b.png", "image/png", b"b");
    let result = archive_url_with(&s, ORIGIN, &ArchiveOptions::default(), &net).unwrap();
    let html = String::from_utf8(bytes(&s, &result.blob)).unwrap();
    assert_eq!(result.title.as_deref(), Some("Example"));
    assert!(result.warnings.is_empty());
    assert!(html.contains("archived from https://site.test/docs/article at"));
    assert_eq!(html.matches("data:image/png;base64,YQ==").count(), 4);
    assert!(html.contains("data:image/png;base64,Yg=="));
    assert!(html.contains("<style media=\"print\">"));
    for removed in [
        "<script",
        "active()",
        "onmouseover",
        "onerror",
        "ReFrEsH",
        "main.css",
        "'</style>'",
    ] {
        assert!(!html.contains(removed), "{removed}");
    }
    assert_eq!(net.requests.lock().unwrap().len(), 6);
    let meta = s.blob_meta(&result.blob).unwrap().unwrap();
    assert_eq!(meta.sha256, Hash::of(html.as_bytes()));
    assert_eq!(meta.size, html.len() as u64);
    assert_eq!(meta.file_name.as_deref(), Some("article.html"));
    assert_eq!(meta.media_type, "text/html");
}

#[test]
fn legacy_page_and_linked_stylesheets_decode_while_standalone_css_stays_raw() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    net.ok("/", "text/html", b"<meta http-equiv=Content-Type content='text/html; charset=windows-1252'><title>R\xe9sum\xe9</title><link rel=stylesheet href='header.css'><link rel=stylesheet href='decl.css'><link rel=stylesheet href='inherit.css'>");
    let header_css = b"p:before{content:'\xa3\xf3d\xbc'}";
    net.ok(
        "/header.css",
        "text/css; note=\"ignore;charset=utf-8\"; CHARSET=\"iso-8859-2\"",
        header_css,
    );
    net.ok(
        "/decl.css",
        "text/css",
        b"@charset \"iso-8859-2\";b:before{content:'\xa1'}",
    );
    net.ok("/inherit.css", "text/css", b"i:before{content:'\x80'}");
    let page = archive_url_with(&s, ORIGIN, &Default::default(), &net).unwrap();
    let html = String::from_utf8(bytes(&s, &page.blob)).unwrap();
    assert!(page.warnings.is_empty());
    assert_eq!(page.title.as_deref(), Some("Résumé"));
    for content in ["Łódź", "Ą", "€", r#"<head><meta charset="utf-8">"#] {
        assert!(html.contains(content), "{html}");
    }
    for removed in ["\u{fffd}", "@charset", "windows-1252", "http-equiv"] {
        assert!(!html.contains(removed), "{html}");
    }
    let css = archive_url_with(
        &s,
        "https://site.test/header.css",
        &Default::default(),
        &net,
    )
    .unwrap();
    assert_eq!(css.media_type, "text/css");
    assert_eq!(css.blob, Hash::of(header_css));
    assert_eq!(bytes(&s, &css.blob), header_css);
}

#[test]
fn base_href_srcset_and_changed_asset_are_resolved_per_archive() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    net.ok("/","text/html",br#"<base href='/assets/'><style>/* url(no.png) */ q{content:'url(no.png)'}</style><picture><source srcset='a.svg#one 1x, a.svg#two 2x'><img src='a.svg' srcset='data:image/png;base64,Yg== 1x, a.svg 2x'></picture>"#);
    for (raw, expected) in [(b"a", "YQ=="), (b"b", "Yg==")] {
        net.ok("/assets/a.svg", "image/svg+xml", raw);
        let page = archive_url_with(&s, ORIGIN, &Default::default(), &net).unwrap();
        let html = String::from_utf8(bytes(&s, &page.blob)).unwrap();
        assert!(page.warnings.is_empty());
        assert_eq!(
            html.matches(&format!("data:image/svg+xml;base64,{expected}"))
                .count(),
            4
        );
        assert!(html.contains("#one 1x"));
        assert!(html.contains("#two 2x"));
    }
    assert_eq!(net.requests.lock().unwrap().len(), 4);
}

#[test]
fn private_addresses_refused_before_get_on_initial_redirect_and_asset() {
    let (_dir, s) = store();
    for host in [
        "127.0.1.2",
        "10.1.2.3",
        "169.254.1.2",
        "[::1]",
        "[fe80::1]",
        "[fd00::1]",
        "[::ffff:192.168.0.1]",
        "mixed.test",
    ] {
        let target = format!("https://{host}/secret");
        let mut net = Canned::default();
        assert!(matches!(
            archive_url_with(&s, &target, &Default::default(), &net),
            Err(ArchiveError::Forbidden { .. })
        ));
        assert!(net.requests.lock().unwrap().is_empty());
        net.redirect("/", &target);
        assert!(matches!(
            archive_url_with(&s, ORIGIN, &Default::default(), &net),
            Err(ArchiveError::Forbidden { .. })
        ));
        net.ok(
            "/",
            "text/html",
            format!("<img src='{target}'><img src='redirect'>").as_bytes(),
        );
        net.redirect("/redirect", &target);
        let page = archive_url_with(&s, ORIGIN, &Default::default(), &net).unwrap();
        assert_eq!(page.warnings.len(), 2);
        assert!(
            page.warnings
                .iter()
                .all(|warning| warning.contains("not a public address"))
        );
        assert_eq!(net.requests.lock().unwrap().len(), 3);
    }
}

#[test]
fn oversized_asset_warned_once_and_left_as_link() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    net.ok("/", "text/html", b"<img src='large'><img src='large'>");
    net.ok(
        "/large",
        "image/png",
        &vec![0; limits::ARCHIVE_MAX_ASSET_BYTES as usize + 1],
    );
    let page = archive_url_with(&s, ORIGIN, &Default::default(), &net).unwrap();
    assert_eq!(page.warnings.len(), 1);
    assert!(page.warnings[0].contains("large"));
    assert_eq!(
        String::from_utf8(bytes(&s, &page.blob))
            .unwrap()
            .matches("https://site.test/large")
            .count(),
        2
    );
    let requests = net.requests.lock().unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(requests[1].max_bytes, limits::ARCHIVE_MAX_ASSET_BYTES);
}

#[test]
fn binary_unchanged_description_is_immutable_and_conflicts_are_validated() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    let raw = b"\x00\xff\xfe\r\n";
    net.redirect("/", "files/book.pdf");
    net.ok("/files/book.pdf", "application/pdf; version=1.2", raw);
    let page = archive_url_with(&s, ORIGIN, &Default::default(), &net).unwrap();
    assert_eq!(page.blob, Hash::of(raw));
    assert_eq!(bytes(&s, &page.blob), raw);
    assert_eq!(page.title, None);
    let mut meta = s.blob_meta(&page.blob).unwrap().unwrap();
    assert_eq!(meta.size, raw.len() as u64);
    assert_eq!(meta.file_name.as_deref(), Some("book.pdf"));
    assert_eq!(meta.media_type, "application/pdf");
    let seq = s.head_seq();
    net.ok("/other", "application/octet-stream", raw);
    let again = archive_url_with(&s, "https://site.test/other", &Default::default(), &net).unwrap();
    assert_eq!(page, again);
    assert_eq!(seq, s.head_seq());
    meta.size += 1;
    s.write(
        &DocPath::blob_meta(&page.blob),
        &meta.to_bytes(),
        Expect::Any,
        "fixture",
    )
    .unwrap();
    assert!(matches!(
        archive_url_with(&s, ORIGIN, &Default::default(), &net),
        Err(ArchiveError::Store(_))
    ));
}

#[test]
fn size_time_and_redirect_budgets_span_the_whole_download() {
    let (_dir, s) = store();
    let mut net = Canned::default();
    net.redirect("/", "/");
    assert!(matches!(
        archive_url_with(&s, ORIGIN, &Default::default(), &net),
        Err(ArchiveError::TooManyRedirects)
    ));
    assert_eq!(
        net.requests.lock().unwrap().len(),
        (limits::MAX_REDIRECTS + 1) as usize
    );
    let html = b"<img src='/asset'>";
    net.ok("/", "text/html", html);
    net.ok("/asset", "image/png", b"two");
    let opts = ArchiveOptions {
        max_bytes: html.len() as u64 + 1,
        ..Default::default()
    };
    assert!(matches!(
        archive_url_with(&s, ORIGIN, &opts, &net),
        Err(ArchiveError::TooLarge { limit: 1 })
    ));
    let opts = ArchiveOptions {
        timeout: Duration::from_millis(60),
        ..Default::default()
    };
    net.delay = Duration::from_millis(35);
    assert!(matches!(
        archive_url_with(&s, ORIGIN, &opts, &net),
        Err(ArchiveError::Timeout(_))
    ));
}

#[test]
#[ignore = "requires internet access and a working TLS trust store"]
fn live_page() {
    let (_dir, s) = store();
    let page = archive_url(&s, "https://example.org/", &Default::default()).unwrap();
    assert_eq!(page.media_type, "text/html");
    assert!(page.title.is_some());
}
