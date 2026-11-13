//! The local server: one port that speaks HTTP and HTTPS.
//!
//! PalmLite: HTTPS serves the web client and upgrades `/ws` to the control
//! WebSocket. Plain HTTP exists only to hand out the CA certificate on first
//! setup: it serves a static instructions page and the certificate, nothing
//! else. Only peers on the Mac's own subnets may connect at all.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, Instant, UNIX_EPOCH};

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::{Role, WebSocketConfig};

use crate::api::HostEvent;
use crate::host::{Shared, lan_addresses, local_networks, peer_allowed};
use crate::{auth, session, tls};

const PORT_ATTEMPTS: u16 = 20;
const HEAD_LIMIT: usize = 16 * 1024;
/// Deadlines before a device has proven anything. Phones on the same Wi-Fi
/// need a fraction of this; short limits keep idle sockets from holding the
/// connection slots real phones need.
const HEAD_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_TIMEOUT: Duration = Duration::from_secs(30);
const TLS_TIMEOUT: Duration = Duration::from_secs(5);
/// Open connections, so idle sockets from one device can't use up the app's
/// file descriptors and lock out real phones.
const MAX_CONNECTIONS: usize = 128;
const MAX_CONNECTIONS_PER_ADDRESS: usize = 16;
/// Kept for IPv4-mapped peers; the server doesn't accept IPv6.
const MAX_CONNECTIONS_PER_PREFIX: usize = MAX_CONNECTIONS / 2;
/// How often a refused connection is written to the log at most.
const REFUSAL_LOG_INTERVAL: Duration = Duration::from_secs(60);
const MAX_REQUESTS_PER_CONNECTION: usize = 200;
const MAX_KEEP_ALIVE: Duration = Duration::from_secs(120);
/// Largest WebSocket message. Text is capped far lower (see
/// `session::MAX_TEXT`); this only bounds what a device can make the Mac
/// buffer before parsing.
pub const MAX_MESSAGE: usize = 64 * 1024;
const IDENTITY_CHECK: Duration = Duration::from_secs(60 * 60);
const IDENTITY_RETRY: Duration = Duration::from_secs(60);
/// A failed write of the trusted devices is tried again about once a minute.
const TRUST_RETRY_TICKS: u64 = 12;
/// Where plain HTTP serves the CA certificate.
pub const CERTIFICATE_PATH: &str = "/palmlite.crt";

/// IPv4 only. IPv6 link-local peers can't be told apart by interface once
/// accepted (Wi-Fi, AirDrop's `awdl0` and VPN tunnels all use `fe80::`), and
/// the certificate can't name IPv6 addresses. Phones that try IPv6 first for
/// `name.local` are refused at once and fall back to IPv4.
fn bind(port: u16) -> std::io::Result<TcpListener> {
    let v4 = std::net::TcpListener::bind(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))?;
    v4.set_nonblocking(true)?;
    TcpListener::from_std(v4)
}

pub(crate) async fn start(shared: Arc<Shared>, shutdown: watch::Receiver<bool>) -> std::io::Result<(u16, bool)> {
    let preferred = shared.config().port;
    let mut last_err = None;
    let mut bound = None;
    let attempts = if preferred == 0 { 1 } else { PORT_ATTEMPTS };
    for offset in 0..attempts {
        let Some(port) = preferred.checked_add(offset) else { break };
        match bind(port) {
            Ok(listeners) => {
                bound = Some(listeners);
                break;
            }
            Err(err) => last_err = Some(err),
        }
    }
    let Some(listener) = bound else {
        let err = last_err.unwrap_or_else(|| std::io::Error::other("no port available"));
        return Err(std::io::Error::new(err.kind(), format!("could not listen on port {preferred}: {err}")));
    };
    let port = listener.local_addr()?.port();
    shared.port.store(port, Ordering::Relaxed);

    let addresses = lan_addresses();
    let names = identity_names(&shared, &addresses);
    let identity_due = next_identity_check(refresh_identity(&shared, names.clone()).await);

    tokio::spawn(accept_loop(shared.clone(), listener, shutdown.clone()));
    tokio::spawn(housekeeping(shared.clone(), addresses, names, identity_due, shutdown));
    Ok((port, preferred != 0 && port != preferred))
}

/// Names the server certificate must cover right now.
fn identity_names(shared: &Shared, addresses: &[IpAddr]) -> Vec<String> {
    tls::server_names(&shared.config().host_name, addresses)
}

