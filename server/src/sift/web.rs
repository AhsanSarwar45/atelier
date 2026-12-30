//! Every request Sift sends to the outside.

use std::sync::OnceLock;

use crate::download::{self, host};

/// What the video sites are told the program is: the browser that also plays
/// their videos.
pub const BROWSER: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

/// The outside, or a test's stand-in for it.
#[derive(Debug, Default)]
pub struct Web {
    client: OnceLock<reqwest::Client>,
}

/// Where a test answers for every site, from `ATELIER_SIFT_TEST_SERVER`.
pub fn test_server() -> Option<&'static str> {
    static SERVER: OnceLock<Option<String>> = OnceLock::new();
    SERVER.get_or_init(|| std::env::var("ATELIER_SIFT_TEST_SERVER").ok().filter(|server| !server.is_empty())).as_deref()
}

/// Where `url` is requested: a test has every site at `SERVER/HOST/PATH`.
pub fn address(url: &str) -> String {
    match test_server() {
        Some(server) if !url.starts_with(server) => match url.split_once("://") {
            Some((_, rest)) => format!("{server}/{rest}"),
            None => url.to_string(),
        },
        _ => url.to_string(),
    }
}

impl Web {
    fn client(&self) -> &reqwest::Client {
        self.client.get_or_init(|| download::client(BROWSER))
    }

    pub fn get(&self, url: &str) -> reqwest::RequestBuilder {
        self.client().get(address(url))
    }

    pub async fn text(&self, url: &str) -> Result<String, String> {
        let answer = self.get(url).send().await.map_err(|error| why(&error))?;
        let status = answer.status();
        if !status.is_success() {
            return Err(format!("{} answered {status}", host(url)));
        }
        answer.text().await.map_err(|error| why(&error))
    }
}

impl download::Source for Web {
    fn get(&self, url: &str) -> reqwest::RequestBuilder {
        Web::get(self, url)
    }

    fn why(&self, error: &reqwest::Error) -> String {
        why(error)
    }
}

/// What went wrong with a request, without its address, which can hold a key.
/// A test's server is not named.
pub fn why(error: &reqwest::Error) -> String {
    match test_server() {
        Some(_) => download::what(error).into(),
        None => download::why(error),
    }
}
