use crate::config::ServerConfig;
use crate::error::{Result, VeloError};
use crate::models::ServerTestResult;
use bytes::BytesMut;
use dashmap::DashMap;
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, DigitallySignedStruct, RootCertStore, SignatureScheme};
use std::collections::VecDeque;
use std::pin::Pin;
use std::sync::Arc;
use std::task::{Context, Poll};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader, ReadBuf};
use tokio::net::TcpStream;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore};
use tokio_rustls::client::TlsStream;
use tokio_rustls::TlsConnector;

pub enum NntpStream {
    Plain(TcpStream),
    Tls(Box<TlsStream<TcpStream>>),
}

impl AsyncRead for NntpStream {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_read(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for NntpStream {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<std::io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_write(cx, buf),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_flush(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<std::io::Result<()>> {
        match self.get_mut() {
            Self::Plain(s) => Pin::new(s).poll_shutdown(cx),
            Self::Tls(s) => Pin::new(s.as_mut()).poll_shutdown(cx),
        }
    }
}

#[derive(Debug)]
struct NoCertVerifier;

impl ServerCertVerifier for NoCertVerifier {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> std::result::Result<ServerCertVerified, rustls::Error> {
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> std::result::Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![
            SignatureScheme::RSA_PKCS1_SHA256,
            SignatureScheme::RSA_PKCS1_SHA384,
            SignatureScheme::RSA_PKCS1_SHA512,
            SignatureScheme::ECDSA_NISTP256_SHA256,
            SignatureScheme::ECDSA_NISTP384_SHA384,
            SignatureScheme::RSA_PSS_SHA256,
            SignatureScheme::RSA_PSS_SHA384,
            SignatureScheme::RSA_PSS_SHA512,
            SignatureScheme::ED25519,
        ]
    }
}

fn build_tls_connector(verify_tls: bool) -> TlsConnector {
    let config = if verify_tls {
        let mut root_store = RootCertStore::empty();
        root_store.extend(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        ClientConfig::builder()
            .with_root_certificates(root_store)
            .with_no_client_auth()
    } else {
        ClientConfig::builder()
            .dangerous()
            .with_custom_certificate_verifier(Arc::new(NoCertVerifier))
            .with_no_client_auth()
    };
    TlsConnector::from(Arc::new(config))
}

/// Async NNTP connection with large buffered reader and pipelined BODY support.
pub struct NntpConnection {
    reader: BufReader<NntpStream>,
    timeout: Duration,
    last_used: Instant,
    line_buf: Vec<u8>,
    pub greeting: String,
    pub tls_active: bool,
}

#[derive(Debug)]
pub enum BodyResult {
    Found(Vec<u8>),
    Missing,
}

impl NntpConnection {
    pub async fn connect(cfg: &ServerConfig) -> Result<Self> {
        let timeout = Duration::from_secs(cfg.timeout_secs.max(5));
        let addr = format!("{}:{}", cfg.host.trim(), cfg.port);
        let tcp = tokio::time::timeout(timeout, TcpStream::connect(&addr))
            .await
            .map_err(|_| VeloError::Timeout(format!("connecting to {addr}")))?
            .map_err(VeloError::Io)?;
        let _ = tcp.set_nodelay(true);

        let (stream, tls_active) = if cfg.tls {
            let connector = build_tls_connector(cfg.verify_tls);
            let server_name = ServerName::try_from(cfg.host.trim().to_string())
                .map_err(|e| VeloError::Tls(format!("invalid TLS host '{}': {e}", cfg.host)))?;
            let tls = tokio::time::timeout(timeout, connector.connect(server_name, tcp))
                .await
                .map_err(|_| VeloError::Timeout(format!("TLS handshake with {addr}")))?
                .map_err(|e| VeloError::Tls(format!("TLS handshake failed: {e}")))?;
            (NntpStream::Tls(Box::new(tls)), true)
        } else {
            (NntpStream::Plain(tcp), false)
        };

        let mut conn = Self {
            reader: BufReader::with_capacity(256 * 1024, stream),
            timeout,
            last_used: Instant::now(),
            line_buf: Vec::with_capacity(512),
            greeting: String::new(),
            tls_active,
        };

        let (code, msg) = conn.read_status_line().await?;
        if code != 200 && code != 201 {
            if is_transient_limit_reply(code, &msg) {
                return Err(VeloError::ServerUnavailable(format!(
                    "connection limit/busy greeting from {}: {code} {msg}",
                    cfg.host
                )));
            }
            return Err(VeloError::NntpProtocol(format!(
                "unexpected greeting from {}: {code} {msg}",
                cfg.host
            )));
        }
        conn.greeting = format!("{code} {msg}");

        if !cfg.username.is_empty() {
            conn.authenticate(&cfg.name, &cfg.username, &cfg.password)
                .await?;
        }

        conn.last_used = Instant::now();
        Ok(conn)
    }

    async fn authenticate(&mut self, server: &str, user: &str, pass: &str) -> Result<()> {
        let cmd = format!("AUTHINFO USER {user}\r\n");
        self.write_all_flushed(cmd.as_bytes()).await?;
        let (code, msg) = self.read_status_line().await?;
        match code {
            281 => return Ok(()),
            381 => {}
            _ if is_transient_limit_reply(code, &msg) => {
                return Err(VeloError::ServerUnavailable(format!(
                    "{server}: {code} {msg}"
                )));
            }
            _ => {
                return Err(VeloError::NntpAuth {
                    server: server.to_string(),
                    message: format!("{code} {msg}"),
                });
            }
        }

        let cmd = format!("AUTHINFO PASS {pass}\r\n");
        self.write_all_flushed(cmd.as_bytes()).await?;
        let (code, msg) = self.read_status_line().await?;
        if code != 281 {
            if is_transient_limit_reply(code, &msg) {
                return Err(VeloError::ServerUnavailable(format!(
                    "{server}: {code} {msg}"
                )));
            }
            return Err(VeloError::NntpAuth {
                server: server.to_string(),
                message: format!("{code} {msg}"),
            });
        }
        Ok(())
    }

    pub async fn capabilities(&mut self) -> Result<Vec<String>> {
        self.write_all_flushed(b"CAPABILITIES\r\n").await?;
        let (code, _) = self.read_status_line().await?;
        if code != 101 {
            return Ok(Vec::new());
        }
        let body = self.read_multiline_dot_unstuffed().await?;
        let text = String::from_utf8_lossy(&body);
        Ok(text
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect())
    }

    /// Fetches a single article body by Message-ID (without angle brackets).
    pub async fn fetch_body(&mut self, message_id: &str) -> Result<BodyResult> {
        let mut results = self.fetch_bodies_pipelined(&[message_id]).await?;
        results
            .pop()
            .ok_or_else(|| VeloError::NntpProtocol("empty pipelined response".into()))
    }

    /// Sends a batch of `BODY <msg-id>` commands in a single TCP flush (NNTP pipelining),
    /// eliminating inter-article RTT stalls, then reads back responses in strict FIFO order.
    pub async fn fetch_bodies_pipelined(&mut self, message_ids: &[&str]) -> Result<Vec<BodyResult>> {
        if message_ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut cmd_buf = BytesMut::with_capacity(message_ids.len() * 64);
        for id in message_ids {
            let clean = id.trim().trim_start_matches('<').trim_end_matches('>');
            cmd_buf.extend_from_slice(b"BODY <");
            cmd_buf.extend_from_slice(clean.as_bytes());
            cmd_buf.extend_from_slice(b">\r\n");
        }
        self.write_all_flushed(&cmd_buf).await?;

        let mut results = Vec::with_capacity(message_ids.len());
        for _ in message_ids {
            let (code, msg) = self.read_status_line().await?;
            match code {
                222 => {
                    let data = self.read_multiline_dot_unstuffed().await?;
                    results.push(BodyResult::Found(data));
                }
                code if is_missing_article_code(code) => {
                    results.push(BodyResult::Missing);
                }
                _ if is_transient_body_error(code, &msg) => {
                    return Err(VeloError::ServerUnavailable(format!(
                        "NNTP transient/server error: {code} {msg}"
                    )));
                }
                480 => {
                    return Err(VeloError::NntpAuth {
                        server: "session".into(),
                        message: format!("re-auth required: {code} {msg}"),
                    });
                }
                _ => {
                    return Err(VeloError::NntpProtocol(format!(
                        "unexpected BODY response: {code} {msg}"
                    )));
                }
            }
        }
        self.last_used = Instant::now();
        Ok(results)
    }

    pub async fn stat(&mut self, message_id: &str) -> Result<bool> {
        let clean = message_id.trim().trim_start_matches('<').trim_end_matches('>');
        let cmd = format!("STAT <{clean}>\r\n");
        self.write_all_flushed(cmd.as_bytes()).await?;
        let (code, msg) = self.read_status_line().await?;
        self.last_used = Instant::now();
        match code {
            223 => Ok(true),
            code if is_missing_article_code(code) => Ok(false),
            _ if is_transient_body_error(code, &msg) => Err(VeloError::ServerUnavailable(format!(
                "NNTP transient STAT response: {code} {msg}"
            ))),
            _ => Err(VeloError::NntpProtocol(format!("unexpected STAT: {code} {msg}"))),
        }
    }

    pub async fn quit(mut self) {
        let _ = tokio::time::timeout(Duration::from_secs(2), async {
            let _ = self.reader.get_mut().write_all(b"QUIT\r\n").await;
            let _ = self.reader.get_mut().flush().await;
            let _ = self.reader.get_mut().shutdown().await;
        })
        .await;
    }

    async fn write_all_flushed(&mut self, bytes: &[u8]) -> Result<()> {
        tokio::time::timeout(self.timeout, async {
            self.reader.get_mut().write_all(bytes).await?;
            self.reader.get_mut().flush().await
        })
        .await
        .map_err(|_| VeloError::Timeout("NNTP write timed out".into()))?
        .map_err(VeloError::Io)
    }

    async fn read_status_line(&mut self) -> Result<(u16, String)> {
        self.line_buf.clear();
        let n = tokio::time::timeout(self.timeout, self.reader.read_until(b'\n', &mut self.line_buf))
            .await
            .map_err(|_| VeloError::Timeout("NNTP status line read timed out".into()))?
            .map_err(VeloError::Io)?;
        if n == 0 {
            return Err(VeloError::NntpProtocol("server closed connection".into()));
        }
        let line = String::from_utf8_lossy(&self.line_buf).trim().to_string();
        if line.len() < 3 {
            return Err(VeloError::NntpProtocol(format!("short response line: {line}")));
        }
        let code = line[..3]
            .parse::<u16>()
            .map_err(|_| VeloError::NntpProtocol(format!("invalid status code: {line}")))?;
        let msg = line[3..].trim().to_string();
        Ok((code, msg))
    }

    async fn read_multiline_dot_unstuffed(&mut self) -> Result<Vec<u8>> {
        let mut out = Vec::with_capacity(768 * 1024);
        loop {
            self.line_buf.clear();
            let n = tokio::time::timeout(
                self.timeout,
                self.reader.read_until(b'\n', &mut self.line_buf),
            )
            .await
            .map_err(|_| VeloError::Timeout("NNTP body read timed out".into()))?
            .map_err(VeloError::Io)?;
            if n == 0 {
                return Err(VeloError::NntpProtocol(
                    "EOF before multiline terminator".into(),
                ));
            }
            let line = self.line_buf.as_slice();
            if line == b".\r\n" || line == b".\n" || line == b"." {
                break;
            }
            if line.starts_with(b"..") {
                out.extend_from_slice(&line[1..]);
            } else {
                out.extend_from_slice(line);
            }
        }
        Ok(out)
    }
}

/// Tests connectivity, TLS handshake, authentication, and server capabilities.
pub async fn test_server_connection(cfg: &ServerConfig) -> ServerTestResult {
    if cfg.host.trim().is_empty() {
        return ServerTestResult {
            ok: false,
            latency_ms: 0.0,
            greeting: None,
            tls_active: false,
            capabilities: Vec::new(),
            error: Some("Host cannot be empty".into()),
        };
    }
    let start = Instant::now();
    match NntpConnection::connect(cfg).await {
        Ok(mut conn) => {
            let latency_ms = (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0;
            let greeting = Some(conn.greeting.clone());
            let tls_active = conn.tls_active;
            let capabilities = conn.capabilities().await.unwrap_or_default();
            conn.quit().await;
            ServerTestResult {
                ok: true,
                latency_ms,
                greeting,
                tls_active,
                capabilities,
                error: None,
            }
        }
        Err(e) => ServerTestResult {
            ok: false,
            latency_ms: (start.elapsed().as_secs_f64() * 1000.0 * 10.0).round() / 10.0,
            greeting: None,
            tls_active: false,
            capabilities: Vec::new(),
            error: Some(e.to_string()),
        },
    }
}

struct ServerPoolEntry {
    semaphore: Arc<Semaphore>,
    idle: Arc<Mutex<VecDeque<NntpConnection>>>,
    max_connections: usize,
    config_fingerprint: String,
}

/// Pooled async NNTP connection manager bounded by each server's configured connection limit.
pub struct NntpPool {
    pools: DashMap<String, ServerPoolEntry>,
    idle_ttl: Duration,
}

pub struct PooledConnection {
    conn: Option<NntpConnection>,
    idle: Arc<Mutex<VecDeque<NntpConnection>>>,
    reused: bool,
    _permit: OwnedSemaphorePermit,
}

impl PooledConnection {
    pub fn conn_mut(&mut self) -> &mut NntpConnection {
        self.conn.as_mut().expect("connection present")
    }

    /// Returns `true` if this connection was popped from the idle pool rather than freshly dialed.
    pub fn is_reused(&self) -> bool {
        self.reused
    }

    /// Marks the connection as broken so it is discarded instead of returned to the idle pool.
    pub fn discard(mut self) {
        self.conn.take();
    }
}

impl Drop for PooledConnection {
    fn drop(&mut self) {
        if let Some(conn) = self.conn.take() {
            if let Ok(mut guard) = self.idle.try_lock() {
                guard.push_back(conn);
                return;
            }
            let idle = Arc::clone(&self.idle);
            tokio::spawn(async move {
                idle.lock().await.push_back(conn);
            });
        }
    }
}

impl Default for NntpPool {
    fn default() -> Self {
        Self::new(Duration::from_secs(45))
    }
}

impl NntpPool {
    pub fn new(idle_ttl: Duration) -> Self {
        Self {
            pools: DashMap::new(),
            idle_ttl,
        }
    }

    pub fn invalidate_server(&self, server_id: &str) {
        self.pools.remove(server_id);
    }

    pub fn sync_configs(&self, configs: &[ServerConfig]) {
        for cfg in configs {
            let fp = fingerprint(cfg);
            let max_c = cfg.connections.max(1);
            let needs_reset = self
                .pools
                .get(&cfg.id)
                .map(|e| e.max_connections != max_c || e.config_fingerprint != fp)
                .unwrap_or(true);
            if needs_reset {
                self.pools.insert(
                    cfg.id.clone(),
                    ServerPoolEntry {
                        semaphore: Arc::new(Semaphore::new(max_c)),
                        idle: Arc::new(Mutex::new(VecDeque::new())),
                        max_connections: max_c,
                        config_fingerprint: fp,
                    },
                );
            }
        }
    }

    pub async fn try_acquire(&self, cfg: &ServerConfig) -> Result<Option<PooledConnection>> {
        let (sem, idle) = self.get_or_create_entry(cfg);
        let Ok(permit) = sem.try_acquire_owned() else {
            return Ok(None);
        };
        let (conn, reused) = self.pop_or_connect(cfg, &idle).await?;
        Ok(Some(PooledConnection {
            conn: Some(conn),
            idle,
            reused,
            _permit: permit,
        }))
    }

    /// Acquires an already-open, non-stale idle connection without dialing a new TCP socket.
    /// Used during brief `502` connection-limit backoff so active sockets keep running at full speed.
    pub async fn try_acquire_idle(&self, cfg: &ServerConfig) -> Option<PooledConnection> {
        let (sem, idle) = self.get_or_create_entry(cfg);
        let permit = sem.try_acquire_owned().ok()?;
        let now = Instant::now();
        loop {
            let candidate = idle.lock().await.pop_back();
            match candidate {
                Some(conn) if now.duration_since(conn.last_used) < self.idle_ttl => {
                    return Some(PooledConnection {
                        conn: Some(conn),
                        idle,
                        reused: true,
                        _permit: permit,
                    });
                }
                Some(stale) => {
                    tokio::spawn(async move { stale.quit().await });
                }
                None => return None,
            }
        }
    }

    pub async fn acquire(&self, cfg: &ServerConfig) -> Result<PooledConnection> {
        let (sem, idle) = self.get_or_create_entry(cfg);
        let permit = sem
            .acquire_owned()
            .await
            .map_err(|_| VeloError::ServerUnavailable(cfg.name.clone()))?;
        let (conn, reused) = self.pop_or_connect(cfg, &idle).await?;
        Ok(PooledConnection {
            conn: Some(conn),
            idle,
            reused,
            _permit: permit,
        })
    }

    pub async fn reap_idle(&self) {
        let now = Instant::now();
        let ttl = self.idle_ttl;
        let idle_queues: Vec<Arc<Mutex<VecDeque<NntpConnection>>>> = self
            .pools
            .iter()
            .map(|e| Arc::clone(&e.value().idle))
            .collect();
        for q in idle_queues {
            let mut stale = Vec::new();
            {
                let mut guard = q.lock().await;
                let mut kept = VecDeque::new();
                while let Some(c) = guard.pop_front() {
                    if now.duration_since(c.last_used) < ttl {
                        kept.push_back(c);
                    } else {
                        stale.push(c);
                    }
                }
                *guard = kept;
            }
            for c in stale {
                c.quit().await;
            }
        }
    }

    fn get_or_create_entry(
        &self,
        cfg: &ServerConfig,
    ) -> (Arc<Semaphore>, Arc<Mutex<VecDeque<NntpConnection>>>) {
        if let Some(entry) = self.pools.get(&cfg.id) {
            return (Arc::clone(&entry.semaphore), Arc::clone(&entry.idle));
        }
        let max_c = cfg.connections.max(1);
        let sem = Arc::new(Semaphore::new(max_c));
        let idle = Arc::new(Mutex::new(VecDeque::new()));
        self.pools.insert(
            cfg.id.clone(),
            ServerPoolEntry {
                semaphore: Arc::clone(&sem),
                idle: Arc::clone(&idle),
                max_connections: max_c,
                config_fingerprint: fingerprint(cfg),
            },
        );
        (sem, idle)
    }

    async fn pop_or_connect(
        &self,
        cfg: &ServerConfig,
        idle: &Arc<Mutex<VecDeque<NntpConnection>>>,
    ) -> Result<(NntpConnection, bool)> {
        let now = Instant::now();
        loop {
            let candidate = idle.lock().await.pop_back();
            match candidate {
                Some(c) if now.duration_since(c.last_used) < self.idle_ttl => {
                    return Ok((c, true));
                }
                Some(stale) => {
                    tokio::spawn(async move { stale.quit().await });
                }
                None => break,
            }
        }
        Ok((NntpConnection::connect(cfg).await?, false))
    }
}

/// NNTP status codes indicating a permanently missing/unavailable article for `BODY`/`STAT`.
/// - `430`: No article with that message-id (RFC 3977)
/// - `423`: No article with that number
/// - `420`: Current article number is invalid
/// - `451`: Unavailable for legal reasons / DMCA takedown (used by Giganews et al.)
fn is_missing_article_code(code: u16) -> bool {
    matches!(code, 430 | 423 | 420 | 451)
}

fn is_transient_body_error(code: u16, msg: &str) -> bool {
    if matches!(code, 400 | 502 | 503 | 504) {
        return true;
    }
    if code == 500 {
        let lower = msg.to_ascii_lowercase();
        let is_syntax_or_unknown = lower.contains("unknown")
            || lower.contains("not recognized")
            || lower.contains("unrecognized")
            || lower.contains("syntax")
            || lower.contains("unsupported")
            || lower.contains("not implemented")
            || lower.contains("what");
        return !is_syntax_or_unknown;
    }
    false
}

fn is_transient_limit_reply(code: u16, msg: &str) -> bool {
    if matches!(code, 400 | 503) {
        return true;
    }
    if code == 502 {
        let lower = msg.to_ascii_lowercase();
        return lower.contains("connection")
            || lower.contains("too many")
            || lower.contains("limit")
            || lower.contains("max")
            || lower.contains("concurrent")
            || lower.contains("simultaneous")
            || lower.contains("busy")
            || lower.contains("throttl")
            || lower.contains("try again");
    }
    false
}

fn fingerprint(cfg: &ServerConfig) -> String {
    format!(
        "{}:{}:{}:{}:{}:{}",
        cfg.host, cfg.port, cfg.tls, cfg.verify_tls, cfg.username, cfg.password
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[test]
    fn classifies_502_connection_limit_vs_bad_credentials() {
        assert!(is_transient_limit_reply(502, "Too many connections (max 20)"));
        assert!(is_transient_limit_reply(502, "Your per-user connection limit reached"));
        assert!(is_transient_limit_reply(400, "Service temporarily unavailable"));
        assert!(is_transient_limit_reply(503, "Try again later"));
        assert!(!is_transient_limit_reply(502, "Authentication failed"));
        assert!(!is_transient_limit_reply(502, "Access denied"));
        assert!(!is_transient_limit_reply(481, "Invalid username or password"));

        assert!(is_transient_body_error(500, "server error"));
        assert!(is_transient_body_error(500, "Internal error, try again"));
        assert!(is_transient_body_error(503, "Service unavailable"));
        assert!(!is_transient_body_error(500, "Command not recognized"));
        assert!(!is_transient_body_error(500, "Unknown command"));
        assert!(!is_transient_body_error(501, "Syntax error"));

        assert!(is_missing_article_code(430));
        assert!(is_missing_article_code(423));
        assert!(is_missing_article_code(420));
        assert!(is_missing_article_code(451));
        assert!(!is_missing_article_code(222));
        assert!(!is_missing_article_code(503));
    }

    #[tokio::test]
    async fn pipelined_body_and_dot_unstuffing_against_mock_nntp() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();

        let server = tokio::spawn(async move {
            let (socket, _) = listener.accept().await.unwrap();
            let mut reader = BufReader::new(socket);
            reader
                .get_mut()
                .write_all(b"200 Mock VeloNNTP ready\r\n")
                .await
                .unwrap();

            let mut line = String::new();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(line.trim(), "AUTHINFO USER alice");
            reader.get_mut().write_all(b"381 pass\r\n").await.unwrap();

            line.clear();
            reader.read_line(&mut line).await.unwrap();
            assert_eq!(line.trim(), "AUTHINFO PASS secret");
            reader.get_mut().write_all(b"281 ok\r\n").await.unwrap();

            // Read 3 pipelined BODY requests before responding
            let mut b1 = String::new();
            let mut b2 = String::new();
            let mut b3 = String::new();
            reader.read_line(&mut b1).await.unwrap();
            reader.read_line(&mut b2).await.unwrap();
            reader.read_line(&mut b3).await.unwrap();
            assert_eq!(b1.trim(), "BODY <seg1@test>");
            assert_eq!(b2.trim(), "BODY <missing@test>");
            assert_eq!(b3.trim(), "BODY <dmca@test>");

            reader
                .get_mut()
                .write_all(
                    b"222 0 <seg1@test> body\r\nhello\r\n..dotline\r\n.\r\n\
                      430 no such article\r\n\
                      451 0 <dmca@test>\r\n",
                )
                .await
                .unwrap();
            reader.get_mut().flush().await.unwrap();
        });

        let cfg = ServerConfig {
            host: "127.0.0.1".into(),
            port,
            username: "alice".into(),
            password: "secret".into(),
            tls: false,
            ..Default::default()
        };

        let mut conn = NntpConnection::connect(&cfg).await.unwrap();
        let res = conn
            .fetch_bodies_pipelined(&["seg1@test", "missing@test", "dmca@test"])
            .await
            .unwrap();
        assert_eq!(res.len(), 3);
        match &res[0] {
            BodyResult::Found(bytes) => assert_eq!(bytes, b"hello\r\n.dotline\r\n"),
            BodyResult::Missing => panic!("expected body"),
        }
        assert!(matches!(res[1], BodyResult::Missing));
        assert!(matches!(res[2], BodyResult::Missing));
        conn.quit().await;
        server.await.unwrap();
    }
}