/// Create or reissue the TLS certificate for `names`. Returns whether HTTPS
/// is set up as well as it can be.
async fn refresh_identity(shared: &Arc<Shared>, names: Vec<String>) -> bool {
    let Some(dir) = shared.data_dir() else { return true };
    let result = tokio::task::spawn_blocking(move || tls::load_identity(&dir.join("tls"), &names)).await;
    match result {
        Ok(Ok(identity)) => {
            *shared.tls.write().unwrap_or_else(|p| p.into_inner()) = Some(Arc::new(identity));
            return true;
        }
        Ok(Err(err)) => tracing::error!(%err, "HTTPS is unavailable"),
        Err(err) => tracing::error!(%err, "certificate task failed"),
    }
    false
}

/// When to look at the certificate again: soon after a failure, and every so
/// often anyway, so a Mac that runs for months renews it before it expires.
fn next_identity_check(refreshed: bool) -> Instant {
    Instant::now() + if refreshed { IDENTITY_CHECK } else { IDENTITY_RETRY }
}

async fn housekeeping(
    shared: Arc<Shared>,
    mut addresses: Vec<IpAddr>,
    mut names: Vec<String>,
    mut identity_due: Instant,
    mut shutdown: watch::Receiver<bool>,
) {
    let mut ticker = tokio::time::interval(Duration::from_secs(5));
    let mut ticks = 0u64;
    loop {
        tokio::select! {
            _ = ticker.tick() => {}
            _ = shutdown.changed() => return,
        }
        let rotated = shared.state().pairing.refresh(Instant::now());
        let current = lan_addresses();
        let moved = current != addresses;
        if moved {
            addresses = current;
        }
        // A new address, or the Mac renamed in System Settings, needs a
        // certificate that names it.
        let wanted = identity_names(&shared, &addresses);
        if wanted != names || Instant::now() >= identity_due {
            names = wanted;
            identity_due = next_identity_check(refresh_identity(&shared, names.clone()).await);
        }
        if rotated || moved {
            shared.emit(HostEvent::PairingChanged);
        }
        ticks += 1;
        if ticks.is_multiple_of(TRUST_RETRY_TICKS) {
            let saving = shared.clone();
            let _ = tokio::task::spawn_blocking(move || {
                // A device can pass its 30 days while the Mac stays on.
                if !saving.prune_trust() && saving.trust_unsaved() {
                    saving.save_trust();
                }
            })
            .await;
        }
    }
}

/// Writes refused connections to the log at most once per
/// [`REFUSAL_LOG_INTERVAL`], with a count, so a stranger opening connections
/// in a loop can't fill the disk.
#[derive(Default)]
pub(crate) struct RefusalLog {
    logged_at: Option<Instant>,
    unlogged: u64,
}

impl RefusalLog {
    /// Count a refusal. Returns how many to report when a line is due.
    pub(crate) fn note(&mut self, now: Instant) -> Option<u64> {
        self.unlogged += 1;
        let due = self.logged_at.is_none_or(|at| now.duration_since(at) >= REFUSAL_LOG_INTERVAL);
        if !due {
            return None;
        }
        self.logged_at = Some(now);
        Some(std::mem::take(&mut self.unlogged))
    }
}

async fn accept_loop(shared: Arc<Shared>, listener: TcpListener, mut shutdown: watch::Receiver<bool>) {
    let mut refusals = RefusalLog::default();
    loop {
        let accepted = tokio::select! {
            accepted = listener.accept() => accepted,
            _ = shutdown.changed() => return,
        };
        match accepted {
            Ok((stream, peer)) => {
                let peer = peer.ip().to_canonical();
                if !peer_allowed(peer, &local_networks()) {
                    if let Some(count) = refusals.note(Instant::now()) {
                        tracing::info!(%peer, count, "refused connections from outside the Mac's networks");
                    }
                    drop(stream);
                    continue;
                }
                let Some(slot) = ConnectionSlot::take(&shared, peer) else {
                    tracing::debug!(%peer, "too many connections; refusing");
                    continue;
                };
                let shared = shared.clone();
                let shutdown = shutdown.clone();
                tokio::spawn(async move {
                    let _slot = slot;
                    connection(shared, stream, peer, shutdown).await;
                });
            }
            Err(err) => {
                // EMFILE and friends: back off instead of spinning.
                tracing::warn!(%err, "accept failed");
                tokio::time::sleep(Duration::from_millis(100)).await;
            }
        }
    }
}

