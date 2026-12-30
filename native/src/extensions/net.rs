//! Requests of extensions and of the store, after `src-tauri/src/extensions.rs`.

use std::sync::Arc;
use std::time::Duration;

use reqwest::{redirect::Policy, tls::TlsInfo, Client, Method, Url};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::crypto::WebPkiSupportedAlgorithms;
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, DigitallySignedStruct, SignatureScheme};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};

const MAX_BYTES: usize = 2 * 1024 * 1024;
const AGENT: &str = "Luna IRC extension";

#[derive(Debug, Clone, PartialEq)]
pub enum Problem {
    /// The system does not trust this certificate (its SHA-256).
    Untrusted(String),
    /// Another certificate than the one the user trusted.
    Changed,
    Other(String),
}

impl From<String> for Problem {
    fn from(text: String) -> Self {
        Self::Other(text)
    }
}

#[derive(Debug, Clone, Default)]
pub struct Request {
    pub url: String,
    pub method: Option<String>,
    pub headers: Vec<(String, String)>,
    pub body: Option<String>,
}

impl Request {
    pub fn read(params: &Value) -> Result<Self, String> {
        let text = |value: &Value| value.as_str().map(String::from);
        let headers = params["headers"].as_array().map(Vec::as_slice).unwrap_or_default().iter().take(20);
        let headers = headers.map(|pair| Some((text(&pair[0])?, text(&pair[1])?))).collect::<Option<_>>().ok_or("Invalid header")?;
        Ok(Self { url: text(&params["url"]).unwrap_or_default(), method: text(&params["method"]), headers, body: text(&params["body"]) })
    }
}

#[derive(Debug, Clone)]
pub struct Response {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: String,
}

impl Response {
    pub fn json(self) -> Value {
        json!({ "status": self.status, "headers": self.headers, "body": self.body })
    }
}

/// The name under which a certificate is kept: `host`, or `host:port` for an unusual port.
pub fn host(url: &str) -> String {
    let Ok(url) = Url::parse(url.trim()) else { return String::new() };
    let host = url.host_str().unwrap_or_default().to_lowercase();
    url.port().map_or(host.clone(), |port| format!("{host}:{port}"))
}

/// Only addresses without a password whose `host` or `host:port` is on the list.
fn check(url: &str, allowed: &[String]) -> Result<Url, String> {
    let url = Url::parse(url.trim()).map_err(|error| format!("Invalid URL: {error}"))?;
    if !matches!(url.scheme(), "http" | "https") || !url.username().is_empty() || url.password().is_some() {
        return Err("Only plain http(s) URLs are allowed".into());
    }
    let host = url.host_str().ok_or("Missing host")?.to_lowercase();
    let full = format!("{host}:{}", url.port_or_known_default().unwrap_or(0));
    let is_allowed = allowed.iter().any(|entry| entry.eq_ignore_ascii_case(&host) || entry.eq_ignore_ascii_case(&full));
    if is_allowed {
        Ok(url)
    } else {
        Err(format!("The extension has no permission to reach {host}"))
    }
}

/// One request. Redirects are not followed. `pin` is the only certificate to accept, when there is one.
pub async fn request(request: Request, allowed: Vec<String>, pin: Option<String>) -> Result<Response, Problem> {
    let url = check(&request.url, &allowed)?;
    let method = request.method.as_deref().unwrap_or("GET").to_uppercase();
    if !["GET", "POST", "PUT", "DELETE", "PATCH", "HEAD"].contains(&method.as_str()) {
        return Err("Unsupported HTTP method".to_string().into());
    }
    if request.body.as_ref().is_some_and(|body| body.len() > MAX_BYTES) {
        return Err("The request body is too large".to_string().into());
    }
    let mut builder = Client::builder().user_agent(AGENT).timeout(Duration::from_secs(20)).redirect(Policy::none());
    if let Some(pin) = &pin {
        builder = builder.use_preconfigured_tls(only(pin)?);
    }
    let client = builder.build().map_err(|error| error.to_string())?;
    let mut call = client.request(Method::from_bytes(method.as_bytes()).map_err(|error| error.to_string())?, url.clone());
    for (name, value) in &request.headers {
        if ["host", "content-length", "transfer-encoding", "connection"].contains(&name.to_lowercase().as_str()) {
            return Err(format!("The {name} header cannot be set by an extension").into());
        }
        call = call.header(name, value);
    }
    if let Some(body) = request.body {
        call = call.body(body);
    }
    let mut response = match call.send().await {
        Ok(response) => response,
        Err(error) => {
            let error = chain(&error);
            return Err(match (error.contains("invalid peer certificate"), pin) {
                (true, Some(_)) => Problem::Changed,
                (true, None) => certificate(url).await.map_or_else(Problem::Other, Problem::Untrusted),
                _ => Problem::Other(error),
            });
        }
    };
    let headers = response.headers().iter().map(|(name, value)| (name.to_string(), String::from_utf8_lossy(value.as_bytes()).into_owned()));
    let (status, headers) = (response.status().as_u16(), headers.collect());
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
        if bytes.len() + chunk.len() > MAX_BYTES {
            return Err("The response is too large".to_string().into());
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Response { status, headers, body: String::from_utf8_lossy(&bytes).into_owned() })
}

