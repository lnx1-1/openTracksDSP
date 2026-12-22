//! Built-in web server: the web interface, a REST API and an MCP endpoint (POST /mcp).

use crate::api;
use crate::engine::Engine;
use crate::model::DspState;
use serde_json::{json, Value};
use std::io::Read;
use std::sync::{Arc, RwLock};
use tiny_http::{Header, Method, Response, Server};

const INDEX: &str = include_str!("../web/index.html");

#[derive(Default)]
pub struct WebConfig {
    pub bind: String,
    pub token: Option<String>,
    /// The token given at start (--token or the service's settings file), if any: a token set on
    /// the web page is then kept beside it instead of in settings.json (see settings::start_token).
    pub launch: Option<String>,
    /// HTTPS with this certificate and key (PEM)
    pub tls: Option<(Vec<u8>, Vec<u8>)>,
}

impl WebConfig {
    /// From the saved settings (the certificate is made when HTTPS is on and none fits yet).
    pub fn from_settings(st: &crate::settings::Settings, dir: &std::path::Path, bind: String, token: Option<String>) -> Result<WebConfig, String> {
        let tls = if st.tls { Some(crate::settings::tls_cert(dir)?) } else { None };
        Ok(WebConfig { bind, token, launch: None, tls })
    }
}

/// What the workers of one running server share.
struct Ctx {
    /// the address it listens on
    addr: String,
    /// the token it asks for; the web page can change it while the server runs
    token: RwLock<Option<String>>,
    launch: Option<String>,
}

static TLS_ON: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// "https" or "http", for the running server.
pub fn scheme() -> &'static str {
    if TLS_ON.load(std::sync::atomic::Ordering::Relaxed) {
        "https"
    } else {
        "http"
    }
}

/// The running server, so it can be stopped when the settings change.
static CURRENT: std::sync::Mutex<Option<Arc<Server>>> = std::sync::Mutex::new(None);

/// Worker threads per server: a calibration step may wait minutes for a REW measurement.
const WORKERS: usize = 8;