fn open_connections(shared: &Shared) -> usize {
    shared.connections.lock().unwrap_or_else(|p| p.into_inner()).values().sum()
}

/// Counts an open connection until dropped.
pub(crate) struct ConnectionSlot {
    shared: Arc<Shared>,
    peer: IpAddr,
}

impl ConnectionSlot {
    pub(crate) fn take(shared: &Arc<Shared>, peer: IpAddr) -> Option<Self> {
        let prefix = auth::throttle_key(peer);
        let mut open = shared.connections.lock().unwrap_or_else(|p| p.into_inner());
        let total: usize = open.values().sum();
        let in_prefix: usize = open.iter().filter(|(a, _)| auth::throttle_key(**a) == prefix).map(|(_, n)| n).sum();
        let mine = open.entry(peer).or_insert(0);
        if total >= MAX_CONNECTIONS || in_prefix >= MAX_CONNECTIONS_PER_PREFIX || *mine >= MAX_CONNECTIONS_PER_ADDRESS {
            if *mine == 0 {
                open.remove(&peer);
            }
            return None;
        }
        *mine += 1;
        Some(Self { shared: shared.clone(), peer })
    }
}

impl Drop for ConnectionSlot {
    fn drop(&mut self) {
        let mut open = self.shared.connections.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(count) = open.get_mut(&self.peer) {
            *count -= 1;
            if *count == 0 {
                open.remove(&self.peer);
            }
        }
    }
}

async fn connection(shared: Arc<Shared>, stream: TcpStream, peer: IpAddr, shutdown: watch::Receiver<bool>) {
    let _ = stream.set_nodelay(true);
    let mut first = [0u8; 1];
    match timeout(HEAD_TIMEOUT, stream.peek(&mut first)).await {
        Ok(Ok(1)) => {}
        _ => return,
    }
    // 0x16 is a TLS handshake record; anything else is plain HTTP.
    if first[0] == 0x16 {
        let identity = shared.tls.read().unwrap_or_else(|p| p.into_inner()).clone();
        let Some(identity) = identity else { return };
        let acceptor = tokio_rustls::TlsAcceptor::from(identity.config.clone());
        match timeout(TLS_TIMEOUT, acceptor.accept(stream)).await {
            Ok(Ok(tls)) => serve(shared, tls, peer, true, shutdown).await,
            Ok(Err(err)) => tracing::debug!(%err, %peer, "TLS handshake failed"),
            Err(_) => tracing::debug!(%peer, "TLS handshake timed out"),
        }
    } else {
        serve(shared, stream, peer, false, shutdown).await;
    }
}

#[derive(Debug)]
pub(crate) struct Request {
    pub method: String,
    pub path: String,
    pub headers: Vec<(String, String)>,
    pub http10: bool,
}

impl Request {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    fn header_has_token(&self, name: &str, token: &str) -> bool {
        self.header(name).is_some_and(|v| v.split(',').any(|t| t.trim().eq_ignore_ascii_case(token)))
    }

    fn keep_alive(&self) -> bool {
        if self.http10 {
            self.header_has_token("connection", "keep-alive")
        } else {
            !self.header_has_token("connection", "close")
        }
    }
}

pub(crate) fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                let hex = bytes.get(i + 1..i + 3)?;
                // from_str_radix would also take a sign, as in `%+1`.
                if !hex.iter().all(u8::is_ascii_hexdigit) {
                    return None;
                }
                let value = u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok()?;
                out.push(value);
                i += 3;
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8(out).ok()
}

pub(crate) fn parse_head(head: &[u8]) -> Option<Request> {
    let text = std::str::from_utf8(head).ok()?;
    let mut lines = text.split("\r\n");
    let mut start = lines.next()?.split(' ');
    let method = start.next()?.to_string();
    let target = start.next()?;
    let version = start.next()?;
    if !version.starts_with("HTTP/1.") || start.next().is_some() {
        return None;
    }
    // Nothing PalmLite serves takes a query; it is ignored.
    let raw_path = target.split_once('?').map_or(target, |(path, _)| path);
    let path = percent_decode(raw_path)?;
    let mut headers = Vec::new();
    for line in lines {
        if line.is_empty() {
            continue;
        }
        let (name, value) = line.split_once(':')?;
        headers.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
    }
    // A proxy in front could read a different copy of these than this server
    // does, which is how requests get smuggled past it.
    for name in ["host", "content-length", "transfer-encoding"] {
        if headers.iter().filter(|(k, _)| k == name).count() > 1 {
            return None;
        }
    }
    Some(Request { method, path, headers, http10: version == "HTTP/1.0" })
}

