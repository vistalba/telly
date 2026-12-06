//! telly: IPTV proxy for Plex Live TV (HDHomeRun emulation). Rust port of
//! tellytv/telly 1.1.0.8 with the externally visible behaviour of the Go build.

#![forbid(unsafe_code)]

mod cli;
mod gofmt;
mod gohttp;
mod gotime;
mod gourl;
mod goxml;
mod lineup;
mod logrus;
mod m3u;
mod manage;
mod metrics;
mod panic;
mod sd;
mod ssdp;
mod viper;
mod web;
mod xmltv;

use std::net::IpAddr;
use std::sync::Arc;

use bytes::Bytes;

use crate::logrus::Level;
use crate::panic::GoPanic;
use crate::viper::{ReadError, Value, Viper};

/// Version information. The reference image was built without version
/// ldflags, so version, branch and revision are empty there as well.
const VERSION: &str = "";
const BRANCH: &str = "";
const REVISION: &str = "";
const RUSTC: &str = env!("TELLY_RUSTC_VERSION");

/// `DiscoveryData`.
pub struct Discovery {
    pub friendly_name: String,
    pub manufacturer: String,
    pub model_number: String,
    pub firmware_name: String,
    pub tuner_count: i64,
    pub firmware_version: String,
    pub device_id: String,
    pub device_auth: String,
    pub base_url: String,
    pub lineup_url: String,
}

fn version_print() -> String {
    format!(
        "telly, version {VERSION} (branch: {BRANCH}, revision: {REVISION})\n  build user:       \n  build date:       \n  go version:       {RUSTC}"
    )
}

/// Go `net.ResolveTCPAddr("tcp", s)`, returning the chosen IP (`None` for an empty host).
fn resolve_tcp_addr(s: &str) -> Result<Option<IpAddr>, String> {
    if s.is_empty() {
        return Ok(None);
    }
    let (host, port) = web::split_host_port(s)?;
    let known = [
        ("ftp", 21),
        ("ftps", 990),
        ("gopher", 70),
        ("http", 80),
        ("https", 443),
        ("imap2", 143),
        ("imap3", 220),
        ("imaps", 993),
        ("pop3", 110),
        ("pop3s", 995),
        ("smtp", 25),
        ("ssh", 22),
        ("telnet", 23),
    ];
    let port_ok = port.is_empty()
        || port.parse::<u32>().map(|p| p <= 65535).unwrap_or(false)
        || known.iter().any(|(n, _)| n.eq_ignore_ascii_case(&port));
    if !port_ok {
        if port.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("address {port}: invalid port"));
        }
        return Err(format!("address tcp/{port}: unknown port"));
    }
    if host.is_empty() {
        return Ok(None);
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        return Ok(Some(ip));
    }
    match std::net::ToSocketAddrs::to_socket_addrs(&(host.as_str(), 0)) {
        Ok(addrs) => {
            let mut v: Vec<IpAddr> = addrs.map(|a| a.ip()).collect();
            v.sort_by_key(|ip| !ip.is_ipv4());
            v.first()
                .copied()
                .map(Some)
                .ok_or_else(|| no_such_host(&host))
        }
        Err(_) => Err(no_such_host(&host)),
    }
}

fn no_such_host(host: &str) -> String {
    let ns = std::fs::read_to_string("/etc/resolv.conf")
        .ok()
        .and_then(|r| {
            r.lines()
                .filter_map(|l| l.trim().strip_prefix("nameserver"))
                .map(|v| v.trim().to_string())
                .find(|v| !v.is_empty())
        });
    match ns {
        Some(ns) if ns.contains(':') => format!("lookup {host} on [{ns}]:53: no such host"),
        Some(ns) => format!("lookup {host} on {ns}:53: no such host"),
        None => format!("lookup {host}: no such host"),
    }
}

/// Underscore style `TELLY_*` environment variables (`TELLY_IPTV_PLAYLIST`,
/// `TELLY_WEB_LISTEN_ADDRESS`, ...). Active by default in the Rust port so the
/// existing deployment variables work; `TELLY_ENV_COMPAT=false` restores the
/// reference behaviour (variables ignored).
fn env_compat_enabled() -> bool {
    !matches!(
        std::env::var("TELLY_ENV_COMPAT").as_deref(),
        Ok("false" | "0" | "no" | "off")
    )
}

