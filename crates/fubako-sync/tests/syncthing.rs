//! Against a made-up Syncthing.

use std::collections::HashMap;
use std::convert::Infallible;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytes::Bytes;
use fubako_sync::{Answer, Asked, Error, News, Provider, Status, Syncthing};
use futures::StreamExt as _;
use futures::stream::BoxStream;
use http_body_util::{BodyExt as _, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response};
use hyper_util::rt::TokioIo;
use tokio::net::TcpListener;
use tokio_rustls::TlsAcceptor;
use tokio_rustls::rustls::ServerConfig;
use tokio_rustls::rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

const KEY: &str = "made-up-key";

/// Its answers by path, which may be only the first part of one, and what it was asked.
#[derive(Debug, Default)]
struct Inner {
    answers: HashMap<String, String>,
    events: Vec<String>,
    asked: Vec<String>,
    missed: usize,
}

#[derive(Clone, Default)]
struct Fake(Arc<Mutex<Inner>>);

impl Fake {
    fn answer(&self, path: &str, json: &str) {
        let mut inner = self.0.lock().unwrap();
        inner.answers.insert(path.to_owned(), json.to_owned());
    }

    fn happen(&self, kind: &str, data: &str) {
        let mut inner = self.0.lock().unwrap();
        let id = inner.events.len() + 1 + inner.missed;
        let event = format!(r#"{{"id": {id}, "type": "{kind}", "data": {data}}}"#);
        inner.events.push(event);
    }

    /// Counts on, as if there had been an event that was not kept.
    fn miss_an_event(&self) {
        self.0.lock().unwrap().missed += 1;
    }

    fn times_asked(&self, path: &str) -> usize {
        let inner = self.0.lock().unwrap();
        inner.asked.iter().filter(|it| it.contains(path)).count()
    }

    async fn reply(self, request: Request<Incoming>) -> (u16, String) {
        let path = request.uri().path_and_query().unwrap().to_string();
        let asked = format!("{} {path}", request.method());
        if request.headers().get("X-API-Key").unwrap() != KEY {
            return (403, "CSRF Error".to_owned());
        }
        let body = request.into_body().collect().await.unwrap().to_bytes();
        let body = String::from_utf8(body.to_vec()).unwrap();
        self.0.lock().unwrap().asked.push(asked + &body);
        if let Some((_, since)) = path.split_once("&since=") {
            let since: usize = since.split('&').next().unwrap().parse().unwrap();
            loop {
                if let Some(events) = self.0.lock().unwrap().events.get(since..)
                    && !events.is_empty()
                {
                    return (200, format!("[{}]", events.join(",")));
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        }
        let inner = self.0.lock().unwrap();
        let answers = inner.answers.iter();
        let answer = answers
            .filter(|(known, _)| path.starts_with(&**known))
            .max_by_key(|(known, _)| known.len());
        match answer {
            Some((_, answer)) => (200, answer.clone()),
            None => (404, "no such file".to_owned()),
        }
    }

    async fn serve(self, tls: Option<TlsAcceptor>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        tokio::spawn(async move {
            while let Ok((stream, _)) = listener.accept().await {
                let (fake, tls) = (self.clone(), tls.clone());
                let service = service_fn(move |request| {
                    let fake = fake.clone();
                    async move {
                        let (status, body) = fake.reply(request).await;
                        let body = Full::new(Bytes::from(body));
                        Ok::<_, Infallible>(Response::builder().status(status).body(body).unwrap())
                    }
                });
                tokio::spawn(async move {
                    let http = http1::Builder::new();
                    if let Some(tls) = tls {
                        if let Ok(stream) = tls.accept(stream).await {
                            let _ = http.serve_connection(TokioIo::new(stream), service).await;
                        }
                    } else {
                        let _ = http.serve_connection(TokioIo::new(stream), service).await;
                    }
                });
            }
        });
        port
    }
}

fn fake() -> Fake {
    let fake = Fake::default();
    fake.answer("/rest/system/status", r#"{"myID": "ME"}"#);
    fake.answer(
        "/rest/config",
        r#"{"folders": [{"id": "my docs", "label": "Docs", "path": "/none/docs",
                         "devices": [{"deviceID": "ME"}, {"deviceID": "NAS"}]}],
            "devices": [{"deviceID": "NAS", "name": "nas"}]}"#,
    );
    fake.answer(
        "/rest/system/connections",
        r#"{"connections": {"NAS": {"connected": true}}}"#,
    );
    fake.answer("/rest/db/status?folder=my%20docs", r#"{"state": "idle"}"#);
    fake.answer(
        "/rest/db/completion?folder=my%20docs&device=NAS",
        r#"{"needItems": 0}"#,
    );
    fake.answer("/rest/events", "[]");
    fake
}

fn config(folder: &tempfile::TempDir, port: u16, tls: bool) -> PathBuf {
    let path = folder.path().join("config.xml");
    let xml = format!(
        r#"<configuration><gui enabled="true" tls="{tls}"><address>127.0.0.1:{port}</address>
           <apikey>{KEY}</apikey></gui></configuration>"#
    );
    std::fs::write(&path, xml).unwrap();
    path
}

async fn next(news: &mut BoxStream<'static, News>) -> News {
    let next = tokio::time::timeout(Duration::from_secs(20), news.next());
    next.await.expect("there is no news").unwrap()
}

async fn next_status(news: &mut BoxStream<'static, News>) -> Option<Status> {
    loop {
        if let News::Folders(folders) = next(news).await {
            return folders[0].status;
        }
    }
}

async fn answers(syncthing: &Syncthing, places: &[&str]) -> Vec<Answer> {
    let asked = places.iter().map(|place| Asked {
        place: (*place).to_owned(),
        ..Asked::default()
    });
    let asked = asked.collect();
    syncthing.statuses("my docs".to_owned(), asked).await
}

async fn status(syncthing: &Syncthing, place: &str) -> Option<Status> {
    answers(syncthing, &[place]).await.remove(0).unwrap()
}

const KNOWN: &str = r#"{"global": {"version": ["ME:1"]}, "local": {"version": ["ME:1"]}}"#;

#[tokio::test]
async fn files_are_followed_until_they_are_elsewhere() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    assert_eq!(syncthing.page(), None);
    assert!(
        answers(&syncthing, &["a b"]).await[0].is_err(),
        "not known yet"
    );
    fake.answer("/rest/db/scan", "");
    let mut news = syncthing.news();
    assert_eq!(next_status(&mut news).await, None, "nobody was asked");
    assert_eq!(syncthing.page(), Some(format!("http://127.0.0.1:{port}/")));
    assert_eq!(next(&mut news).await, News::Changed("my docs".to_owned()));

    assert_eq!(status(&syncthing, "").await, Some(Status::Synced));
    assert_eq!(next_status(&mut news).await, Some(Status::Synced));
    fake.answer("/rest/db/file?folder=my%20docs&file=a%20b", KNOWN);
    assert_eq!(status(&syncthing, "a b").await, Some(Status::Synced));
    assert_eq!(status(&syncthing, "ignored").await, Some(Status::Ignored));
    assert_eq!(status(&syncthing, ".stfolder").await, None);
    assert_eq!(
        fake.times_asked("/rest/db/completion"),
        2,
        "the lists are kept"
    );
    assert_eq!(fake.times_asked("need?"), 0, "nothing is outstanding");

    fake.answer(
        "/rest/db/completion?folder=my%20docs&device=NAS",
        r#"{"needItems": 1}"#,
    );
    fake.answer("/rest/db/remoteneed", r#"{"files": [{"name": "a b"}]}"#);
    let needs = r#"{"folder": "my docs", "device": "NAS", "needItems": 1}"#;
    fake.happen("FolderCompletion", needs);
    assert_eq!(next_status(&mut news).await, Some(Status::Syncing));
    assert_eq!(next(&mut news).await, News::Changed("my docs".to_owned()));
    assert_eq!(status(&syncthing, "a b").await, Some(Status::Syncing));

    syncthing
        .rescan("my docs".to_owned(), Some("a b".to_owned()))
        .await
        .unwrap();
    assert_eq!(
        fake.times_asked("POST /rest/db/scan?folder=my%20docs&sub=a%20b"),
        1
    );
    syncthing.pause("my docs".to_owned(), true).await.unwrap();
    let paused = r#"PATCH /rest/config/folders/my%20docs{"paused":true}"#;
    assert_eq!(fake.times_asked(paused), 1);
}

#[tokio::test]
async fn devices_that_are_away_are_asked_again_after_a_change() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    fake.answer("/rest/system/connections", r#"{"connections": {}}"#);
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    let mut news = syncthing.news();
    while next(&mut news).await != News::Changed("my docs".to_owned()) {}
    for _ in 0..3 {
        assert_eq!(status(&syncthing, "").await, Some(Status::Synced));
    }
    assert_eq!(fake.times_asked("/rest/db/completion"), 1);
    fake.answer(
        "/rest/db/completion?folder=my%20docs&device=NAS",
        r#"{"needItems": 5}"#,
    );
    fake.happen("LocalIndexUpdated", r#"{"folder": "my docs"}"#);
    while next(&mut news).await != News::Changed("my docs".to_owned()) {}
    assert_eq!(status(&syncthing, "").await, Some(Status::Waiting));
}

#[tokio::test]
async fn an_error_is_only_that_of_its_file() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    let mut news = syncthing.news();
    let _ = next(&mut news).await;
    fake.answer("/rest/db/file?folder=my%20docs&file=good", KNOWN);
    fake.answer("/rest/db/file?folder=my%20docs&file=odd", "no JSON");
    let answers = answers(&syncthing, &["odd", "good"]).await;
    assert!(matches!(answers[0], Err(Error::Protocol(_))));
    assert_eq!(answers[1], Ok(Some(Status::Synced)));
}

#[tokio::test]
async fn files_beyond_a_cut_list_are_not_called_up_to_date() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    fake.answer(
        "/rest/db/completion?folder=my%20docs&device=NAS",
        r#"{"needItems": 9000}"#,
    );
    let listed: Vec<_> = (0..2000)
        .map(|it| format!(r#"{{"name": "{it}"}}"#))
        .collect();
    let listed = format!(r#"{{"files": [{}]}}"#, listed.join(","));
    fake.answer("/rest/db/remoteneed", &listed);
    fake.answer("/rest/db/file?folder=my%20docs&file=x", KNOWN);
    let mut news = syncthing.news();
    let _ = next(&mut news).await;
    assert_eq!(status(&syncthing, "").await, Some(Status::Syncing));
    assert_eq!(status(&syncthing, "7").await, Some(Status::Syncing));
    assert_eq!(status(&syncthing, "x").await, Some(Status::Syncing));
}

#[tokio::test]
async fn all_is_read_again_after_events_were_missed() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    let mut news = syncthing.news();
    assert_eq!(next_status(&mut news).await, None);
    fake.answer(
        "/rest/config",
        r#"{"folders": [{"id": "my docs", "path": "/none/docs", "paused": true}]}"#,
    );
    fake.miss_an_event();
    fake.happen("LocalIndexUpdated", r#"{"folder": "my docs"}"#);
    assert_eq!(next_status(&mut news).await, Some(Status::Paused));
}

#[tokio::test]
async fn a_changed_configuration_is_read_again() {
    let (fake, folder) = (fake(), tempfile::tempdir().unwrap());
    let port = fake.clone().serve(None).await;
    let syncthing = Syncthing::with_config(vec![config(&folder, port, false)]);
    let mut news = syncthing.news();
    assert_eq!(next_status(&mut news).await, None);
    fake.answer(
        "/rest/config",
        r#"{"folders": [{"id": "my docs", "path": "/none/docs", "paused": true}]}"#,
    );
    fake.happen("ConfigSaved", "{}");
    assert_eq!(next_status(&mut news).await, Some(Status::Paused));
    assert_eq!(status(&syncthing, "a").await, Some(Status::Paused));
}

#[tokio::test]
async fn a_page_over_tls_is_trusted_by_its_own_certificate_only() {
    let made = rcgen::generate_simple_self_signed(vec!["syncthing".to_owned()]).unwrap();
    let other = rcgen::generate_simple_self_signed(vec!["syncthing".to_owned()]).unwrap();
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(made.signing_key.serialize_der()));
    #[allow(deprecated)]
    let provider = tokio_rustls::rustls::crypto::ring::default_provider();
    let tls = ServerConfig::builder_with_provider(Arc::new(provider))
        .with_safe_default_protocol_versions()
        .unwrap()
        .with_no_client_auth()
        .with_single_cert(vec![made.cert.der().clone()], key)
        .unwrap();
    let port = fake().serve(Some(TlsAcceptor::from(Arc::new(tls)))).await;
    for (certificate, trusted) in [(&made, true), (&other, false)] {
        let folder = tempfile::tempdir().unwrap();
        std::fs::write(folder.path().join("https-cert.pem"), certificate.cert.pem()).unwrap();
        let syncthing = Syncthing::with_config(vec![config(&folder, port, true)]);
        let News::Folders(folders) = next(&mut syncthing.news()).await else {
            panic!("the folders come first");
        };
        assert_eq!(folders.len(), usize::from(trusted));
    }
}

#[tokio::test]
async fn without_syncthing_there_are_no_folders() {
    let folder = tempfile::tempdir().unwrap();
    let syncthing = Syncthing::with_config(vec![config(&folder, 1, false)]);
    let mut news = syncthing.news();
    assert_eq!(next(&mut news).await, News::Folders(Arc::default()));
    assert!(answers(&syncthing, &["a"]).await[0].is_err());
    assert!(syncthing.pause("a".to_owned(), true).await.is_err());

    let none = Syncthing::with_config(vec![folder.path().join("missing.xml")]);
    let mut news = none.news();
    let waited = tokio::time::timeout(Duration::from_millis(200), news.next());
    assert!(waited.await.is_err(), "there is nothing to tell");
}