/// Read one request head. Leftover bytes stay in `buf` for the next request.
async fn read_head<S: AsyncRead + Unpin>(stream: &mut S, buf: &mut Vec<u8>, first: bool) -> Option<Vec<u8>> {
    let deadline = if first { HEAD_TIMEOUT } else { IDLE_TIMEOUT };
    let read = async {
        let mut chunk = [0u8; 4096];
        // Only rescan the bytes that could complete a terminator.
        let mut scanned = 0;
        loop {
            if let Some(end) = buf[scanned..].windows(4).position(|w| w == b"\r\n\r\n").map(|i| i + scanned) {
                let head = buf[..end].to_vec();
                buf.drain(..end + 4);
                return Some(head);
            }
            scanned = buf.len().saturating_sub(3);
            if buf.len() > HEAD_LIMIT {
                return None;
            }
            let n = stream.read(&mut chunk).await.ok()?;
            if n == 0 {
                return None;
            }
            buf.extend_from_slice(&chunk[..n]);
        }
    };
    timeout(deadline, read).await.ok().flatten()
}

#[derive(Debug)]
pub(crate) struct Response {
    status: u16,
    content_type: &'static str,
    body: Arc<Vec<u8>>,
    headers: Vec<(&'static str, String)>,
}

impl Response {
    fn new(status: u16, content_type: &'static str, body: impl Into<Arc<Vec<u8>>>) -> Self {
        Self { status, content_type, body: body.into(), headers: Vec::new() }
    }

    fn text(status: u16, text: &str) -> Self {
        Self::new(status, "text/plain; charset=utf-8", text.as_bytes().to_vec())
    }