/// Config keys telly reads (`viper.Get*` call sites), for the startup log line.
const ENV_KEYS: &[&str] = &[
    "discovery.device-auth",
    "discovery.device-firmware-name",
    "discovery.device-firmware-version",
    "discovery.device-friendly-name",
    "discovery.device-id",
    "discovery.device-manufacturer",
    "discovery.device-model-number",
    "discovery.device-uuid",
    "discovery.ssdp",
    "filter.regex",
    "filter.regex-inclusive",
    "iptv.ffmpeg",
    "iptv.playlist",
    "iptv.starting-channel",
    "iptv.streams",
    "iptv.xmltv-channels",
    "log.level",
    "log.requests",
    "misc.ignore-epg-icons",
    "web.base-address",
    "web.listen-address",
];

fn env_underscore(key: &str) -> String {
    format!("TELLY_{}", key.replace(['.', '-'], "_").to_uppercase())
}

fn apply_env_compat(v: &mut Viper) {
    if !env_compat_enabled() {
        return;
    }
    v.set_env_key_replacer();
    for (env, key) in [
        (
            "TELLY_DISCOVERY_FRIENDLYNAME",
            "discovery.device-friendly-name",
        ),
        ("TELLY_DISCOVERY_DEVICEID", "discovery.device-id"),
    ] {
        if let Ok(val) = std::env::var(env) {
            v.set(key, Value::Str(val));
        }
    }
    // Only variables that map to a config key; Kubernetes adds TELLY_SERVICE_HOST,
    // TELLY_PORT_* etc. for a Service named "telly", which telly never reads.
    let active: Vec<String> = std::env::vars()
        .map(|(k, _)| k)
        .filter(|k| {
            ENV_KEYS.iter().any(|key| env_underscore(key) == *k)
                || k == "TELLY_DISCOVERY_FRIENDLYNAME"
                || k == "TELLY_DISCOVERY_DEVICEID"
        })
        .collect();
    if !active.is_empty() {
        log_info!(
            "TELLY_* environment variables are active (disable with TELLY_ENV_COMPAT=false): {}",
            active.join(", ")
        );
    }
}

fn validate_config(v: &Viper) -> Result<(), GoPanic> {
    if v.is_set("filter.regexstr")
        && let Err(e) = regex::Regex::new(&v.get_string("filter.regex"))
    {
        return Err(GoPanic::logrus(
            "Error when compiling regex, is it valid?",
            &[("error", e.to_string())],
        ));
    }
    if !v.is_set("source") {
        log_warn!(
            "There is no source element in the configuration, the config file is likely missing."
        );
    }
    let listen = match resolve_tcp_addr(&v.get_string("web.listenaddress")) {
        Ok(ip) => ip,
        Err(e) => {
            return Err(GoPanic::logrus(
                "Error when parsing Listen address, please check the address and try again.",
                &[("error", e)],
            ));
        }
    };
    // A base address host name that does not resolve here (yet) is no reason to stop: the resolved
    // address is only used for the plausibility checks below, and Plex resolves the name itself.
    // Fixed in 2.0.1 (telly 1.1.0.8 stopped, ADR-9). Syntax errors (port) still stop.
    let base = match resolve_tcp_addr(&v.get_string("web.base-address")) {
        Ok(ip) => ip,
        Err(e) if e.starts_with("lookup ") => {
            log_warn!(
                "base address does not resolve here ({e}), starting anyway; Plex must be able to resolve it"
            );
            None
        }
        Err(e) => {
            return Err(GoPanic::logrus(
                "Error when parsing Base addresses, please check the address and try again.",
                &[("error", e)],
            ));
        }
    };
    if base.is_some_and(|ip| ip.is_unspecified()) {
        return Err(GoPanic::logrus(
            "base URL is set to 0.0.0.0, this will not work. please use the --web.baseaddress option and set it to the (local) ip address telly is running on.",
            &[],
        ));
    }
    if listen.is_some_and(|ip| ip.is_unspecified()) && base.is_some_and(|ip| ip.is_loopback()) {
        log_warn!(
            "You are listening on all interfaces but your base URL is localhost (meaning Plex will try and load localhost to access your streams) - is this intended?"
        );
    }
    Ok(())
}

