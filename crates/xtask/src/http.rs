//! The one HTTP client setup for the catalog tools.
use std::{sync::Arc, time::Duration};
use ureq::tls::{TlsConfig, TlsProvider};

pub fn agent(user_agent: &str, timeout: Duration, redirects: u32) -> ureq::Agent {
    // Ring, like the launcher: the default provider needs a C toolchain with CMake.
    #[allow(deprecated)]
    let ring = Arc::new(rustls::crypto::ring::default_provider());
    ureq::Agent::config_builder()
        .https_only(true)
        .timeout_global(Some(timeout))
        .max_redirects(redirects)
        .redirect_auth_headers(ureq::config::RedirectAuthHeaders::SameHost)
        .tls_config(
            TlsConfig::builder()
                .provider(TlsProvider::Rustls)
                .unversioned_rustls_crypto_provider(ring)
                .build(),
        )
        .user_agent(user_agent)
        .build()
        .into()
}