    fn header(mut self, name: &'static str, value: impl Into<String>) -> Self {
        self.headers.push((name, value.into()));
        self
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        304 => "Not Modified",
        400 => "Bad Request",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        421 => "Misdirected Request",
        426 => "Upgrade Required",
        _ => "Error",
    }
}

const CSP: &str = "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; img-src 'self' data: blob:; \
connect-src 'self' wss:; worker-src 'self'; manifest-src 'self'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

async fn write_response<S: AsyncWrite + Unpin>(
    stream: &mut S,
    response: &Response,
    head_only: bool,
    keep_alive: bool,
) -> std::io::Result<()> {
    let mut head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: {}\r\nContent-Length: {}\r\nConnection: {}\r\n\
X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\nX-Frame-Options: DENY\r\n\
Content-Security-Policy: {CSP}\r\n",
        response.status,
        reason(response.status),
        response.content_type,
        response.body.len(),
        if keep_alive { "keep-alive" } else { "close" },
    );
    for (name, value) in &response.headers {
        head.push_str(name);
        head.push_str(": ");
        head.push_str(value);
        head.push_str("\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).await?;
    if !head_only && response.status != 304 {
        stream.write_all(&response.body).await?;
    }
    stream.flush().await
}

async fn serve<S>(shared: Arc<Shared>, mut stream: S, peer: IpAddr, secure: bool, shutdown: watch::Receiver<bool>)
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let mut buf = Vec::with_capacity(4096);
    let mut first = true;
    let opened = Instant::now();
    let mut served = 0usize;
    loop {
        let Some(head) = read_head(&mut stream, &mut buf, first).await else { return };
        first = false;
        let Some(request) = parse_head(&head) else {
            let _ = write_response(&mut stream, &Response::text(400, "Bad request"), false, false).await;
            return;
        };
        if request.method != "GET" && request.method != "HEAD" {
            let _ = write_response(&mut stream, &Response::text(405, "Method not allowed"), false, false).await;
            return;
        }
        // A body would be read as the next request on this connection.
        if request.header("transfer-encoding").is_some() || request.header("content-length").is_some_and(|n| n != "0") {
            let _ = write_response(&mut stream, &Response::text(400, "Bad request"), false, false).await;
            return;
        }
        let Some(host) = request.header("host").filter(|host| local_host(host)) else {
            let _ = write_response(&mut stream, &Response::text(421, "Unknown host name"), false, false).await;
            return;
        };
        if request.path == "/ws" {
            if !secure {
                // Nothing typed may cross the network unencrypted.
                let response = Response::text(403, "Use the https:// address");
                let _ = write_response(&mut stream, &response, false, false).await;
                return;
            }
            match websocket_accept(&request, host) {
                Ok(accept) => {
                    let reply = format!(
                        "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {accept}\r\n\r\n"
                    );
                    if stream.write_all(reply.as_bytes()).await.is_err() || stream.flush().await.is_err() {
                        return;
                    }
                    let config = WebSocketConfig::default()
                        .max_message_size(Some(MAX_MESSAGE))
                        .max_frame_size(Some(MAX_MESSAGE));
                    let ws = WebSocketStream::from_raw_socket(stream, Role::Server, Some(config)).await;
                    session::run(shared, ws, peer, shutdown).await;
                }
                Err(response) => {
                    let _ = write_response(&mut stream, &response, false, false).await;
                }
            }
            return;
        }
        served += 1;
        // Keep-alive connections are recycled so idle sockets can't hold the
        // connection slots that phones need.
        let keep_alive = request.keep_alive()
            && served < MAX_REQUESTS_PER_CONNECTION
            && opened.elapsed() < MAX_KEEP_ALIVE
            && open_connections(&shared) < MAX_CONNECTIONS * 3 / 4;
        let response = if secure { route(&shared, &request).await } else { setup_route(&shared, &request, host) };
        if write_response(&mut stream, &response, request.method == "HEAD", keep_alive).await.is_err() || !keep_alive {
            return;
        }
    }
}

/// Private name suffixes that public DNS never answers for: Bonjour, home
/// networks (RFC 8375) and ICANN's private-use `.internal`.
const LOCAL_SUFFIXES: [&str; 3] = [".local", ".home.arpa", ".internal"];

/// Whether a `Host` header names this Mac the way a device on the network
/// would: an IP address, `localhost`, a single-label name from the local
/// network's DNS, or a name under [`LOCAL_SUFFIXES`]. Anything else is
/// a domain that could resolve to this Mac through DNS rebinding, which
/// would make another website same-origin with the server.
pub(crate) fn local_host(host: &str) -> bool {
    if let Some(rest) = host.strip_prefix('[') {
        return rest.split_once(']').is_some_and(|(ip, after)| {
            ip.parse::<Ipv6Addr>().is_ok()
                && (after.is_empty() || after.strip_prefix(':').is_some_and(|port| port.parse::<u16>().is_ok()))
        });
    }
    let name = host_name(host);
    if name.parse::<IpAddr>().is_ok() || name == "localhost" {
        return true;
    }
    let well_formed = name.split('.').all(|label| {
        !label.is_empty() && label.len() <= 63 && label.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    });
    if !well_formed {
        return false;
    }
    // Public DNS has no dotless names, so only the local network's resolver
    // can answer for one. Bare suffixes are not machine names.
    if !name.contains('.') {
        return !LOCAL_SUFFIXES.iter().any(|suffix| suffix[1..] == name);
    }
    LOCAL_SUFFIXES.iter().any(|suffix| name.ends_with(suffix) && name.len() > suffix.len())
}

/// The name in a `Host` header, lowercased, without its port or final dot.
pub(crate) fn host_name(host: &str) -> String {
    let name = host.rsplit_once(':').filter(|(_, port)| port.parse::<u16>().is_ok()).map_or(host, |(name, _)| name);
    name.strip_suffix('.').unwrap_or(name).to_ascii_lowercase()
}

/// Validate a WebSocket upgrade. Browsers always send `Origin`; requiring it
/// to be exactly this server's HTTPS address stops other web pages (and the
/// plain-HTTP setup page) from talking to the server. Only called for TLS
/// connections.
fn websocket_accept(request: &Request, host: &str) -> Result<String, Response> {
    if request.method != "GET" {
        return Err(Response::text(405, "Method not allowed"));
    }
    if !request.header_has_token("upgrade", "websocket") || !request.header_has_token("connection", "upgrade") {
        return Err(Response::text(426, "WebSocket upgrade required"));
    }
    if request.header("sec-websocket-version") != Some("13") {
        return Err(Response::text(400, "Unsupported WebSocket version").header("Sec-WebSocket-Version", "13"));
    }
    let Some(key) = request.header("sec-websocket-key") else {
        return Err(Response::text(400, "Missing WebSocket key"));
    };
    if let Some(origin) = request.header("origin")
        && !origin.eq_ignore_ascii_case(&format!("https://{host}"))
    {
        return Err(Response::text(403, "Cross-origin connections are not allowed"));
    }
    Ok(derive_accept_key(key.as_bytes()))
}

async fn route(shared: &Arc<Shared>, request: &Request) -> Response {
    match request.path.as_str() {
        "/api/info" => {
            let config = shared.config();
            let body = serde_json::json!({
                "name": config.computer_name,
                "protocol": crate::protocol::PROTOCOL_VERSION,
                "secure": true,
            });
            Response::new(200, "application/json", body.to_string().into_bytes()).header("Cache-Control", "no-store")
        }
        CERTIFICATE_PATH => certificate(shared),
        _ => static_file(&shared.config().web_root, request).await,
    }
}

fn certificate(shared: &Shared) -> Response {
    let der = shared.tls.read().unwrap_or_else(|p| p.into_inner()).as_ref().map(|id| id.ca_der.clone());
    match der {
        Some(der) => Response::new(200, "application/x-x509-ca-cert", der)
            .header("Content-Disposition", "attachment; filename=\"PalmLite.crt\"")
            .header("Cache-Control", "no-store"),
        None => Response::text(404, "HTTPS is not available"),
    }
}

fn escape_html(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_string(),
            '<' => "&lt;".to_string(),
            '>' => "&gt;".to_string(),
            '"' => "&quot;".to_string(),
            '\'' => "&#39;".to_string(),
            c => c.to_string(),
        })
        .collect()
}