/// The certificate a server shows, to ask the user about it. Sends nothing of the extension but the address of the server.
async fn certificate(mut url: Url) -> Result<String, String> {
    url.set_path("/");
    url.set_query(None);
    let client = Client::builder()
        .user_agent(AGENT)
        .timeout(Duration::from_secs(15))
        .redirect(Policy::none())
        .danger_accept_invalid_certs(true)
        .tls_info(true);
    let response = client.build().map_err(|error| error.to_string())?.head(url).send().await.map_err(|error| chain(&error))?;
    let info = response.extensions().get::<TlsInfo>().and_then(TlsInfo::peer_certificate);
    Ok(Sha256::digest(info.ok_or("The server did not present a certificate")?).iter().map(|byte| format!("{byte:02x}")).collect())
}

fn chain(error: &dyn std::error::Error) -> String {
    let more = std::iter::successors(error.source(), |error| error.source()).map(|error| format!(": {error}"));
    std::iter::once(error.to_string()).chain(more).collect()
}

/// Accepts exactly one certificate, so nothing reaches a server that is not the one the user trusted.
#[derive(Debug)]
struct Only {
    pin: Vec<u8>,
    algorithms: WebPkiSupportedAlgorithms,
}

impl ServerCertVerifier for Only {
    fn verify_server_cert(
        &self,
        own: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        if Sha256::digest(own.as_ref()).as_slice() == self.pin.as_slice() {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::InvalidCertificate(CertificateError::ApplicationVerificationFailure))
        }
    }

    fn verify_tls12_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls12_signature(message, cert, dss, &self.algorithms)
    }

    fn verify_tls13_signature(
        &self,
        message: &[u8],
        cert: &CertificateDer<'_>,
        dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        rustls::crypto::verify_tls13_signature(message, cert, dss, &self.algorithms)
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        self.algorithms.supported_schemes()
    }
}

// The same provider that reqwest brings.
#[allow(deprecated)]
fn only(pin: &str) -> Result<rustls::ClientConfig, String> {
    let bytes = (0..pin.len()).step_by(2).map(|at| u8::from_str_radix(pin.get(at..at + 2)?, 16).ok()).collect::<Option<Vec<u8>>>();
    let pin = bytes.filter(|bytes| bytes.len() == 32).ok_or("The certificate must be 64 hex characters (SHA-256)")?;
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let verifier = Arc::new(Only { pin, algorithms: provider.signature_verification_algorithms });
    let config =
        rustls::ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().map_err(|error| error.to_string())?;
    let mut config = config.dangerous().with_custom_certificate_verifier(verifier).with_no_client_auth();
    config.alpn_protocols = vec![b"http/1.1".to_vec()];
    Ok(config)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_allowed_servers_are_reached() {
        let allowed = ["paste.example.org".to_string(), "example.org:8443".to_string()];
        for good in ["https://PASTE.example.org/x", "https://example.org:8443/x"] {
            assert!(check(good, &allowed).is_ok(), "{good}");
        }
        for bad in ["https://example.org/x", "https://evil.example/x", "https://user:pw@paste.example.org/x", "ftp://paste.example.org/x"] {
            assert!(check(bad, &allowed).is_err(), "{bad}");
        }
        assert!(only(&"ab".repeat(31)).is_err() && only("zz").is_err() && only(&"ab".repeat(32)).is_ok());
        assert_eq!((host("https://A.b/x"), host("https://a.b:8443")), ("a.b".into(), "a.b:8443".into()));
    }
}
