use crate::{
    Error, Result,
    endpoint::PREVIEW,
    web_auth::{AUTH, Link},
};
use reqwest::{Client, header, redirect};
use std::{
    error::Error as _, future::Future, io, net::TcpListener, sync::LazyLock, time::Duration,
};
use url::Url;

static CLIENT: LazyLock<Client> = LazyLock::new(|| {
    Client::builder()
        .no_proxy()
        .redirect(redirect::Policy::none())
        .build()
        .unwrap()
});
pub const TITLE: &str = "<title>DeepSeek Harness</title>";
#[derive(Eq, PartialEq, Debug, Clone, Copy)]
pub enum Probe {
    Free,
    Dsh,
    Auth,
    Occupied,
}
pub fn available(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}
pub fn next(port: u16) -> Result<u16> {
    (port..u16::MAX)
        .map(|p| p + 1)
        .find(|p| available(*p))
        .ok_or(Error::NoPort)
}
fn root(p: u16) -> Url {
    Url::parse(&format!("http://127.0.0.1:{p}/")).unwrap()
}
struct Page {
    code: u16,
    headers: header::HeaderMap,
    body: String,
}
impl Page {
    fn dsh(&self) -> bool {
        self.code == 200 && self.body.contains(TITLE)
    }
    fn auth(&self) -> bool {
        if self.code != 401 {
            return false;
        }
        // DSH 0.3 serves an HTML login page instead of the old text challenge.
        // Check the pairing element and token form before using a saved link.
        self.body.contains(AUTH)
            || (self
                .headers
                .get(header::CONTENT_TYPE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| {
                    value
                        .split(';')
                        .next()
                        .is_some_and(|mime| mime.trim().eq_ignore_ascii_case("text/html"))
                })
                && self.body.contains("<dsh-device-pairing>")
                && self
                    .body
                    .contains(r#"<form id="token-form" action="./" method="get""#)
                && self
                    .body
                    .contains(r#"<input id="token" type="password" name="token""#))
    }
}
fn classify(e: reqwest::Error) -> Probe {
    let mut cause = e.source();
    while let Some(c) = cause {
        if c.downcast_ref::<io::Error>()
            .is_some_and(|e| e.kind() == io::ErrorKind::ConnectionRefused)
        {
            return Probe::Free;
        }
        cause = c.source();
    }
    Probe::Occupied
}
async fn get(
    url: Url,
    cookie: Option<String>,
    ms: u64,
    limit: usize,
) -> std::result::Result<Page, Probe> {
    let mut request = CLIENT.get(url).timeout(Duration::from_millis(ms));
    if let Some(c) = cookie {
        request = request.header(header::COOKIE, c)
    }
    let mut res = request.send().await.map_err(classify)?;
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(classify)? {
        if body.len() + chunk.len() > limit {
            return Err(Probe::Occupied);
        }
        body.extend_from_slice(&chunk);
    }
    Ok(Page {
        code: res.status().as_u16(),
        headers: res.headers().clone(),
        body: String::from_utf8_lossy(&body).into_owned(),
    })
}
pub async fn probe(p: u16) -> Probe {
    // Refused connects can take over a second on Windows. A successful exclusive bind is conclusive.
    #[cfg(windows)]
    if available(p) {
        return Probe::Free;
    }
    match get(root(p), None, 800, 65536).await {
        Err(v) => v,
        Ok(page) if page.auth() => Probe::Auth,
        Ok(page) if page.body.contains(TITLE) => Probe::Dsh,
        _ => Probe::Occupied,
    }
}
pub async fn ready(url: &str) -> Option<bool> {
    let page = get(Url::parse(url).ok()?, None, 1000, 65536).await.ok()?;
    if page.auth() {
        Some(true)
    } else if (200..300).contains(&page.code) {
        Some(false)
    } else {
        None
    }
}
async fn accepted(candidate: Option<Link>, port: u16) -> Option<Link> {
    let mut url = candidate?.0;
    url.set_fragment(None);
    let local = Link::parse(url.as_str(), port)?.forwarded(port);
    let page = get(local.0.clone(), None, 4000, 1048576).await.ok()?;
    let base = root(port);
    if page.code != 303
        || local
            .0
            .join(page.headers.get(header::LOCATION)?.to_str().ok()?)
            .ok()?
            != base
    {
        return None;
    }
    let cookie = page
        .headers
        .get_all(header::SET_COOKIE)
        .iter()
        .filter_map(|h| h.to_str().ok()?.split(';').next())
        .collect::<Vec<_>>()
        .join("; ");
    if cookie.is_empty() || !get(base, Some(cookie), 4000, 1048576).await.ok()?.dsh() {
        return None;
    }
    Some(local)
}
pub async fn resolve(
    p: u16,
    cached: Option<Link>,
    fresh: impl Future<Output = Option<Link>>,
    preview: bool,
) -> Result<Link> {
    let page = get(root(p), None, 4000, 1048576)
        .await
        .map_err(|_| Error::NoResponse)?;
    let mut link = if page.dsh() {
        Link(root(p))
    } else if !page.auth() {
        return Err(Error::Unrelated);
    } else if let Some(hit) = accepted(cached, p).await {
        hit
    } else {
        accepted(fresh.await, p).await.ok_or(Error::NoLink)?
    };
    if preview {
        link.0.set_fragment(Some(PREVIEW))
    }
    Ok(link)
}