/// Plain HTTP: the setup page and the certificate, and nothing else.
fn setup_route(shared: &Shared, request: &Request, host: &str) -> Response {
    match request.path.as_str() {
        "/" => {
            let fingerprint = shared
                .tls
                .read()
                .unwrap_or_else(|p| p.into_inner())
                .as_ref()
                .map(|id| id.ca_fingerprint.clone())
                .unwrap_or_default();
            Response::new(200, "text/html; charset=utf-8", setup_page(host, &fingerprint).into_bytes())
                .header("Cache-Control", "no-store")
        }
        CERTIFICATE_PATH => certificate(shared),
        _ => Response::text(404, "Not found. PalmLite only works over https://"),
    }
}

/// A static page with no scripts. `host` already passed [`local_host`], so it
/// holds only letters, digits, dots, dashes, colons and brackets; it is
/// escaped anyway.
fn setup_page(host: &str, fingerprint: &str) -> String {
    let secure = escape_html(&format!("https://{host}/"));
    let fingerprint = escape_html(fingerprint);
    format!(
        "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content=\"width=device-width,initial-scale=1\">\
<title>PalmLite setup</title>\
<body style=\"font:17px/1.5 -apple-system,system-ui,sans-serif;max-width:34rem;margin:0 auto;padding:1.5rem;color:#111;background:#fff\">\
<h1 style=\"font-size:1.5rem\">Set up PalmLite</h1>\
<p>PalmLite only accepts encrypted connections. Install this Mac's certificate once, then open the secure address.</p>\
<ol>\
<li><a href=\"{CERTIFICATE_PATH}\" style=\"font-weight:600\">Download the certificate</a></li>\
<li><b>iPhone/iPad:</b> Settings &rarr; General &rarr; VPN &amp; Device Management &rarr; install it. \
Then Settings &rarr; General &rarr; About &rarr; Certificate Trust Settings &rarr; turn on full trust.<br>\
<b>Android:</b> Settings &rarr; Security &rarr; Encryption &amp; credentials &rarr; Install a certificate &rarr; CA certificate.</li>\
<li>Check that the fingerprint shown during install matches the one in PalmLite on the Mac:<br>\
<code style=\"font-size:.75rem;word-break:break-all\">{fingerprint}</code></li>\
<li>Scan the pairing QR code on the Mac, or open <code>{secure}</code></li>\
</ol></body></html>"
    )
}

