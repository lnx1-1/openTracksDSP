//! openTracksDSP 4x4 — open controller for the t.racks DSP 4x4 Mini (4-in/4-out loudspeaker DSP).
//! Desktop window, headless web server, REST API and MCP (HTTP and stdio) for AI agents.
#![recursion_limit = "256"]

mod api;
mod engine;
#[cfg(feature = "desktop")]
mod gui;
mod link;
mod library;
mod links;
mod rew;
mod settings;
mod model;
mod protocol;
mod response;
mod web;
mod wizard;

use std::io::{BufRead, Write};
use std::path::PathBuf;

const HELP: &str = "opentracksdsp — open controller for the t.racks DSP 4x4 Mini

USAGE: opentracksdsp [options]

  --headless              no window; serve the web interface and API only
  --bind ADDR             web server address (default 127.0.0.1:8080, headless 0.0.0.0:8080)
  --token TEXT            require this token for the API (header 'Authorization: Bearer TEXT' or ?token=TEXT);
                          the environment variable OPENTRACKSDSP_TOKEN does the same
                          (a token set later on the web page is used until this one is changed)
  --https                 serve the web page over HTTPS (self-signed certificate in the data folder)
  --redirect ADDR         with HTTPS: also listen here with plain HTTP and send browsers to the
                          HTTPS address, e.g. --bind 0.0.0.0:443 --https --redirect 0.0.0.0:80
  --no-web                desktop window without the web server
  --link KIND             usb (default), demo, off, serial:COM3, tcp:192.168.1.50:5000
  --id N                  device id 1..250 (default 1)
  --data DIR              where snapshots and the last state are kept
  --mcp-stdio             speak MCP on stdin/stdout (for AI agents that start programs)
  --screenshot FILE.png   open the window, draw ~120 frames, save a picture, exit
  --rew ADDR              REW's API address (default 127.0.0.1:4735)
  --view NAME             start on a view: out1..out4[/dyn|/channel|/rew], in1..in4[/channel], system, calibrate[/1..8], live
  --version               print the version and exit
";

pub struct Options {
    pub headless: bool,
    pub bind: Option<String>,
    pub token: Option<String>,
    pub https: bool,
    pub redirect: Option<String>,
    pub no_web: bool,
    pub link: String,
    pub id: u8,
    pub data: Option<PathBuf>,
    pub mcp_stdio: bool,
    pub screenshot: Option<PathBuf>,
    pub view: Option<String>,
    pub rew: Option<String>,
}

fn parse_args() -> Options {
    let mut o = Options { headless: false, bind: None, token: None, https: false, redirect: None, no_web: false, link: "usb".into(), id: 1, data: None, mcp_stdio: false, screenshot: None, view: None, rew: None };
    let mut it = std::env::args().skip(1);
    while let Some(a) = it.next() {
        match a.as_str() {
            "--headless" => o.headless = true,
            "--bind" => o.bind = it.next(),
            "--token" => o.token = it.next(),
            "--https" => o.https = true,
            "--redirect" => o.redirect = it.next(),
            "--no-web" => o.no_web = true,
            "--link" => o.link = it.next().unwrap_or_else(|| "usb".into()),
            "--id" => o.id = it.next().and_then(|v| v.parse().ok()).unwrap_or(1).clamp(1, 250),
            "--data" => o.data = it.next().map(PathBuf::from),
            "--mcp-stdio" => o.mcp_stdio = true,
            "--screenshot" => o.screenshot = it.next().map(PathBuf::from),
            "--view" => o.view = it.next(),
            "--rew" => o.rew = it.next(),
            "-V" | "--version" => {
                println!("opentracksdsp {}", env!("CARGO_PKG_VERSION"));
                std::process::exit(0);
            }
            "-h" | "--help" => {
                print!("{HELP}");
                std::process::exit(0);
            }
            other => {
                eprintln!("unknown option {other}\n\n{HELP}");
                std::process::exit(2);
            }
        }
    }
    // a service can pass the token without showing it in the process list (set but empty: none)
    o.token = o.token.or_else(|| std::env::var("OPENTRACKSDSP_TOKEN").ok()).map(|t| t.trim().to_string());
    o
}

