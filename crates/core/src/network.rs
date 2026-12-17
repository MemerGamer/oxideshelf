use std::{io::Read, time::Duration};
use url::Url;

pub(crate) const CATALOG_URL: &str = "https://memergamer.github.io/oxideshelf/catalog.json";
pub(crate) const MEDIA_BASE: &str = "https://memergamer.github.io/oxideshelf/";
pub(crate) const MAX_REDIRECTS: usize = 5;

#[derive(Clone, Default)]
pub(crate) struct NetworkConfig {
    #[cfg(test)]
    pub test_origin: Option<String>,
}
#[cfg(test)]
pub(crate) fn test_config(origin: String) -> NetworkConfig {
    NetworkConfig {
        test_origin: Some(origin),
    }
}

pub(crate) struct Response {
    pub response: ureq::http::Response<ureq::Body>,
}
#[derive(Clone, Copy)]
enum Policy {
    GitHub,
    Catalog,
    Media,
}

pub(crate) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(30)))
        .timeout_resolve(Some(Duration::from_millis(75)))
        .timeout_connect(Some(Duration::from_millis(75)))
        .timeout_per_read(Some(Duration::from_millis(100)))
        .user_agent("Oxideshelf/0.1")
        .build()
        .into()
}
pub(crate) fn fetch(
    agent: &ureq::Agent,
    raw_url: &str,
    config: &NetworkConfig,
) -> Result<Response, String> {
    fetch_policy(agent, raw_url, config, Policy::GitHub)
}
pub(crate) fn fetch_catalog(
    agent: &ureq::Agent,
    config: &NetworkConfig,
) -> Result<Response, String> {
    fetch_policy(agent, CATALOG_URL, config, Policy::Catalog)
}
pub(crate) fn fetch_media(
    agent: &ureq::Agent,
    path: &str,
    config: &NetworkConfig,
) -> Result<Response, String> {
    if !safe_media_path(path) {
        return Err("The picture path is invalid".into());
    }
    fetch_policy(agent, &format!("{MEDIA_BASE}{path}"), config, Policy::Media)
}
fn fetch_policy(
    agent: &ureq::Agent,
    raw_url: &str,
    config: &NetworkConfig,
    policy: Policy,
) -> Result<Response, String> {
    let mut current = test_rewrite(raw_url, config)?;
    for _ in 0..=MAX_REDIRECTS {
        if !allowed_url(&current, config, policy) {
            return Err("The download address is outside the allowed hosts".into());
        }
        let response = agent
            .get(current.as_str())
            .call()
            .map_err(|_| "The network request failed")?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get("Location")
                .and_then(|value| value.to_str().ok())
                .ok_or("The server sent a redirect without an address")?;
            current = current
                .join(location)
                .map_err(|_| "The server sent an invalid redirect address")?;
            if !allowed_url(&current, config, policy) {
                return Err("The download redirected outside the allowed hosts".into());
            }
            continue;
        }
        if !(200..300).contains(&status) {
            return Err("The server did not return a successful download".into());
        }
        return Ok(Response { response });
    }
    Err("The download used too many redirects".into())
}
pub(crate) fn read_limited(
    mut response: ureq::http::Response<ureq::Body>,
    limit: u64,
) -> Result<Vec<u8>, String> {
    let mut bytes = Vec::new();
    response
        .body_mut()
        .as_reader()
        .take(limit.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|_| "The server response could not be read")?;
    if bytes.len() as u64 > limit {
        return Err("The server response was larger than allowed".into());
    }
    Ok(bytes)
}
pub(crate) fn release_url(url: &str, repo: &str) -> bool {
    let Ok(parsed) = Url::parse(url) else {
        return false;
    };
    parsed.scheme() == "https"
        && parsed.host_str() == Some("github.com")
        && parsed.username().is_empty()
        && parsed.password().is_none()
        && parsed
            .path()
            .starts_with(&format!("/{repo}/releases/download/"))
}
pub(crate) fn safe_media_path(path: &str) -> bool {
    path.starts_with("media/")
        && path.len() <= 512
        && path.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
        })
}
fn allowed_url(url: &Url, config: &NetworkConfig, policy: Policy) -> bool {
    if let Some(origin) = test_origin(config) {
        let Ok(test) = Url::parse(origin) else {
            return false;
        };
        return url.scheme() == "http"
            && url.host_str() == Some("127.0.0.1")
            && url.port() == test.port()
            && url.username().is_empty()
            && url.password().is_none();
    }
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    let host = url.host_str().unwrap_or_default();
    match policy {
        Policy::GitHub => host == "github.com" || host.ends_with(".githubusercontent.com"),
        Policy::Catalog => {
            host == "memergamer.github.io" && url.path() == "/oxideshelf/catalog.json"
        }
        Policy::Media => {
            host == "memergamer.github.io" && url.path().starts_with("/oxideshelf/media/")
        }
    }
}
fn test_origin(config: &NetworkConfig) -> Option<&str> {
    #[cfg(test)]
    {
        config.test_origin.as_deref()
    }
    #[cfg(not(test))]
    {
        let _ = config;
        None
    }
}
fn test_rewrite(raw_url: &str, _config: &NetworkConfig) -> Result<Url, String> {
    let parsed = Url::parse(raw_url).map_err(|_| "The download address is invalid")?;
    #[cfg(test)]
    if let Some(origin) = _config.test_origin.as_deref() {
        let base = Url::parse(origin).map_err(|_| "The test server address is invalid")?;
        if parsed.scheme() == "https"
            && matches!(
                parsed.host_str(),
                Some("github.com" | "memergamer.github.io")
            )
        {
            let mut rewritten = base;
            rewritten.set_path(parsed.path());
            rewritten.set_query(parsed.query());
            return Ok(rewritten);
        }
    }
    Ok(parsed)
}
