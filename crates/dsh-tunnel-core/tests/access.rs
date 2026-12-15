use dsh_tunnel_core::{
    Error,
    http::{self, Probe, TITLE},
    web_auth::{AUTH, Link},
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};
const GOOD: &str = "synthetic-test-current-0001";
struct Page {
    p: u16,
    count: Arc<AtomicUsize>,
}
impl Page {
    fn url(&self, t: &str) -> Link {
        Link::parse(&format!("http://localhost:{}/?token={t}", self.p), self.p).unwrap()
    }
    async fn new(location: &'static str) -> Self {
        let server = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let p = server.local_addr().unwrap().port();
        let count = Arc::new(AtomicUsize::new(0));
        let observed = count.clone();
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = server.accept().await {
                let mut buf = [0; 4096];
                let n = socket.read(&mut buf).await.unwrap_or_default();
                if n == 0 {
                    continue;
                }
                let req = String::from_utf8_lossy(&buf[..n]);
                observed.fetch_add(1, Ordering::SeqCst);
                let (status, body) = if location == "other" {
                    ("401 Unauthorized".into(), "other")
                } else if req.contains(GOOD) {
                    (
                        format!(
                            "303 See Other\r\nLocation: {location}\r\nSet-Cookie: session=valid; HttpOnly"
                        ),
                        "",
                    )
                } else if location == "legacy"
                    || location != "fake"
                        && req.to_ascii_lowercase().contains("cookie: session=valid")
                {
                    ("200 OK".into(), TITLE)
                } else {
                    ("401 Unauthorized".into(), AUTH)
                };
                let _=socket.write_all(format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).as_bytes()).await;
            }
        });
        Self { p, count }
    }
}
#[tokio::test]
async fn cached_exchange_reusable_no_reread() {
    for location in ["/", "./"] {
        let s = Page::new(location).await;
        for _ in 0..2 {
            let l = http::resolve(
                s.p,
                Some(s.url(GOOD)),
                async { panic!("unexpected refresh") },
                false,
            )
            .await
            .unwrap();
            assert!(l.value().contains(GOOD))
        }
        assert_eq!(http::probe(s.p).await, Probe::Auth)
    }
}
#[tokio::test]
async fn no_redirect_to_other_destinations() {
    for target in [
        "https://example.invalid/",
        "//example.invalid/",
        "http://127.0.0.1:1/",
        "http://user@127.0.0.1/",
        "/other",
        "/?token=rejected",
        "/#fragment",
        "http://[invalid",
    ] {
        let s = Page::new(target).await;
        assert_eq!(
            http::resolve(s.p, Some(s.url(GOOD)), async { None }, false)
                .await
                .err(),
            Some(Error::NoLink)
        );
        assert_eq!(s.count.load(Ordering::SeqCst), 2)
    }
}
#[tokio::test]
async fn stale_replaced_or_refused_and_ssh_fragment() {
    let s = Page::new("/").await;
    let bad = "synthetic-stale-value-0002";
    let l = http::resolve(s.p, Some(s.url(bad)), async { Some(s.url(GOOD)) }, true)
        .await
        .unwrap();
    assert_eq!(
        l.value(),
        format!(
            "http://127.0.0.1:{}/?token={GOOD}#dsh_tunnel_preview=web",
            s.p
        )
    );
    assert_eq!(
        http::resolve(s.p, Some(s.url(bad)), async { Some(s.url(bad)) }, false)
            .await
            .err(),
        Some(Error::NoLink)
    )
}
#[tokio::test]
async fn legacy_other_and_bad_cookie() {
    for (kind, error) in [
        ("legacy", None),
        ("other", Some(Error::Unrelated)),
        ("fake", Some(Error::NoLink)),
    ] {
        let s = Page::new(kind).await;
        assert_eq!(
            http::resolve(s.p, Some(s.url(GOOD)), async { None }, false)
                .await
                .err(),
            error
        );
        if kind == "other" {
            assert_eq!(http::probe(s.p).await, Probe::Occupied)
        }
    }
}
#[tokio::test]
async fn wrong_ports_never_contacted() {
    let s = Page::new("/").await;
    let other = Page::new("/").await;
    let result = http::resolve(
        s.p,
        Some(other.url(GOOD)),
        async {
            Link::parse(
                "http://example.invalid/?token=synthetic-test-current-0001",
                s.p,
            )
        },
        false,
    )
    .await;
    assert_eq!(result.err(), Some(Error::NoLink));
    assert_eq!(s.count.load(Ordering::SeqCst), 1);
    assert_eq!(other.count.load(Ordering::SeqCst), 0)
}