fn default_data_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|d| {
            let new = d.join("opentracksdsp-data");
            // the folder's name before the rename: move it once, keep using it if that fails
            let old = d.join("opendsp-data");
            if !new.exists() && old.is_dir() && std::fs::rename(&old, &new).is_err() {
                return old;
            }
            new
        }))
        .unwrap_or_else(|| PathBuf::from("opentracksdsp-data"))
}

fn main() {
    let opt = parse_args();
    let data = opt.data.clone().unwrap_or_else(default_data_dir);
    let engine = engine::Engine::start(link::LinkConfig::parse(&opt.link), opt.id, data);
    let st = engine.settings();
    if let Some(a) = opt.rew.clone().or_else(|| (!st.rew.trim().is_empty()).then(|| st.rew.clone())) {
        engine.rew.set_addr(&a);
    }

    if opt.mcp_stdio {
        eprintln!("opentracksdsp: MCP on stdin/stdout");
        let stdin = std::io::stdin();
        let mut out = std::io::stdout();
        for line in stdin.lock().lines() {
            let Ok(line) = line else { break };
            if line.trim().is_empty() {
                continue;
            }
            let reply = match serde_json::from_str::<serde_json::Value>(&line) {
                Ok(msg) => api::mcp_handle(&engine, &msg),
                Err(e) => Some(serde_json::json!({"jsonrpc": "2.0", "id": null, "error": {"code": -32700, "message": e.to_string()}})),
            };
            if let Some(r) = reply {
                let _ = writeln!(out, "{r}");
                let _ = out.flush();
            }
        }
        engine.save_last();
        return;
    }

    let mut web_addr = None;
    if !opt.no_web || opt.headless {
        let bind = opt.bind.clone().unwrap_or_else(|| if opt.headless { format!("0.0.0.0:{}", st.port) } else { st.bind() });
        let mut st = st.clone();
        st.tls |= opt.https;
        let token = settings::start_token(opt.token.as_deref(), &st, &engine.data_dir);
        match web::WebConfig::from_settings(&st, &engine.data_dir, bind, token)
            .and_then(|c| web::start(engine.clone(), web::WebConfig { launch: opt.token.clone(), ..c }))
        {
            Ok(a) => {
                engine.log(format!("web interface and API on {}://{a}/  (MCP: POST /mcp)", web::scheme()));
                if let Some(r) = &opt.redirect {
                    let port = a.rsplit(':').next().and_then(|p| p.parse().ok()).unwrap_or(443);
                    let res = if st.tls { web::start_redirect(r, port) } else { Err("--redirect needs --https".into()) };
                    match res {
                        Ok(r) => engine.log(format!("http://{r}/ sends browsers to HTTPS")),
                        // the web interface itself runs, so this is no reason to stop
                        Err(e) => {
                            eprintln!("{e}");
                            engine.log(e);
                        }
                    }
                }
                web_addr = Some(a);
            }
            Err(e) if opt.headless => {
                // nothing to use without it: stop with a message, a service then tries again
                eprintln!("{e}");
                std::process::exit(1);
            }
            Err(e) => engine.log(e),
        }
    }

    if opt.headless {
        println!("opentracksdsp running headless. Open {}://{}/ in a browser.", web::scheme(), web_addr.unwrap_or_default());
        loop {
            // written only when something changed, so a short interval costs nothing
            std::thread::sleep(std::time::Duration::from_secs(5));
            engine.save_last();
        }
    }

    #[cfg(feature = "desktop")]
    {
        gui::run(engine.clone(), web_addr, opt.screenshot.clone(), opt.view.clone());
        engine.save_last();
    }
    #[cfg(not(feature = "desktop"))]
    {
        let _ = (web_addr, &opt.screenshot, &opt.view);
        eprintln!("This build has no desktop window (built without the 'desktop' feature). Run with --headless.");
        std::process::exit(2);
    }
}
