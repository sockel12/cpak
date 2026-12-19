//! An HTTPS request to a server in this process, so the check needs no network.

use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use rcgen::{CertificateParams, KeyPair};
use rustls::crypto::CryptoProvider;
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use ureq::tls::{Certificate, RootCerts, TlsConfig};

use super::{Config, During, Failure, ensure};

const BODY: &str = "served over TLS";
const TIMEOUT: Duration = Duration::from_secs(20);

pub fn round_trip(_: &Config) -> Result<(), Failure> {
    #[expect(
        deprecated,
        reason = "ring only lacks post-quantum key exchange; aws-lc, the alternative, does not build for i686-musl"
    )]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let (certificate, key) = self_signed_certificate()?;
    let server_config = ServerConfig::builder_with_provider(Arc::clone(&provider))
        .with_safe_default_protocol_versions()
        .and_then(|builder| {
            builder.with_no_client_auth().with_single_cert(vec![certificate.clone()], key)
        })
        .map_err(unexpected("configure TLS server"))?;

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).during("bind loopback socket")?;
    let port = listener.local_addr().during("read socket address")?.port();
    let server = thread::spawn(move || serve_once(&listener, server_config));

    // On failure the server thread may still be waiting in accept(); it ends with the process.
    let body = fetch(port, &certificate, provider)?;
    server.join().unwrap_or_else(|_| Err(Failure::Unexpected("TLS server panicked".to_owned())))?;
    ensure(body == BODY, "response body differs from what the server sent")
}

fn self_signed_certificate() -> Result<(CertificateDer<'static>, PrivateKeyDer<'static>), Failure> {
    let mut params = CertificateParams::new(vec![Ipv4Addr::LOCALHOST.to_string()])
        .map_err(unexpected("describe certificate"))?;
    // Machines with a dead clock battery boot in 1970; the certificate must still be valid there.
    params.not_before = rcgen::date_time_ymd(1970, 1, 1);
    let key = KeyPair::generate().map_err(unexpected("generate key pair"))?;
    let certificate = params.self_signed(&key).map_err(unexpected("sign certificate"))?;
    let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(key.serialize_der()));
    Ok((certificate.der().clone(), key))
}

fn serve_once(listener: &TcpListener, config: ServerConfig) -> Result<(), Failure> {
    let (socket, _) = listener.accept().during("accept connection")?;
    socket.set_read_timeout(Some(TIMEOUT)).during("set socket timeout")?;
    let connection =
        ServerConnection::new(Arc::new(config)).map_err(unexpected("start TLS session"))?;
    let mut stream = StreamOwned::new(connection, socket);

    read_request_head(&mut stream)?;
    let response = format!(
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{BODY}",
        BODY.len()
    );
    stream.write_all(response.as_bytes()).during("send response")?;
    stream.conn.send_close_notify();
    stream.flush().during("finish TLS session")
}

fn read_request_head(stream: &mut StreamOwned<ServerConnection, TcpStream>) -> Result<(), Failure> {
    let mut head = Vec::new();
    let mut chunk = [0u8; 512];
    while !head.windows(4).any(|window| window == b"\r\n\r\n") {
        let read = stream.read(&mut chunk).during("read request")?;
        ensure(read > 0, "client closed the connection before sending a request")?;
        head.extend_from_slice(&chunk[..read]);
    }
    Ok(())
}

fn fetch(
    port: u16,
    trusted: &CertificateDer<'static>,
    provider: Arc<CryptoProvider>,
) -> Result<String, Failure> {
    let roots = RootCerts::new_with_certs(&[Certificate::from_der(trusted).to_owned()]);
    let tls =
        TlsConfig::builder().root_certs(roots).unversioned_rustls_crypto_provider(provider).build();
    let agent = ureq::Agent::config_builder()
        .tls_config(tls)
        .timeout_global(Some(TIMEOUT))
        .build()
        .new_agent();

    let mut response = agent
        .get(format!("https://{}:{port}/", Ipv4Addr::LOCALHOST))
        .call()
        .map_err(unexpected("send HTTPS request"))?;
    response.body_mut().read_to_string().map_err(unexpected("read HTTPS response"))
}

fn unexpected<E: std::fmt::Display>(action: &'static str) -> impl Fn(E) -> Failure {
    move |error| Failure::Unexpected(format!("{action}: {error}"))
}
