//! TLS settings of every HTTPS request.
//!
//! `ureq` brings aws-lc by default, whose C sources write the paths of the build machine into the
//! executable. We use ring, already needed by the login handshake, and hand it over in the settings
//! of each agent: no process-wide provider to install before the first request.

use std::sync::{Arc, OnceLock};

/// Verified TLS with ring. One shared provider: `ureq` takes two providers for the same one only
/// when they are the same object.
pub fn config() -> ureq::tls::TlsConfig {
    static PROVIDER: OnceLock<Arc<rustls::crypto::CryptoProvider>> = OnceLock::new();
    #[expect(deprecated, reason = "deprecated only for its lack of post-quantum key exchange")]
    let provider = PROVIDER.get_or_init(|| Arc::new(rustls::crypto::ring::default_provider()));
    ureq::tls::TlsConfig::builder().unversioned_rustls_crypto_provider(provider.clone()).build()
}

#[cfg(test)]
mod tests {
    /// Without a provider, `ureq` panics at the first HTTPS request: here the request must get as
    /// far as the handshake, which a local server that says nothing useful refuses.
    #[test]
    fn a_request_reaches_the_handshake() {
        use std::io::{Read, Write};
        let server = std::net::TcpListener::bind("127.0.0.1:0").expect("local port");
        let url = format!("https://{}/", server.local_addr().expect("address"));
        let peer = std::thread::spawn(move || {
            let (mut s, _) = server.accept().expect("connection");
            let mut first = [0u8; 1];
            s.read_exact(&mut first).expect("first byte");
            s.write_all(b"not tls at all\r\n").expect("answer");
            first[0]
        });
        let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(super::config()).build().into();
        assert!(agent.get(&url).call().is_err());
        assert_eq!(peer.join().expect("server"), 0x16, "a TLS handshake record");
    }
}
