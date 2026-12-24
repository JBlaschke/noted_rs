//! The browser of the item, tree and editor tests: a copy of a named fixture store, signed in
//! or on loopback, and the form it reads back (moved from `tree_items.rs`, WP-131).
use axum::{
    Router,
    body::{Body, to_bytes},
    http::{Request, header},
    response::Response,
};
use dom_query::Document;
use noted_core::{Store, limits};
use noted_server::{AppState, ServeConfig, ServerConfig, router};
use std::{collections::BTreeMap, fs, path::Path};
use tower::ServiceExt;

pub fn copy(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for e in fs::read_dir(src).unwrap() {
        let e = e.unwrap();
        let target = dst.join(e.file_name());
        if e.file_type().unwrap().is_dir() {
            copy(&e.path(), &target)
        } else {
            fs::copy(e.path(), target).unwrap();
        }
    }
}
pub async fn document(r: Response) -> Document {
    // A page that draws `MAX_ITEM_ROWS` rows of the parent tree is about a megabyte.
    let bytes = to_bytes(r.into_body(), 4 * limits::MAX_FORM_BYTES as usize)
        .await
        .unwrap();
    let doc = Document::from(std::str::from_utf8(&bytes).unwrap());
    assert!(!doc.select("[style], style, script:not([src])").exists());
    doc
}
pub struct Browser {
    _dir: tempfile::TempDir,
    pub store: Store,
    pub app: Router,
    pub cookie: String,
}
impl Browser {
    pub async fn new(fixture: &str, auth: bool) -> Self {
        Self::configured(fixture, auth, |cfg| AppState::new(&cfg).unwrap()).await
    }
    pub async fn configured(
        fixture: &str,
        auth: bool,
        configure: impl FnOnce(ServeConfig) -> AppState,
    ) -> Self {
        let dir = tempfile::tempdir().unwrap();
        copy(
            &Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../tests/fixtures")
                .join(fixture),
            dir.path(),
        );
        let store = Store::open(dir.path()).unwrap();
        let mut config = ServerConfig::default();
        if auth {
            config.users.push(noted_server::config::UserEntry {
                name: "editor".into(),
                password_hash: noted_server::auth::hash_password("fake-password").unwrap(),
            });
        }
        let app = router(configure(ServeConfig {
            config,
            store: store.clone(),
            bind: "127.0.0.1:0".into(),
            open_browser: false,
            allow_hosts: vec![],
        }));
        let mut b = Self {
            _dir: dir,
            store,
            app,
            cookie: String::new(),
        };
        let response = if auth {
            b.request("POST", "/login", "name=editor&password=fake-password", 303)
                .await
        } else {
            b.request("GET", "/items", "", 200).await
        };
        b.cookie = response.headers()[header::SET_COOKIE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap()
            .into();
        b
    }
    pub async fn request(&self, method: &str, path: &str, body: &str, status: u16) -> Response {
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", "localhost")
            .header("origin", "http://localhost")
            .header("cookie", &self.cookie)
            .header("content-type", "application/x-www-form-urlencoded")
            .body(Body::from(body.to_owned()))
            .unwrap();
        let r = self.app.clone().oneshot(req).await.unwrap();
        assert_eq!(r.status(), status, "{method} {path}");
        r
    }
    pub async fn get(&self, path: &str) -> Document {
        document(self.request("GET", path, "", 200).await).await
    }
    pub async fn submit(&self, f: &Form, status: u16) -> Response {
        let body = url::form_urlencoded::Serializer::new(String::new())
            .extend_pairs(&f.values)
            .finish();
        self.request("POST", &f.action, &body, status).await
    }
    pub async fn create(&self, title: &str, parent: &str) -> String {
        let mut form = Form::read(
            &self.get(&format!("/items/new?parent={parent}")).await,
            ".item-editor button",
        );
        form.set("title", title);
        self.submit(&form, 303).await.headers()[header::LOCATION]
            .to_str()
            .unwrap()
            .to_owned()
    }
}
#[derive(Clone)]
pub struct Form {
    pub action: String,
    pub values: BTreeMap<String, String>,
}
impl Form {
    pub fn read(doc: &Document, button: &str) -> Self {
        let form = doc
            .select("form")
            .iter()
            .find(|f| f.select(button).exists())
            .expect("rendered form");
        let mut values = BTreeMap::new();
        let ticked: Vec<String> = form
            .select("input[type=radio][checked]")
            .iter()
            .filter_map(|radio| radio.attr("name").map(|name| name.to_string()))
            .collect();
        for field in form
            .select("input[name],select[name],textarea[name]")
            .iter()
        {
            // A group of radios posts its checked one (the parent tree is such a group, and a
            // group with none checked keeps the last, as before).
            if field.is("input[type=radio]:not([checked])")
                && ticked
                    .iter()
                    .any(|name| field.attr("name").as_deref() == Some(name))
            {
                continue;
            }
            let value = if field.is("select") {
                field
                    .select("option[selected]")
                    .attr("value")
                    .unwrap()
                    .to_string()
            } else if field.is("textarea") {
                field.text().to_string().replace('\n', "\r\n")
            } else {
                field.attr("value").unwrap_or_default().to_string()
            };
            values.insert(field.attr("name").unwrap().into(), value);
        }
        let btn = form.select(button);
        if let Some(key) = btn.attr("name") {
            values.insert(key.into(), btn.attr("value").unwrap().into());
        }
        Self {
            action: form.attr("action").unwrap().into(),
            values,
        }
    }
    pub fn set(&mut self, key: &str, value: &str) {
        *self.values.get_mut(key).expect("rendered control") = value.into();
    }
}