/// Stop the running server (if any) and start one with `cfg`.
#[cfg_attr(not(feature = "desktop"), allow(dead_code))]
pub fn restart(engine: Arc<Engine>, cfg: WebConfig) -> Result<String, String> {
    if let Some(old) = CURRENT.lock().unwrap().take() {
        // unblock() wakes one waiting worker each time: wake them all, so none keeps
        // answering with the old settings (or the old token)
        for _ in 0..WORKERS {
            old.unblock();
        }
        // wait for the workers to let go (one busy with a long request may take longer);
        // dropping the last handle closes the listening socket
        let t0 = std::time::Instant::now();
        while Arc::strong_count(&old) > 1 && t0.elapsed() < std::time::Duration::from_secs(3) {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        drop(old);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    start(engine, cfg)
}

pub fn start(engine: Arc<Engine>, cfg: WebConfig) -> Result<String, String> {
    let tls = cfg.tls.is_some();
    let server = match cfg.tls {
        Some((certificate, private_key)) => Server::https(&cfg.bind, tiny_http::SslConfig { certificate, private_key }),
        None => Server::http(&cfg.bind),
    }
    .map_err(|e| format!("web server could not start on {}: {e}", cfg.bind))?;
    TLS_ON.store(tls, std::sync::atomic::Ordering::Relaxed);
    let addr = server.server_addr().to_ip().map(|a| a.to_string()).unwrap_or(cfg.bind.clone());
    let server = Arc::new(server);
    *CURRENT.lock().unwrap() = Some(server.clone());
    let ctx = Arc::new(Ctx { addr: addr.clone(), token: RwLock::new(cfg.token), launch: cfg.launch });
    for n in 0..WORKERS {
        let s = server.clone();
        let e = engine.clone();
        let c = ctx.clone();
        std::thread::Builder::new()
            .name(format!("web-{n}"))
            .spawn(move || {
                for req in s.incoming_requests() {
                    handle(&e, &c, req);
                }
            })
            .ok();
    }
    Ok(addr)
}

/// A second, plain HTTP server that only sends browsers on to the HTTPS address (port 80 on the
/// Pi). Temporary redirects: browsers remember permanent ones even after HTTPS is turned off.
pub fn start_redirect(bind: &str, https_port: u16) -> Result<String, String> {
    let server = Arc::new(Server::http(bind).map_err(|e| format!("the redirect to HTTPS could not start on {bind}: {e}"))?);
    let addr = server.server_addr().to_ip().map(|a| a.to_string()).unwrap_or_else(|| bind.to_string());
    for n in 0..2 {
        let s = server.clone();
        std::thread::Builder::new()
            .name(format!("redirect-{n}"))
            .spawn(move || {
                for req in s.incoming_requests() {
                    let to = https_location(&header(&req, "Host").unwrap_or_default(), req.url(), https_port);
                    let _ = match to.and_then(|u| Header::from_bytes("Location", u).ok()) {
                        Some(h) => req.respond(Response::from_string("This controller uses HTTPS.\n").with_status_code(307).with_header(h)),
                        None => req.respond(Response::from_string("open this controller with https://\n").with_status_code(400)),
                    };
                }
            })
            .ok();
    }
    Ok(addr)
}

/// The https:// address for a request that came in over plain HTTP; None when the Host header
/// is missing or not a plain name or address.
fn https_location(host: &str, url: &str, port: u16) -> Option<String> {
    let h = host_only(host);
    let v6 = h.parse::<std::net::Ipv6Addr>().is_ok();
    let name = !h.is_empty() && h.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'));
    if !(v6 || name) || !url.starts_with('/') {
        return None;
    }
    let h = if v6 { format!("[{h}]") } else { h.to_string() };
    let p = if port == 443 { String::new() } else { format!(":{port}") };
    Some(format!("https://{h}{p}{url}"))
}

/// A token people can type and every client can send in a header.
fn check_new_token(t: &str) -> Result<(), String> {
    if t.len() < 8 {
        Err("use at least 8 characters".into())
    } else if t.len() > 128 {
        Err("use at most 128 characters".into())
    } else if !t.chars().all(|c| c.is_ascii_graphic()) {
        Err("use only letters without accents, digits and signs, and no spaces".into())
    } else {
        Ok(())
    }
}

/// Set a new token from the web page: stored first, then valid at once for every request.
fn change_token(e: &Engine, ctx: &Ctx, new: &str) -> Result<(), String> {
    check_new_token(new)?;
    let mut cur = ctx.token.write().unwrap();
    match &ctx.launch {
        Some(l) => crate::settings::store_web_token(&e.data_dir, l, new)?,
        None => e.set_token(new)?,
    }
    *cur = Some(new.to_string());
    drop(cur);
    e.log("the access token was changed on the web page");
    Ok(())
}

fn hdr(k: &str, v: &str) -> Header {
    Header::from_bytes(k.as_bytes(), v.as_bytes()).unwrap()
}

fn json_resp(code: u16, v: &Value) -> Response<std::io::Cursor<Vec<u8>>> {
    Response::from_string(serde_json::to_string(v).unwrap_or_default())
        .with_status_code(code)
        .with_header(hdr("Content-Type", "application/json"))
        .with_header(hdr("Cache-Control", "no-store"))
}

fn authorized(req: &tiny_http::Request, token: Option<&str>) -> bool {
    let Some(t) = token else { return true };
    let bearer = format!("Bearer {t}");
    req.headers().iter().any(|h| h.field.equiv("Authorization") && h.value.as_str() == bearer)
        || req.url().split('?').nth(1).is_some_and(|q| q.split('&').any(|kv| kv.strip_prefix("token=").is_some_and(|v| url_decode(v) == t)))
}

fn header(req: &tiny_http::Request, name: &'static str) -> Option<String> {
    req.headers().iter().find(|h| h.field.equiv(name)).map(|h| h.value.as_str().to_string())
}

/// The host part of a Host header ("192.168.1.5:8080", "[::1]:8080", "pi.local").
fn host_only(host: &str) -> &str {
    let h = host.trim();
    if let Some(rest) = h.strip_prefix('[') {
        return rest.split(']').next().unwrap_or("");
    }
    h.rsplit_once(':').map_or(h, |(a, p)| if p.chars().all(|c| c.is_ascii_digit()) { a } else { h })
}

/// An address or a name that can only mean a device on this network: an IP address,
/// localhost, a .local (mDNS) or .localhost name, or a plain name without dots.
fn local_host(host: &str) -> bool {
    let h = host_only(host).trim_end_matches('.').to_ascii_lowercase();
    !h.is_empty()
        && (h.parse::<std::net::IpAddr>().is_ok()
            || h == "localhost"
            || h.ends_with(".localhost")
            || h.ends_with(".local")
            || !h.contains('.'))
}

/// No Origin header (not a browser, or the same page) or an Origin naming this very host.
fn same_origin(origin: Option<&str>, host: &str) -> bool {
    match origin {
        None => true,
        Some(o) => o.split_once("://").is_some_and(|(_, rest)| rest.trim_end_matches('/').eq_ignore_ascii_case(host.trim())),
    }
}

/// %xx and + decoding for a query value.
fn url_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < b.len() => {
                match u8::from_str_radix(std::str::from_utf8(&b[i + 1..i + 3]).unwrap_or("zz"), 16) {
                    Ok(v) => {
                        out.push(v);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            c => out.push(c),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn set_pointer(state: &mut DspState, pointer: &str, value: Value) -> Result<(), String> {
    let mut v = serde_json::to_value(&*state).map_err(|e| e.to_string())?;
    let slot = v.pointer_mut(pointer).ok_or_else(|| format!("no such setting: {pointer}"))?;
    *slot = value;
    *state = serde_json::from_value(v).map_err(|e| format!("bad value: {e}"))?;
    Ok(())
}

fn handle(e: &Engine, ctx: &Ctx, mut req: tiny_http::Request) {
    let token = ctx.token.read().unwrap().clone();
    let token = token.as_deref();
    let url = req.url().to_string();
    let path = url.split('?').next().unwrap_or("").to_string();
    let query = url.split('?').nth(1).unwrap_or("").to_string();
    let method = req.method().clone();

    // No CORS headers: only this program's own page may use the API from a browser. Other
    // programs (scripts, AI agents) are not browsers and are not affected.
    if method == Method::Options {
        let _ = req.respond(Response::empty(204));
        return;
    }
    if path == "/" || path == "/index.html" {
        // no-cache: after an update the browser fetches the new page instead of showing the old one
        let r = Response::from_string(INDEX).with_header(hdr("Content-Type", "text/html; charset=utf-8")).with_header(hdr("Cache-Control", "no-cache"));
        let _ = req.respond(r);
        return;
    }
    // the icon (assets/, drawn by make_icons.py): browser tab and phone home screen
    let icon: Option<(&[u8], &str)> = match path.as_str() {
        "/favicon.ico" => Some((include_bytes!("../assets/icon.ico"), "image/x-icon")),
        "/icon.svg" => Some((include_bytes!("../assets/icon.svg"), "image/svg+xml")),
        "/icon-180.png" | "/apple-touch-icon.png" => Some((include_bytes!("../assets/icon-180.png"), "image/png")),
        _ => None,
    };
    if let Some((data, kind)) = icon {
        let r = Response::from_data(data.to_vec()).with_header(hdr("Content-Type", kind)).with_header(hdr("Cache-Control", "max-age=86400"));
        let _ = req.respond(r);
        return;
    }
    let host = header(&req, "Host").unwrap_or_default();
    // Another web site open in the same browser must not change the unit (cross-site requests)…
    if method != Method::Get && !same_origin(header(&req, "Origin").as_deref(), &host) {
        let _ = req.respond(json_resp(403, &json!({"error": "requests from another web site are refused"})));
        return;
    }
    // …nor reach it through a borrowed domain name that points at this address (DNS rebinding).
    // With a token that is harmless; without one, only addresses and local names are accepted.
    if token.is_none() && !local_host(&host) {
        let _ = req.respond(json_resp(403, &json!({"error": format!(
            "the name '{host}' is refused while no token is set (protection against DNS rebinding): open it by its IP address or a .local name, or set a token")})));
        return;
    }
    if !authorized(&req, token) {
        let _ = req.respond(json_resp(401, &json!({"error": "missing or wrong token"})));
        return;
    }
    let mut body = String::new();
    let _ = req.as_reader().take(4 << 20).read_to_string(&mut body);
    let args: Value = if body.trim().is_empty() { json!({}) } else { serde_json::from_str(&body).unwrap_or(json!({"_raw": body})) };

    let reply = match (&method, path.as_str()) {
        (Method::Post, "/mcp") => {
            let out = if let Some(arr) = args.as_array() {
                let v: Vec<Value> = arr.iter().filter_map(|m| api::mcp_handle(e, m)).collect();
                if v.is_empty() { None } else { Some(json!(v)) }
            } else {
                api::mcp_handle(e, &args)
            };
            match out {
                Some(v) => json_resp(200, &v),
                None => {
                    let _ = req.respond(Response::empty(202));
                    return;
                }
            }
        }
        (Method::Get, "/mcp") => json_resp(405, &json!({"error": "use POST for MCP messages"})),
        (Method::Get, "/api/all") => json_resp(200, &e.full_json()),
        (Method::Get, "/api/rev") => json_resp(200, &json!({"revision": e.revision()})),
        (Method::Get, "/api/status") => json_resp(200, &e.status_json()),
        (Method::Get, "/api/levels") => json_resp(200, &e.levels_json()),
        (Method::Get, "/api/state") => json_resp(200, &serde_json::to_value(e.snapshot()).unwrap_or_default()),
        (Method::Get, "/api/view") => json_resp(200, &api::state_view(e, None)),
        (Method::Get, "/api/tools") => json_resp(200, &api::tools()),
        (Method::Get, "/api/rew") => json_resp(200, &crate::rew::state_json(e)),
        (Method::Get, "/api/rew/curves") => json_resp(200, &crate::rew::curves_json(e)),
        (Method::Put, "/api/state") => match serde_json::from_value::<DspState>(args) {
            Ok(s) => json_resp(200, &json!({"ok": true, "commands_sent": e.replace(s)})),
            Err(err) => json_resp(400, &json!({"error": err.to_string()})),
        },
        (Method::Post, "/api/set") => {
            let ptr = args.get("pointer").and_then(|v| v.as_str()).unwrap_or("").to_string();
            let val = args.get("value").cloned().unwrap_or(Value::Null);
            let mut err = None;
            let n = e.update(|s| {
                if let Err(x) = set_pointer(s, &ptr, val) {
                    err = Some(x);
                }
            });
            match err {
                Some(x) => json_resp(400, &json!({"error": x})),
                None => json_resp(200, &json!({"ok": true, "commands_sent": n})),
            }
        }
        // several settings at once, applied together onto the current state: the web page sends
        // only what it changed, so changes made meanwhile elsewhere (desktop, a re-read) stay
        (Method::Post, "/api/patch") => {
            let items: Vec<(String, Value)> = args
                .get("set")
                .and_then(|v| v.as_array())
                .map(|a| a.iter().filter_map(|x| Some((x.get("pointer")?.as_str()?.to_string(), x.get("value")?.clone()))).collect())
                .unwrap_or_default();
            let mut err = None;
            let n = e.update(|s| {
                let Ok(mut v) = serde_json::to_value(&*s) else { return };
                for (ptr, val) in &items {
                    match v.pointer_mut(ptr) {
                        Some(slot) => *slot = val.clone(),
                        None => err = Some(format!("no such setting: {ptr}")),
                    }
                }
                match serde_json::from_value(v) {
                    Ok(n) => *s = n,
                    Err(x) => err = Some(format!("bad value: {x}")),
                }
            });
            match err {
                Some(x) => json_resp(400, &json!({"error": x})),
                None => json_resp(200, &json!({"ok": true, "commands_sent": n})),
            }
        }
        (Method::Get, "/api/net") => {
            // what is running, not what settings.json says: a service gets both from its start options
            let a = ctx.addr.parse::<std::net::SocketAddr>().ok();
            json_resp(200, &json!({
                "port": a.map(|a| a.port()),
                "network": a.is_some_and(|a| !a.ip().is_loopback()),
                "lan_ip": crate::settings::local_ip(),
                "token": token.is_some(),
                "windows": cfg!(windows),
            }))
        }
        (Method::Post, "/api/token") => match change_token(e, ctx, args.get("token").and_then(|v| v.as_str()).unwrap_or("").trim()) {
            Ok(()) => json_resp(200, &json!({"ok": true})),
            Err(x) => json_resp(400, &json!({"error": x})),
        },
        (Method::Post, p) if p.starts_with("/api/tool/") => {
            let name = &p["/api/tool/".len()..];
            match api::call(e, name, &args) {
                Ok(v) => json_resp(200, &v),
                Err(x) => json_resp(400, &json!({"error": x})),
            }
        }
        (Method::Get, p) if p.starts_with("/api/response/") => {
            let n: usize = p["/api/response/".len()..].parse().unwrap_or(0);
            let pts = query.split('&').find_map(|kv| kv.strip_prefix("points=")).and_then(|v| v.parse().ok()).unwrap_or(200);
            match e.response_json(n.wrapping_sub(1), pts) {
                Ok(v) => json_resp(200, &v),
                Err(x) => json_resp(400, &json!({"error": x})),
            }
        }
        _ => json_resp(404, &json!({"error": "not found", "see": "/api/tools"})),
    };
    let _ = req.respond(reply);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_and_host_checks() {
        assert!(same_origin(None, "192.168.1.5:8080"));
        assert!(same_origin(Some("http://192.168.1.5:8080"), "192.168.1.5:8080"));
        assert!(same_origin(Some("https://opentracksdsp.local:8080"), "opentracksdsp.local:8080"));
        assert!(!same_origin(Some("https://evil.example"), "192.168.1.5:8080"));
        assert!(!same_origin(Some("null"), "192.168.1.5:8080"));
        assert!(!same_origin(Some("http://192.168.1.5:8081"), "192.168.1.5:8080"));
        for ok in ["127.0.0.1:8080", "[::1]:8080", "192.168.1.5", "localhost:8080", "opentracksdsp.local:8080", "opentracksdsp", "pi.localhost"] {
            assert!(local_host(ok), "{ok}");
        }
        for bad in ["evil.example:8080", "rebind.attacker.com", ""] {
            assert!(!local_host(bad), "{bad}");
        }
    }

    #[test]
    fn redirect_addresses() {
        assert_eq!(https_location("opentracksdsp.local", "/?token=a%20b", 443).as_deref(), Some("https://opentracksdsp.local/?token=a%20b"));
        assert_eq!(https_location("192.168.1.5:80", "/", 8443).as_deref(), Some("https://192.168.1.5:8443/"));
        assert_eq!(https_location("[fe80::1]:80", "/x", 443).as_deref(), Some("https://[fe80::1]/x"));
        for (h, u) in [("", "/"), ("a/b", "/"), ("a b", "/"), ("user@evil.example", "/"), ("pi.local", "http://evil.example/")] {
            assert_eq!(https_location(h, u, 443), None, "{h} {u}");
        }
    }

    /// POST with a token; the status code and the body.
    fn post(addr: &str, path: &str, token: &str, body: &str) -> (u16, String) {
        use std::io::Write;
        let mut c = std::net::TcpStream::connect(addr).unwrap();
        c.set_read_timeout(Some(std::time::Duration::from_secs(2))).unwrap();
        write!(c, "POST {path} HTTP/1.1\r\nHost: x\r\nAuthorization: Bearer {token}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        let mut b = String::new();
        let _ = c.read_to_string(&mut b);
        (b.split_whitespace().nth(1).unwrap().parse().unwrap(), b)
    }

    #[test]
    fn token_changes_while_running_and_survives_a_restart() {
        use crate::settings::start_token;
        let dir = std::env::temp_dir().join(format!("opentracksdsp-token-test-{}", std::process::id()));
        let e = Engine::start(crate::link::LinkConfig::Off, 1, dir.clone());
        let a = "127.0.0.1:18433";
        let launch = Some("from-the-file".to_string());
        // not through start(): the other test restarts the one running server
        let server = Arc::new(Server::http(a).unwrap());
        let ctx = Arc::new(Ctx { addr: a.into(), token: RwLock::new(launch.clone()), launch: launch.clone() });
        {
            let (s, e, c) = (server.clone(), e.clone(), ctx.clone());
            std::thread::spawn(move || s.incoming_requests().for_each(|r| handle(&e, &c, r)));
        }
        let new = r#"{"token":"my-new-token"}"#;
        assert_eq!(post(a, "/api/token", "wrong", new).0, 401);
        for bad in [r#"{"token":"short"}"#, r#"{"token":"has a space"}"#, r#"{"token":"müsliriegel"}"#, "{}"] {
            assert_eq!(post(a, "/api/token", "from-the-file", bad).0, 400, "{bad}");
        }
        assert_eq!(get(a, "/api/rev?token=from-the-file"), Some(200));
        assert_eq!(post(a, "/api/token", "from-the-file", new).0, 200);
        assert_eq!(get(a, "/api/rev?token=from-the-file"), Some(401));
        assert_eq!(get(a, "/api/rev?token=my-new-token"), Some(200));
        // the next start with the same file keeps it; an edited file wins, for good
        let st = e.settings();
        assert_eq!(start_token(launch.as_deref(), &st, &dir).as_deref(), Some("my-new-token"));
        assert_eq!(start_token(Some("edited-later"), &st, &dir).as_deref(), Some("edited-later"));
        assert_eq!(start_token(launch.as_deref(), &st, &dir).as_deref(), Some("from-the-file"));
        // an empty token in the file means none
        assert_eq!(start_token(Some(""), &st, &dir), None);
        // without a start token (desktop) it goes into the program's settings
        let desk = Ctx { addr: a.into(), token: RwLock::new(None), launch: None };
        change_token(&e, &desk, "desktop-token").unwrap();
        assert_eq!(e.settings().token, "desktop-token");
        assert_eq!(start_token(None, &e.settings(), &dir).as_deref(), Some("desktop-token"));
        server.unblock();
        let _ = std::fs::remove_dir_all(dir);
    }

    fn get(addr: &str, path: &str) -> Option<u16> {
        use std::io::Write;
        let mut c = std::net::TcpStream::connect(addr).ok()?;
        c.set_read_timeout(Some(std::time::Duration::from_secs(2))).ok()?;
        write!(c, "GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").ok()?;
        let mut b = String::new();
        let _ = c.read_to_string(&mut b);
        b.split_whitespace().nth(1)?.parse().ok()
    }

    #[test]
    fn restart_moves_port_and_applies_token() {
        let dir = std::env::temp_dir().join(format!("opentracksdsp-web-test-{}", std::process::id()));
        let e = Engine::start(crate::link::LinkConfig::Off, 1, dir.clone());
        let a = "127.0.0.1:18431";
        let b = "127.0.0.1:18432";
        start(e.clone(), WebConfig { bind: a.into(), token: None, tls: None, ..Default::default() }).unwrap();
        assert_eq!(get(a, "/api/rev"), Some(200));
        // another port: the old one is closed
        restart(e.clone(), WebConfig { bind: b.into(), token: None, tls: None, ..Default::default() }).unwrap();
        assert_eq!(get(b, "/api/rev"), Some(200));
        assert_eq!(get(a, "/api/rev"), None);
        // same port again, now with a token: no old worker may answer without it
        restart(e.clone(), WebConfig { bind: b.into(), token: Some("t0k".into()), tls: None, ..Default::default() }).unwrap();
        for _ in 0..12 {
            assert_eq!(get(b, "/api/rev"), Some(401));
        }
        assert_eq!(get(b, "/api/rev?token=t0k"), Some(200));
        // a token with characters a browser encodes in the address
        restart(e.clone(), WebConfig { bind: b.into(), token: Some("a b&c".into()), tls: None, ..Default::default() }).unwrap();
        assert_eq!(get(b, "/api/rev?token=a%20b%26c"), Some(200));
        assert_eq!(get(b, "/api/rev?token=a+b%26c"), Some(200));
        assert_eq!(get(b, "/api/rev?token=a"), Some(401));
        // HTTPS with a fresh self-signed certificate starts, and the TLS handshake begins
        let (c, k) = crate::settings::tls_cert(&dir).unwrap();
        restart(e.clone(), WebConfig { bind: b.into(), token: None, tls: Some((c, k)), ..Default::default() }).unwrap();
        assert_eq!(scheme(), "https");
        {
            use std::io::{Read, Write};
            let mut t = std::net::TcpStream::connect(b).unwrap();
            t.set_read_timeout(Some(std::time::Duration::from_secs(3))).unwrap();
            // a plain HTTP request is not answered as HTTP
            t.write_all(b"GET /api/rev HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
            let mut buf = [0u8; 16];
            let n = t.read(&mut buf).unwrap_or(0);
            assert!(!buf[..n].starts_with(b"HTTP/1.1 200"));
        }
        restart(e.clone(), WebConfig { bind: b.into(), token: None, tls: None, ..Default::default() }).unwrap();
        assert_eq!(scheme(), "http");
        let _ = std::fs::remove_dir_all(dir);
    }
}