fn gin_debug_print(enabled: bool, line: &str) {
    if enabled {
        use std::io::Write;
        let _ = std::io::stderr().write_all(format!("[GIN-debug] {line}\n").as_bytes());
    }
}

fn route_line(method: &str, path: &str, handler: &str, n: usize) -> String {
    format!("{method:<6} {path:<25} --> {handler} ({n} handlers)")
}

fn ok_or_crash<T>(r: Result<T, GoPanic>) -> T {
    match r {
        Ok(v) => v,
        Err(p) => p.crash(),
    }
}

fn main() {
    logrus::set_level(Level::Debug);
    let argv: Vec<String> = std::env::args().collect();
    let parsed = cli::parse(&argv);
    let version_flag = parsed.changed.contains_key("version");
    let config_file = parsed.changed.get("config.file").cloned();
    let mut v = Viper::new(parsed);
    if version_flag {
        println!("{}", version_print());
        std::process::exit(0);
    }
    if config_file.is_none() {
        v.automatic_env();
    }
    match v.read_in_config(config_file.as_deref()) {
        Ok(_) | Err(ReadError::NotFound) => {}
        Err(ReadError::Fatal(e)) => {
            GoPanic::logrus("fatal error while reading config file:", &[("error", e)]).crash();
        }
    }
    // With -c the reference reads no environment variables at all; keep that.
    if config_file.is_none() {
        apply_env_compat(&mut v);
    }
    let level = match Level::parse(&v.get_string("log.level")) {
        Ok(l) => l,
        Err(e) => GoPanic::logrus("error setting log level!", &[("error", e)]).crash(),
    };
    logrus::set_level(level);
    log_info!(
        "telly is preparing to go live (version={VERSION}, branch={BRANCH}, revision={REVISION})"
    );
    log_debug!("Build context (go={RUSTC}, user=, date=)");
    ok_or_crash(validate_config(&v));
    let device_id = v.get_string("discovery.device-id");
    v.set(
        "discovery.device-uuid",
        Value::Str(format!("{device_id}-AE2A-4E54-BBC9-33AF7D5D6A92")),
    );
    if level == Level::Debug {
        log_debug!("Loaded configuration {}", v.all_settings_json());
    }
    let lineup = Arc::new(ok_or_crash(lineup::Lineup::new(&v)));
    ok_or_crash(lineup.scan());
    serve(&v, lineup);
}