fn content_type(path: &Path) -> &'static str {
    match path.extension().and_then(|e| e.to_str()).unwrap_or_default() {
        "html" => "text/html; charset=utf-8",
        "js" | "mjs" => "text/javascript; charset=utf-8",
        "css" => "text/css; charset=utf-8",
        "json" => "application/json",
        "webmanifest" => "application/manifest+json",
        "svg" => "image/svg+xml",
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "ico" => "image/x-icon",
        "woff2" => "font/woff2",
        "txt" => "text/plain; charset=utf-8",
        _ => "application/octet-stream",
    }
}

/// Map a URL path to a file under `root`, refusing anything that could
/// escape it. `None` means "serve the app shell".
pub(crate) fn resolve_static(root: &Path, url_path: &str) -> Result<Option<PathBuf>, ()> {
    let mut path = root.to_path_buf();
    let mut last = "";
    for segment in url_path.split('/').filter(|s| !s.is_empty()) {
        if segment.starts_with('.') || segment.contains('\\') || segment.contains('\0') {
            return Err(());
        }
        path.push(segment);
        last = segment;
    }
    if last.is_empty() {
        return Ok(None);
    }
    Ok(Some(path))
}

const MISSING_CLIENT: &str = "<!doctype html><meta name=viewport content=\"width=device-width\"><title>PalmLite</title>\
<body style=\"font:16px system-ui;padding:2rem\"><h1>PalmLite</h1><p>The web client is missing from this build. \
Run <code>bun run build</code> in <code>web/</code>.</p>";

