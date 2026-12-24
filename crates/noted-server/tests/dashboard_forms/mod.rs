//! Browser-style round trips through the real session, form and routing layers.
use super::server;
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
};
use dom_query::{Document, Selection};
use noted_core::{Store, limits};
use server::{AppState, ServeConfig, router};
use std::{fs, path::Path};
use tower::ServiceExt;

fn copy_tree(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for entry in fs::read_dir(src).unwrap() {
        let e = entry.unwrap();
        let dest = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy_tree(&e.path(), &dest)
        } else {
            fs::copy(e.path(), dest).unwrap();
        }
    }
}
pub struct Browser {
    _dir: tempfile::TempDir,
    pub store: Store,
    pub app: Router,
    pub state: AppState,
    pub cookie: String,
}
pub async fn text(response: Response) -> String {
    String::from_utf8(
        to_bytes(response.into_body(), limits::MAX_FORM_BYTES as usize)
            .await
            .unwrap()
            .to_vec(),
    )
    .unwrap()
}
impl Browser {
    pub async fn new() -> Self {
        Self::with_tokens(vec![]).await
    }
    pub async fn with_tokens(tokens: Vec<server::config::TokenEntry>) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy_tree(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/store-basic"),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        let config = server::ServerConfig {
            tokens,
            users: vec![server::config::UserEntry {
                name: "fixture-editor".into(),
                password_hash: server::auth::hash_password("fake-fixture-password").unwrap(),
            }],
            ..Default::default()
        };
        let state = AppState::new(&ServeConfig {
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            config,
            allow_hosts: vec![],
            open_browser: false,
        })
        .unwrap();
        let app = router(state.clone());
        let response = app
            .clone()
            .oneshot(
                Request::post("/login")
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(
                        "name=fixture-editor&password=fake-fixture-password",
                    ))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 303);
        let cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .to_string();
        Self {
            _dir: dir,
            store,
            app,
            state,
            cookie,
        }
    }
    pub async fn get(&self, url: &str) -> Document {
        let response = self
            .app
            .clone()
            .oneshot(
                Request::get(url)
                    .header("host", "localhost")
                    .header("cookie", &self.cookie)
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), 200);
        Document::from(text(response).await)
    }
    pub async fn post(&self, form: &Form, status: u16, json: bool) -> Response {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&form.fields)
            .finish();
        let response = self
            .app
            .clone()
            .oneshot(
                Request::post(&form.action)
                    .header("host", "localhost")
                    .header("origin", "http://localhost")
                    .header("cookie", &self.cookie)
                    .header(
                        "accept",
                        if json {
                            "application/json"
                        } else {
                            "text/html"
                        },
                    )
                    .header("content-type", "application/x-www-form-urlencoded")
                    .body(Body::from(body))
                    .unwrap(),
            )
            .await
            .unwrap();
        assert_eq!(response.status(), status, "{}", form.action);
        response
    }
    pub async fn chapter(&self) -> Document {
        self.get("/items?q=chapter&kind=todo&sort=due").await
    }
    pub async fn chapter_item(&self) -> Document {
        self.get("/items/01M9FFQXW3BXVFA0N05TY65W3N").await
    }
}
#[derive(Clone)]
pub struct Form {
    pub action: String,
    pub fields: Vec<(String, String)>,
}
impl Form {
    // Only successful controls, including the button the reader pressed.
    pub fn read(scope: Selection<'_>, button: &str) -> Self {
        let form = scope
            .select("form")
            .iter()
            .find(|f| f.select(button).exists())
            .expect("rendered form");
        let mut fields = vec![];
        let ticked: Vec<String> = form
            .select("input[type=radio][checked]")
            .iter()
            .filter_map(|radio| radio.attr("name").map(|name| name.to_string()))
            .collect();
        for field in form
            .select("input[name], select[name], textarea[name]")
            .iter()
        {
            let name = field.attr("name").unwrap().to_string();
            // A browser posts the checked radio of a group, not every radio (the parent tree).
            if field.is("input[type=radio]") && !field.is("[checked]") && ticked.contains(&name) {
                continue;
            }
            let value = if field.is("select") {
                field
                    .select("option[selected]")
                    .attr("value")
                    .unwrap()
                    .to_string()
            } else if field.is("textarea") {
                field.text().to_string()
            } else {
                field.attr("value").unwrap_or_default().to_string()
            };
            fields.push((name, value));
        }
        let submitter = form.select(button);
        assert!(!submitter.is("[disabled]"));
        if let Some(key) = submitter.attr("name") {
            fields.push((
                key.to_string(),
                submitter.attr("value").unwrap().to_string(),
            ))
        }
        Self {
            action: form.attr("action").unwrap().to_string(),
            fields,
        }
    }
    pub fn set(&mut self, key: &str, n: usize, value: &str) {
        self.fields
            .iter_mut()
            .filter(|(k, _)| k == key)
            .nth(n)
            .expect("rendered input")
            .1 = value.into()
    }
}

/// Exercises each pending handler through the signed-in frame and the native form boundary.
pub async fn assert_placeholders(routes: &[(&str, &str, &str)]) {
    let browser = Browser::new().await;
    let csrf = browser
        .chapter_item()
        .await
        .select("input[name=csrf]")
        .attr("value")
        .unwrap()
        .to_string();
    for &(method, path, heading) in routes {
        let request = || {
            Request::builder()
                .uri(path)
                .method(method)
                .header("host", "localhost")
        };
        let anonymous = browser
            .app
            .clone()
            .oneshot(request().body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(
            anonymous.status(),
            if method == "GET" { 303 } else { 401 },
            "{path}"
        );
        let response = if method == "GET" {
            browser
                .app
                .clone()
                .oneshot(
                    request()
                        .header("cookie", &browser.cookie)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap()
        } else {
            let mut form = Form {
                action: path.into(),
                fields: vec![],
            };
            browser.post(&form, 403, false).await;
            form.fields.push(("csrf".into(), csrf.clone()));
            browser.post(&form, 501, false).await
        };
        assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
        assert_eq!(response.status(), 501, "{path}");
        let page = Document::from(text(response).await);
        assert_eq!(page.select("main h1").text().as_ref(), heading);
        assert!(page.select("main").text().contains("not implemented"));
        assert!(page.select("form[action='/logout']").exists());
    }
}