fn serve(v: &Viper, lineup: Arc<lineup::Lineup>) {
    let base = v.get_string("web.base-address");
    let d = Discovery {
        friendly_name: v.get_string("discovery.device-friendly-name"),
        manufacturer: v.get_string("discovery.device-manufacturer"),
        model_number: v.get_string("discovery.device-model-number"),
        firmware_name: v.get_string("discovery.device-firmware-name"),
        tuner_count: v.get_int("iptv.streams"),
        firmware_version: v.get_string("discovery.device-firmware-version"),
        device_id: v.get_string("discovery.device-id"),
        device_auth: v.get_string("discovery.device-auth"),
        base_url: format!("http://{base}"),
        lineup_url: format!("http://{base}/lineup.json"),
    };
    log_debug!("creating device xml");
    let device_xml = web::device_xml(&d);
    log_debug!("creating webserver routes");
    let gin_debug = v.get_string("log.level") == "debug";
    // telly 1.1.0.8 read the non-existent key "log.logrequests", so --log.requests,
    // TELLY_LOG_REQUESTS and [Log] Requests never had an effect.
    let log_requests = v.get_bool("log.requests") || v.get_bool("log.logrequests");
    let n = if log_requests { 5 } else { 4 };
    if gin_debug {
        use std::io::Write;
        let _ = std::io::stderr().write_all(
            b"[GIN-debug] [WARNING] Running in \"debug\" mode. Switch to \"release\" mode in production.\n - using env:\texport GIN_MODE=release\n - using code:\tgin.SetMode(gin.ReleaseMode)\n\n",
        );
    }
    let routes: [(&str, &str, &str); 11] = [
        (
            "GET",
            "/metrics",
            "github.com/tellytv/telly/internal/go-gin-prometheus.prometheusHandler.func1",
        ),
        ("GET", "/", "main.deviceXML.func1"),
        ("GET", "/discover.json", "main.discovery.func1"),
        ("GET", "/lineup_status.json", "main.serve.func1"),
        ("POST", "/lineup.post", "main.serve.func2"),
        ("GET", "/device.xml", "main.deviceXML.func1"),
        ("GET", "/lineup.json", "main.serveLineup.func1"),
        ("GET", "/lineup.xml", "main.serveLineup.func1"),
        ("GET", "/auto/:channelID", "main.stream.func1"),
        ("GET", "/epg.xml", "main.xmlTV.func2"),
        ("GET", "/debug.json", "main.serve.func3"),
    ];
    for (m, p, h) in routes {
        gin_debug_print(gin_debug, &route_line(m, p, h, n));
    }
    let epg = lineup.build_epg("telly ").ok().map(Bytes::from);
    if v.get_bool("discovery.ssdp")
        && let Err(e) = ssdp::setup(
            &base,
            &v.get_string("discovery.device-friendly-name"),
            &v.get_string("discovery.device-uuid"),
        )
    {
        logrus::with_error(Level::Error, "telly cannot advertise over ssdp", &e);
    }
    let static_handler = "github.com/gin-gonic/gin.(*RouterGroup).createStaticHandler.func1";
    gin_debug_print(
        gin_debug,
        &route_line("GET", "/manage/*filepath", static_handler, n),
    );
    gin_debug_print(
        gin_debug,
        &route_line("HEAD", "/manage/*filepath", static_handler, n),
    );
    log_info!("telly is live and on the air!");
    log_info!("Broadcasting from http://{base}/");
    log_info!("EPG URL: http://{base}/epg.xml");
    log_info!("Lineup JSON: http://{base}/lineup.json");
    let mut listen_addr = v.get_string("web.listen-address");
    gin_debug_print(
        gin_debug,
        &format!("Listening and serving HTTP on {listen_addr}"),
    );
    if listen_addr.is_empty() {
        listen_addr = ":http".into();
    }
    let mut listen_addr = listen_addr
        .replace(":http", ":80")
        .replace(":https", ":443");
    // TELLY_WEB_LISTEN_ADDRESS=<name>:<port> (e.g. telly:6077 in the deployment):
    // binding to whatever the name resolves to fails in Kubernetes (Service IP)
    // and hides loopback; listen on all interfaces on that port instead.
    if env_compat_enabled()
        && std::env::var("TELLY_WEB_LISTEN_ADDRESS").ok().as_deref()
            == Some(v.get_string("web.listen-address").as_str())
        && let Ok((host, port)) = web::split_host_port(&listen_addr)
        && !host.is_empty()
        && host.parse::<std::net::IpAddr>().is_err()
    {
        log_info!(
            "TELLY_WEB_LISTEN_ADDRESS={listen_addr}: host name is not used for binding, listening on all interfaces, port {port}"
        );
        listen_addr = format!(":{port}");
    }
    let listener = match web::listen(&listen_addr) {
        Ok(l) => l,
        Err(e) => GoPanic::logrus("Error starting up web server", &[("error", e)]).crash(),
    };
    let app = Arc::new(web::App {
        lineup,
        discovery_json: Bytes::from(web::discovery_json(&d)),
        device_xml: Bytes::from(device_xml),
        epg,
        log_requests,
        gin_debug,
        build_info: (BRANCH.into(), RUSTC.into(), REVISION.into(), VERSION.into()),
    });
    let rt = match tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
    {
        Ok(rt) => rt,
        Err(e) => {
            GoPanic::logrus("Error starting up web server", &[("error", e.to_string())]).crash()
        }
    };
    rt.block_on(async move {
        let server = web::run(app, listener);
        tokio::select! {
            r = server => {
                if let Err(e) = r {
                    GoPanic::logrus("Error starting up web server", &[("error", e.to_string())]).crash();
                }
            }
            _ = shutdown_signal() => {
                // Go's default SIGTERM/SIGINT handling terminates immediately.
                std::process::exit(2);
            }
        }
    });
}

async fn shutdown_signal() {
    use tokio::signal::unix::{SignalKind, signal};
    let mut term = match signal(SignalKind::terminate()) {
        Ok(s) => s,
        Err(_) => return std::future::pending().await,
    };
    tokio::select! {
        _ = term.recv() => {}
        _ = tokio::signal::ctrl_c() => {}
    }
}