async fn static_file(root: &str, request: &Request) -> Response {
    let root = Path::new(root);
    let not_found = || Response::text(404, "Not found");
    let file = match resolve_static(root, &request.path) {
        Ok(file) => file,
        Err(()) => return not_found(),
    };
    let index = root.join("index.html");
    let (path, shell) = match file {
        Some(path) if tokio::fs::metadata(&path).await.map(|m| m.is_file()).unwrap_or(false) => (path, false),
        // Unknown extension-less paths are client-side routes.
        Some(path) if path.extension().is_none() => (index, true),
        Some(_) => return not_found(),
        None => (index, true),
    };
    let Ok(metadata) = tokio::fs::metadata(&path).await else {
        return if shell {
            Response::new(200, "text/html; charset=utf-8", MISSING_CLIENT.as_bytes().to_vec())
        } else {
            not_found()
        };
    };
    let modified =
        metadata.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos()).unwrap_or(0);
    let etag = format!("\"{:x}-{:x}\"", metadata.len(), modified);
    // The app shell can be served for a missing path under /assets/, and must
    // never be cached as if it were a hashed file.
    let hashed = !shell && request.path.starts_with("/assets/");
    let cache = if hashed { "public, max-age=31536000, immutable" } else { "no-cache" };
    if request.header("if-none-match") == Some(etag.as_str()) {
        return Response::new(304, content_type(&path), Vec::new()).header("ETag", etag).header("Cache-Control", cache);
    }
    match tokio::fs::read(&path).await {
        Ok(body) => {
            let mut response =
                Response::new(200, content_type(&path), body).header("ETag", etag).header("Cache-Control", cache);
            if path.file_name().is_some_and(|n| n == "sw.js") {
                response = response.header("Service-Worker-Allowed", "/");
            }
            response
        }
        Err(_) => not_found(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_request_heads() {
        let request = parse_head(
            b"GET /api/info?ignored=1 HTTP/1.1\r\nHost: Mac.local:8790\r\nConnection: Upgrade, keep-alive\r\n",
        )
        .unwrap();
        assert_eq!(request.path, "/api/info");
        assert_eq!(request.header("host"), Some("Mac.local:8790"));
        assert!(request.header_has_token("connection", "upgrade"));
        assert!(request.keep_alive());
        assert!(parse_head(b"GET / SPDY/3\r\n").is_none());
        assert!(parse_head(b"GET / HTTP/1.1 extra\r\n").is_none());
        assert!(parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nHost: evil.example\r\n").is_none());
        assert!(
            parse_head(b"GET / HTTP/1.1\r\nHost: mac.local\r\nContent-Length: 0\r\ncontent-length: 40\r\n").is_none()
        );
        assert_eq!(percent_decode("%41%2b"), Some("A+".into()));
        assert_eq!(percent_decode("%+1"), None, "a sign is not a hex digit");
        assert_eq!(percent_decode("%4"), None, "truncated escape");
        assert_eq!(percent_decode("%ff"), None, "not UTF-8");
    }

    /// The parser sees every byte a stranger on the network sends before
    /// authentication, so it must never panic, whatever arrives.
    #[test]
    fn the_request_parser_survives_arbitrary_bytes() {
        // xorshift64*: deterministic, no extra dependency.
        let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next = || {
            state ^= state >> 12;
            state ^= state << 25;
            state ^= state >> 27;
            state.wrapping_mul(0x2545_F491_4F6C_DD1D)
        };
        let alphabet = b"GET HEAD /ws?#%:\r\n\t\0\xff\xc3\xa9[]Host:Content-Length:Transfer-Encoding: 0123456789abcdef";
        for _ in 0..20_000 {
            let len = (next() % 300) as usize;
            let bytes: Vec<u8> = (0..len)
                .map(|_| {
                    let r = next();
                    if r % 4 == 0 { r as u8 } else { alphabet[(r >> 8) as usize % alphabet.len()] }
                })
                .collect();
            let _ = parse_head(&bytes);
            if let Ok(text) = std::str::from_utf8(&bytes) {
                let _ = percent_decode(text);
                let _ = local_host(text);
                let _ = host_name(text);
                let _ = resolve_static(Path::new("/srv/web"), text);
            }
        }
    }

    #[test]
    fn static_paths_cannot_escape_the_root() {
        let root = Path::new("/srv/web");
        assert_eq!(resolve_static(root, "/"), Ok(None));
        assert_eq!(resolve_static(root, "/assets/app.js"), Ok(Some(PathBuf::from("/srv/web/assets/app.js"))));
        assert_eq!(resolve_static(root, "/../etc/passwd"), Err(()));
        let decoded = parse_head(b"GET /assets/..%2F..%2Fsecret HTTP/1.1\r\n").unwrap();
        assert_eq!(resolve_static(root, &decoded.path), Err(()), "decoded traversal is rejected");
        assert_eq!(resolve_static(root, "/.git/config"), Err(()));
    }

    #[test]
    fn websocket_upgrades_require_same_origin() {
        let base = "GET /ws HTTP/1.1\r\nHost: mac.local:8790\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        let ok = parse_head(format!("{base}Origin: https://mac.local:8790\r\n").as_bytes()).unwrap();
        assert_eq!(websocket_accept(&ok, "mac.local:8790").unwrap(), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
        let evil = parse_head(format!("{base}Origin: https://evil.example\r\n").as_bytes()).unwrap();
        assert_eq!(websocket_accept(&evil, "mac.local:8790").unwrap_err().status, 403);
        let head = parse_head(base.replacen("GET", "HEAD", 1).as_bytes()).unwrap();
        assert_eq!(websocket_accept(&head, "mac.local:8790").unwrap_err().status, 405);
    }

    #[test]
    fn websocket_origins_must_be_the_https_page_itself() {
        let base = "GET /ws HTTP/1.1\r\nHost: mac.local:8790\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n";
        for bad in ["http://mac.local:8790", "foo://mac.local:8790", "mac.local:8790", "https://mac.local:8791"] {
            let request = parse_head(format!("{base}Origin: {bad}\r\n").as_bytes()).unwrap();
            assert_eq!(websocket_accept(&request, "mac.local:8790").unwrap_err().status, 403, "{bad}");
        }
        let ok = parse_head(format!("{base}Origin: HTTPS://Mac.local:8790\r\n").as_bytes()).unwrap();
        assert!(websocket_accept(&ok, "mac.local:8790").is_ok());
    }

    #[test]
    fn refused_connections_are_logged_at_most_once_a_minute() {
        let start = Instant::now();
        let mut log = RefusalLog::default();
        assert_eq!(log.note(start), Some(1), "the first one is logged");
        for i in 1..1000 {
            assert_eq!(log.note(start + Duration::from_millis(i * 10)), None);
        }
        assert_eq!(log.note(start + Duration::from_secs(61)), Some(1000), "then one line with the count");
        assert_eq!(log.note(start + Duration::from_secs(62)), None);
    }

    #[test]
    fn the_setup_page_escapes_what_it_shows() {
        let page = setup_page("<script>x</script>", "AB:CD");
        assert!(!page.contains("<script>"));
        assert!(page.contains("&lt;script&gt;"));
        assert!(!page.to_ascii_lowercase().contains("<script"), "the page has no scripts at all");
    }
}
