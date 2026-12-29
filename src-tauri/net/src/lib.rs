//! Everything Kashy does over the network: its own server, and signing in to Google.

mod google;
mod server;

use std::time::Duration;

use kashy_core::HttpError;
use ureq::http::Response;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, Body};

pub use google::{GoogleClient, GoogleError, Page, SignedIn};
pub use server::HttpServer;

/// Far more than any answer; this only stops something else from filling the memory.
const MAX_REPLY: u64 = 1 << 26;

/// Windows' own TLS and certificates, so it works behind company proxies the way the browser does.
fn agent(timeout: Duration) -> Agent {
    let tls = TlsConfig::builder().provider(TlsProvider::NativeTls).root_certs(RootCerts::PlatformVerifier).build();
    Agent::config_builder().tls_config(tls).timeout_global(Some(timeout)).http_status_as_error(false).build().new_agent()
}

fn read(reply: Result<Response<Body>, ureq::Error>) -> Result<(u16, String), HttpError> {
    let network = |e: ureq::Error| HttpError::Network(e.to_string());
    let mut reply = reply.map_err(network)?;
    let bytes = reply.body_mut().with_config().limit(MAX_REPLY).read_to_vec().map_err(network)?;
    Ok((reply.status().as_u16(), String::from_utf8_lossy(&bytes).into_owned()))
}
