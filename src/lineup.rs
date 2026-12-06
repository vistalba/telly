//! Port of telly's `lineup.go` and `internal/providers` (Custom provider; every
//! provider name maps to it in telly 1.1.0.8 as well).

use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex, RwLock};

use regex::Regex;

use crate::gofmt::{go_atoi, go_quote, json_string};
use crate::m3u::{self, Track};
use crate::panic::GoPanic;
use crate::viper::{Value, Viper};
use crate::xmltv::{self, Channel, EpisodeNum, Icon, Programme};
use crate::{log_debug, log_error, log_info, log_warn};

/// `providers.Configuration`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SourceConfig {
    pub name: String,
    pub provider: String,
    pub username: String,
    pub password: String,
    pub m3u: String,
    pub epg: String,
    pub udpxy: String,
    pub video_on_demand: bool,
    pub filter: String,
    pub filter_key: String,
    pub filter_raw: bool,
    pub sort_key: String,
    pub sort_reverse: bool,
    pub favorites: Option<Vec<String>>,
    pub favorite_tag: String,
    pub include_only: Option<Vec<String>>,
    pub include_only_tag: String,
    pub cache_files: bool,
    pub name_key: String,
    pub logo_key: String,
    pub channel_number_key: String,
    pub epg_match_key: String,
}

fn opt_list_json(v: &Option<Vec<String>>, out: &mut String) {
    match v {
        None => out.push_str("null"),
        Some(l) => {
            out.push('[');
            for (i, s) in l.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                json_string(s, out);
            }
            out.push(']');
        }
    }
}

impl SourceConfig {
    /// encoding/json of `customProvider{BaseConfig}` (fields with `json:"-"` omitted).
    pub fn to_json(&self, out: &mut String) {
        out.push_str("{\"BaseConfig\":{");
        let s = |out: &mut String, k: &str, v: &str, first: bool| {
            if !first {
                out.push(',');
            }
            json_string(k, out);
            out.push(':');
            json_string(v, out);
        };
        let b = |out: &mut String, k: &str, v: bool| {
            out.push(',');
            json_string(k, out);
            out.push(':');
            out.push_str(if v { "true" } else { "false" });
        };
        s(out, "Provider", &self.provider, true);
        s(out, "username", &self.username, false);
        s(out, "password", &self.password, false);
        s(out, "udpxy", &self.udpxy, false);
        s(out, "Filter", &self.filter, false);
        s(out, "FilterKey", &self.filter_key, false);
        b(out, "FilterRaw", self.filter_raw);
        s(out, "SortKey", &self.sort_key, false);
        b(out, "SortReverse", self.sort_reverse);
        out.push_str(",\"Favorites\":");
        opt_list_json(&self.favorites, out);
        s(out, "FavoriteTag", &self.favorite_tag, false);
        out.push_str(",\"IncludeOnly\":");
        opt_list_json(&self.include_only, out);
        s(out, "IncludeOnlyTag", &self.include_only_tag, false);
        b(out, "CacheFiles", self.cache_files);
        s(out, "NameKey", &self.name_key, false);
        s(out, "LogoKey", &self.logo_key, false);
        s(out, "ChannelNumberKey", &self.channel_number_key, false);
        s(out, "EPGMatchKey", &self.epg_match_key, false);
        out.push_str("}}");
    }
}

fn go_type_name(v: &Value) -> &'static str {
    match v {
        Value::Str(_) => "string",
        Value::Int(_) => "int64",
        Value::Float(_) => "float64",
        Value::Bool(_) => "bool",
        Value::Datetime(_) => "time.Time",
        Value::Array(_) => "[]interface {}",
        Value::Table(_) => "map[string]interface {}",
    }
}

fn weak_string(name: &str, v: &Value) -> Result<String, String> {
    match v {
        Value::Str(s) => Ok(s.clone()),
        Value::Bool(b) => Ok(if *b { "1" } else { "0" }.into()),
        Value::Int(i) => Ok(i.to_string()),
        Value::Float(f) => Ok(crate::gofmt::go_format_float(*f)),
        other => Err(format!(
            "'{name}' expected type 'string', got unconvertible type '{}'",
            go_type_name(other)
        )),
    }
}

fn weak_bool(name: &str, v: &Value) -> Result<bool, String> {
    match v {
        Value::Bool(b) => Ok(*b),
        Value::Int(i) => Ok(*i != 0),
        Value::Float(f) => Ok(*f != 0.0),
        Value::Str(s) => match crate::gofmt::go_parse_bool(s) {
            Some(b) => Ok(b),
            None if s.is_empty() => Ok(false),
            None => Err(format!(
                "cannot parse '{name}' as bool: strconv.ParseBool: parsing {}: invalid syntax",
                go_quote(s)
            )),
        },
        other => Err(format!(
            "'{name}' expected type 'bool', got unconvertible type '{}'",
            go_type_name(other)
        )),
    }
}

fn weak_list(name: &str, v: &Value, errs: &mut Vec<String>) -> Vec<String> {
    let items: Vec<Value> = match v {
        Value::Str(s) if s.is_empty() => Vec::new(),
        Value::Str(s) => s.split(',').map(|p| Value::Str(p.to_string())).collect(),
        Value::Array(a) => a.clone(),
        Value::Table(t) if t.is_empty() => Vec::new(),
        other => vec![other.clone()],
    };
    let mut out = Vec::new();
    for (i, it) in items.iter().enumerate() {
        match weak_string(&format!("{name}[{i}]"), it) {
            Ok(s) => out.push(s),
            Err(e) => {
                errs.push(e);
                out.push(String::new());
            }
        }
    }
    out
}

/// `viper.UnmarshalKey("source", &[]providers.Configuration)` (mapstructure, weakly typed).
pub fn decode_sources(v: Option<Value>) -> Result<Vec<SourceConfig>, String> {
    let Some(v) = v else { return Ok(Vec::new()) };
    let items = match v {
        Value::Array(a) => a,
        Value::Table(t) if t.is_empty() => return Ok(Vec::new()),
        other => vec![other],
    };
    let mut errs = Vec::new();
    let mut out = Vec::new();
    for (i, it) in items.iter().enumerate() {
        let base = format!("[{i}]");
        let mut c = SourceConfig::default();
        let Value::Table(t) = it else {
            errs.push(format!("'{base}' expected a map, got '{}'", go_kind(it)));
            out.push(c);
            continue;
        };
        let get = |field: &str| -> Option<&Value> {
            t.iter()
                .find(|(k, _)| k == field)
                .or_else(|| t.iter().find(|(k, _)| k.eq_ignore_ascii_case(field)))
                .map(|(_, v)| v)
        };
        macro_rules! s {
            ($f:literal, $dst:expr) => {
                if let Some(v) = get($f) {
                    match weak_string(&format!("{base}.{}", $f), v) {
                        Ok(x) => $dst = x,
                        Err(e) => errs.push(e),
                    }
                }
            };
        }
        macro_rules! b {
            ($f:literal, $dst:expr) => {
                if let Some(v) = get($f) {
                    match weak_bool(&format!("{base}.{}", $f), v) {
                        Ok(x) => $dst = x,
                        Err(e) => errs.push(e),
                    }
                }
            };
        }
        s!("Name", c.name);
        s!("Provider", c.provider);
        s!("Username", c.username);
        s!("Password", c.password);
        s!("M3U", c.m3u);
        s!("EPG", c.epg);
        s!("Udpxy", c.udpxy);
        b!("VideoOnDemand", c.video_on_demand);
        s!("Filter", c.filter);
        s!("FilterKey", c.filter_key);
        b!("FilterRaw", c.filter_raw);
        s!("SortKey", c.sort_key);
        b!("SortReverse", c.sort_reverse);
        if let Some(v) = get("Favorites") {
            c.favorites = Some(weak_list(&format!("{base}.Favorites"), v, &mut errs));
        }
        s!("FavoriteTag", c.favorite_tag);
        if let Some(v) = get("IncludeOnly") {
            c.include_only = Some(weak_list(&format!("{base}.IncludeOnly"), v, &mut errs));
        }
        s!("IncludeOnlyTag", c.include_only_tag);
        b!("CacheFiles", c.cache_files);
        s!("NameKey", c.name_key);
        s!("LogoKey", c.logo_key);
        s!("ChannelNumberKey", c.channel_number_key);
        s!("EPGMatchKey", c.epg_match_key);
        out.push(c);
    }
    if errs.is_empty() {
        Ok(out)
    } else {
        let mut s = format!("{} error(s) decoding:\n", errs.len());
        for e in &errs {
            s.push_str(&format!("\n* {e}"));
        }
        Err(s)
    }
}

fn go_kind(v: &Value) -> &'static str {
    match v {
        Value::Str(_) => "string",
        Value::Int(_) => "int64",
        Value::Float(_) => "float64",
        Value::Bool(_) => "bool",
        Value::Datetime(_) => "struct",
        Value::Array(_) => "slice",
        Value::Table(_) => "map",
    }
}

/// `providers.ProviderChannel` (only the fields telly reads).
#[derive(Clone, Debug, Default)]
pub struct ProviderChannel {
    pub name: String,
    pub number: i64,
    pub logo: String,
    pub stream_url: String,
    pub hd: bool,
    pub favorite: bool,
    pub epg_match: String,
    pub epg_channel: Option<Channel>,
    pub epg_programmes: Vec<Programme>,
    pub track: Track,
}

/// `hdHomeRunLineupItem`.
#[derive(Clone, Debug)]
pub struct LineupItem {
    pub guide_name: String,
    pub guide_number: i64,
    pub favorite: bool,
    pub hd: bool,
    pub url: String,
    pub channel: ProviderChannel,
}

impl LineupItem {
    pub fn to_json(&self, out: &mut String) {
        out.push('{');
        let mut first = true;
        let mut key = |out: &mut String, k: &str| {
            if !first {
                out.push(',');
            }
            first = false;
            json_string(k, out);
            out.push(':');
        };
        if self.favorite {
            key(out, "Favorite");
            out.push('1');
        }
        if !self.guide_name.is_empty() {
            key(out, "GuideName");
            json_string(&self.guide_name, out);
        }
        if self.guide_number != 0 {
            key(out, "GuideNumber");
            out.push_str(&format!("\"{}\"", self.guide_number));
        }
        if self.hd {
            key(out, "HD");
            out.push('1');
        }
        if !self.url.is_empty() {
            key(out, "URL");
            json_string(&self.url, out);
        }
        out.push('}');
    }

    pub fn to_xml(&self, p: &mut crate::goxml::Printer) {
        p.start("Program", &[]);
        if self.favorite {
            p.leaf("Favorite", "1");
        }
        if !self.guide_name.is_empty() {
            p.leaf("GuideName", &self.guide_name);
        }
        if self.guide_number != 0 {
            p.leaf("GuideNumber", &self.guide_number.to_string());
        }
        if self.hd {
            p.leaf("HD", "1");
        }
        if !self.url.is_empty() {
            p.leaf("URL", &self.url);
        }
        p.end("Program");
    }
}

static SAFE_STRINGS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(username|password|token)=[\w=]+(&?)").expect("static regex")
});
static DD_PROGID: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)(EP|SH|MV|SP)(\d{7,8}).(\d+).?(?:(\d).(\d))?").expect("static regex")
});

/// `safeStringsRegex.ReplaceAllStringFunc(path, stringSafer)`.
pub fn redact(path: &str) -> String {
    SAFE_STRINGS
        .replace_all(path, |c: &regex::Captures<'_>| {
            let input = &c[0];
            let mut ret = input.to_string();
            if input.starts_with("username=") {
                ret = "username=REDACTED".into();
            } else if input.starts_with("password=") {
                ret = "password=REDACTED".into();
            } else if input.starts_with("token=") {
                ret = "token=bm90Zm9yeW91".into();
            }
            if input.ends_with('&') {
                format!("{ret}&")
            } else {
                ret
            }
        })
        .into_owned()
}

/// `extractDDProgID`: type, ID, episode ID, part number, total parts.
fn dd_prog_parts(prog_id: &str) -> Option<(String, i64, i64, i64, i64)> {
    let c = DD_PROGID.captures(prog_id)?;
    let num = |g: usize| c.get(g).map(|m| m.as_str().parse::<i64>().ok());
    Some((
        c[1].to_string(),
        num(2)??,
        num(3)??,
        num(4).unwrap_or(Some(0))?,
        num(5).unwrap_or(Some(0))?,
    ))
}

/// Schedules Direct augmentation of the programmes that carry a `dd_progid`
/// (`prepareEPG` with `augmentWithSD`). Programmes are kept when the service has
/// nothing for them or a request fails.
fn augment_with_sd(
    sd: &crate::sd::Client,
    base_url: &str,
    have_all: &mut [(String, Vec<Programme>)],
) {
    // TMS ID (14 characters) -> (channel index, programme, part numbers)
    let mut eligible: Vec<(String, usize, Programme, (i64, i64))> = Vec::new();
    for (ci, (_, programmes)) in have_all.iter_mut().enumerate() {
        let mut keep = Vec::with_capacity(programmes.len());
        for p in programmes.drain(..) {
            let prog_id = p
                .episode_nums
                .iter()
                .rev()
                .find(|e| e.system == "dd_progid")
                .map(|e| e.value.clone());
            match prog_id.as_deref().map(|id| (id, dd_prog_parts(id))) {
                Some((_, Some((t, id, ep, part, total)))) => {
                    let tms = format!("{t}{id:08}{ep:04}");
                    eligible.push((tms, ci, p, (part, total)));
                }
                Some((id, None)) => {
                    crate::logrus::with_error(
                        crate::logrus::Level::Error,
                        "error extracting dd_progid",
                        &format!("invalid dd_progid: {id}"),
                    );
                    keep.push(p);
                }
                None => keep.push(p),
            }
        }
        *programmes = keep;
    }
    if eligible.is_empty() {
        return;
    }
    let mut ids: Vec<String> = eligible.iter().map(|e| e.0.clone()).collect();
    ids.sort();
    ids.dedup();
    log_info!(
        "Requesting guide data for {} programs from Schedules Direct",
        ids.len()
    );
    let chunks: Vec<&[String]> = ids.chunks(crate::sd::PROGRAM_CHUNK).collect();
    log_info!(
        "Making {} requests to Schedules Direct for program information, this might take a while",
        chunks.len()
    );
    let mut infos: HashMap<String, crate::sd::ProgramInfo> = HashMap::new();
    let mut failed = false;
    for chunk in chunks {
        match sd.program_info(chunk) {
            Ok(list) => infos.extend(list.into_iter().map(|i| (i.program_id.clone(), i))),
            Err(e) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "Error when getting more program details from Schedules Direct",
                    &e,
                );
                failed = true;
                break;
            }
        }
    }
    let mut artwork: HashMap<String, Vec<crate::sd::Artwork>> = HashMap::new();
    if !failed {
        let mut art_ids: Vec<String> = infos
            .values()
            .filter(|i| i.has_artwork)
            .map(|i| i.program_id.chars().take(10).collect())
            .collect();
        art_ids.sort();
        art_ids.dedup();
        let chunks: Vec<&[String]> = art_ids.chunks(crate::sd::ARTWORK_CHUNK).collect();
        log_info!(
            "Making {} requests to Schedules Direct for artwork, this might take a while",
            chunks.len()
        );
        for chunk in chunks {
            match sd.artwork(chunk) {
                Ok(list) => {
                    for (pid, a) in list {
                        artwork.entry(pid).or_default().extend(a);
                    }
                }
                Err(e) => {
                    crate::logrus::with_error(
                        crate::logrus::Level::Error,
                        "Error when getting program artwork from Schedules Direct",
                        &e,
                    );
                    break;
                }
            }
        }
    }
    log_debug!("Got {} responses from SD", infos.len());
    for (tms, ci, mut p, part) in eligible {
        if let Some(info) = infos.get(&tms) {
            let short: String = tms.chars().take(10).collect();
            let art = artwork.get(&short).map(Vec::as_slice).unwrap_or(&[]);
            crate::sd::merge(&mut p, info, art, base_url, part);
        }
        have_all[ci].1.push(p);
    }
}

/// `extractDDProgID`: only the item type is used without Schedules Direct.
fn dd_prog_type(prog_id: &str) -> Result<String, String> {
    let c = DD_PROGID
        .captures(prog_id)
        .ok_or_else(|| format!("invalid dd_progid: {prog_id}"))?;
    let item_type = c[1].to_string();
    for g in [2, 3] {
        let s = &c[g];
        if go_atoi(s).is_none() {
            return Err(format!(
                "strconv.Atoi: parsing {}: value out of range",
                go_quote(s)
            ));
        }
    }
    for g in [4, 5] {
        if let Some(m) = c.get(g)
            && go_atoi(m.as_str()).is_none()
        {
            return Err(format!(
                "strconv.Atoi: parsing {}: invalid syntax",
                go_quote(m.as_str())
            ));
        }
    }
    Ok(item_type)
}

/// Go `fmt` `%+v` of a `map[string]string`.
fn go_map_fmt(m: &BTreeMap<String, String>) -> String {
    let parts: Vec<String> = m.iter().map(|(k, v)| format!("{k}:{v}")).collect();
    format!("map[{}]", parts.join(" "))
}

enum Fetch {
    Ok(Vec<u8>),
    Err(String),
    /// gzip stream that failed after the header (surfaces as a read error later).
    ReadErr(String),
}

/// Installs the rustls crypto provider (ring) once; reqwest is built without a default one.
pub fn init_tls() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        // ring keeps the build pure Rust; aws-lc-rs (post-quantum key exchange) needs a C toolchain.
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

fn http_get(url: &str) -> Result<(Vec<u8>, Option<String>), String> {
    init_tls();
    let client = reqwest::blocking::Client::builder()
        .user_agent("Go-http-client/1.1")
        .timeout(None)
        .build()
        .map_err(|e| format!("Get {}: {e}", go_quote(url)))?;
    let resp = client.get(url).send().map_err(|e| {
        let mut msg = e.to_string();
        let mut src = std::error::Error::source(&e);
        while let Some(s) = src {
            msg = format!("{msg}: {s}");
            src = s.source();
        }
        format!("Get {}: {msg}", go_quote(url))
    })?;
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .map(str::to_string);
    let mut body = Vec::new();
    let mut resp = resp;
    resp.read_to_end(&mut body).map_err(|e| e.to_string())?;
    Ok((body, ct))
}

/// `getFile` (disk or HTTP, transparent gunzip for `.gz` / `application/x-gzip`).
fn get_file(path: &str) -> Fetch {
    if path.to_lowercase().starts_with("http") {
        let (body, ct) = match http_get(path) {
            Ok(x) => x,
            Err(e) => return Fetch::Err(e),
        };
        if path.to_lowercase().ends_with(".gz") || ct.as_deref() == Some("application/x-gzip") {
            log_info!("File ({path}) is gzipp'ed, ungzipping now, this might take a while");
            if body.len() < 10 || body[0] != 0x1f || body[1] != 0x8b || body[2] != 8 {
                return Fetch::Err(if body.is_empty() {
                    "EOF".into()
                } else {
                    "gzip: invalid header".into()
                });
            }
            let mut out = Vec::new();
            return match flate2::read::MultiGzDecoder::new(&body[..]).read_to_end(&mut out) {
                Ok(_) => Fetch::Ok(out),
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                    Fetch::ReadErr("unexpected EOF".into())
                }
                Err(e) if e.to_string().contains("checksum") => {
                    Fetch::ReadErr("gzip: invalid checksum".into())
                }
                Err(_) => Fetch::ReadErr("flate: corrupt input before offset 0".into()),
            };
        }
        return Fetch::Ok(body);
    }
    match std::fs::read(path) {
        Ok(b) => Fetch::Ok(b),
        Err(e) => {
            // os.Open succeeds on directories; the read then fails.
            if e.raw_os_error() == Some(21) {
                return Fetch::ReadErr(format!("read {path}: is a directory"));
            }
            Fetch::Err(crate::gofmt::go_io_error("open", path, &e))
        }
    }
}

/// Values the lineup reads from viper.
#[derive(Clone, Debug, Default)]
pub struct LineupSettings {
    pub starting_channel: i64,
    pub xmltv_channel_numbers: bool,
    pub base_address: String,
    pub ignore_epg_icons: bool,
    pub schedules_direct: bool,
}

pub struct Lineup {
    pub sources: Vec<SourceConfig>,
    pub ffmpeg_enabled: bool,
    pub scanning: AtomicBool,
    pub channels: RwLock<BTreeMap<i64, Arc<LineupItem>>>,
    assigned: Mutex<i64>,
    settings: LineupSettings,
    /// Schedules Direct client (logged in), when configured.
    sd: Option<crate::sd::Client>,
}

type PrepResult = (
    Vec<Track>,
    HashMap<String, Channel>,
    HashMap<String, Vec<Programme>>,
);

/// Rust port: true if both refer to the same playlist (equal string, or the same
/// file after resolving symlinks and relative paths).
fn same_playlist(a: &str, b: &str) -> bool {
    let (a, b) = (a.trim(), b.trim());
    if a == b {
        return true;
    }
    match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
        (Ok(x), Ok(y)) => x == y,
        _ => false,
    }
}

impl Lineup {
    /// `newLineup`.
    pub fn new(v: &Viper) -> Result<Lineup, GoPanic> {
        let mut sources = match decode_sources(v.find("source")) {
            Ok(s) => s,
            Err(e) => {
                return Err(GoPanic::logrus(
                    "Unable to unmarshal source configuration to slice of providers.Configuration, check your configuration!",
                    &[("error", e)],
                ));
            }
        };
        let playlist = v.get_string("iptv.playlist");
        if !playlist.is_empty() && sources.iter().any(|s| same_playlist(&s.m3u, &playlist)) {
            // Rust port: same playlist already configured as [[Source]]; adding the
            // legacy provider would present every channel twice to Plex.
            log_info!(
                "iptv.playlist {playlist} is already configured as a source, not adding the legacy provider"
            );
        } else if !playlist.is_empty() {
            log_warn!(
                "Legacy --iptv.playlist argument or environment variable provided, using Custom provider with default configuration, this may fail! If so, you should use a configuration file for full flexibility."
            );
            let regex_str = if v.is_set("filter.regex") {
                v.get_string("filter.regex")
            } else {
                ".*".into()
            };
            sources.push(SourceConfig {
                name: "Legacy provider created using arguments/environment variables".into(),
                m3u: v.get_string("iptv.playlist"),
                provider: "custom".into(),
                filter: regex_str,
                filter_raw: true,
                ..Default::default()
            });
        }
        let ffmpeg = v.is_set("iptv.ffmpeg") && v.get_bool("iptv.ffmpeg");
        let settings = LineupSettings {
            starting_channel: v.get_int("iptv.starting-channel"),
            xmltv_channel_numbers: v.get_bool("iptv.xmltv-channels"),
            base_address: v.get_string("web.base-address"),
            ignore_epg_icons: v.get_bool("misc.ignore-epg-icons"),
            schedules_direct: v.is_set("schedulesdirect.username")
                && v.is_set("schedulesdirect.password"),
        };
        let sd = if settings.schedules_direct {
            match crate::sd::Client::new(
                crate::sd::DEFAULT_BASE_URL,
                &v.get_string("schedulesdirect.username"),
                &v.get_string("schedulesdirect.password"),
            ) {
                Ok(c) => Some(c),
                Err(e) => {
                    crate::logrus::with_error(
                        crate::logrus::Level::Error,
                        "error setting up schedules direct client, the XMLTV data is used as is",
                        &e,
                    );
                    None
                }
            }
        } else {
            None
        };
        Ok(Lineup {
            sd,
            sources,
            ffmpeg_enabled: ffmpeg,
            scanning: AtomicBool::new(false),
            channels: RwLock::new(BTreeMap::new()),
            assigned: Mutex::new(settings.starting_channel),
            settings,
        })
    }

    #[cfg(test)]
    pub fn for_test(sources: Vec<SourceConfig>, settings: LineupSettings) -> Lineup {
        Lineup {
            sd: None,
            sources,
            ffmpeg_enabled: false,
            scanning: AtomicBool::new(false),
            channels: RwLock::new(BTreeMap::new()),
            assigned: Mutex::new(settings.starting_channel),
            settings,
        }
    }

    pub fn debug_json(&self) -> String {
        let mut out = String::from("{\"Sources\":");
        if self.sources.is_empty() {
            out.push_str("null");
        } else {
            out.push('[');
            for (i, s) in self.sources.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                s.to_json(&mut out);
            }
            out.push(']');
        }
        out.push_str(&format!(
            ",\"Scanning\":{},\"FfmpegEnabled\":{}}}",
            self.scanning.load(Ordering::SeqCst),
            self.ffmpeg_enabled
        ));
        out
    }

    /// Channels sorted by guide number (`sort.Slice` on distinct keys).
    pub fn sorted_items(&self) -> Vec<Arc<LineupItem>> {
        let map = self.channels.read().unwrap_or_else(|e| e.into_inner());
        map.values().cloned().collect()
    }

    pub fn get(&self, number: i64) -> Option<Arc<LineupItem>> {
        self.channels
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .get(&number)
            .cloned()
    }

    /// `Scan`.
    pub fn scan(&self) -> Result<(), GoPanic> {
        let mut assigned = self.assigned.lock().unwrap_or_else(|e| e.into_inner());
        self.scanning.store(true, Ordering::SeqCst);
        let mut total = 0i64;
        for src in &self.sources {
            let (added, err) = self.process_provider(src, &mut assigned)?;
            if let Some(e) = err {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "error when processing provider",
                    &e,
                );
            }
            total += added;
        }
        if total > 420 {
            return Err(GoPanic::logrus(
                &format!(
                    "telly has loaded more than 420 channels ({total}) into the lineup. Plex does not deal well with more than this amount and will more than likely hang when trying to fetch channels. You must use regular expressions to filter out channels. You can also start another Telly instance."
                ),
                &[],
            ));
        }
        self.scanning.store(false, Ordering::SeqCst);
        Ok(())
    }

    fn process_provider(
        &self,
        src: &SourceConfig,
        assigned: &mut i64,
    ) -> Result<(i64, Option<String>), GoPanic> {
        let (mut tracks, channel_map, programme_map) = match self.prepare_provider(src)? {
            Ok(x) => x,
            Err(e) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "error when preparing provider",
                    &e,
                );
                return Ok((0, Some(e)));
            }
        };
        if !src.sort_key.is_empty() && tracks.len() > 1 {
            // Fixed in 2.0.0 (telly 1.1.0.8 stopped when the key existed, ADR-9): stable sort by
            // the tag value, ascending (SortReverse: descending); tracks without the tag count as "".
            let key = &src.sort_key;
            if tracks.iter().any(|t| t.tags.contains_key(key)) {
                let empty = String::new();
                tracks.sort_by(|a, b| {
                    let (x, y) = (
                        a.tags.get(key).unwrap_or(&empty),
                        b.tags.get(key).unwrap_or(&empty),
                    );
                    if src.sort_reverse { y.cmp(x) } else { x.cmp(y) }
                });
            } else {
                log_warn!(
                    "the provided sort key ({key}) doesn't exist in the M3U, the order is kept"
                );
            }
        }
        let mut added = 0i64;
        let mut ok_names = Vec::new();
        let mut failed_names = Vec::new();
        for track in tracks.drain(..) {
            if !self.filter_track(src, &track)? {
                failed_names.push(track.name.clone());
                continue;
            }
            ok_names.push(track.name.clone());
            let ch = match self.parse_track(src, track, &channel_map)? {
                Ok(c) => c,
                Err(e) => return Ok((added, Some(e))),
            };
            let ch = self.process_channel(ch, &programme_map, assigned);
            added += 1;
            let item = LineupItem {
                guide_name: ch.name.clone(),
                guide_number: ch.number,
                favorite: ch.favorite,
                hd: ch.hd,
                url: format!("http://{}/auto/v{}", self.settings.base_address, ch.number),
                channel: ch,
            };
            self.channels
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .insert(item.guide_number, Arc::new(item));
        }
        log_debug!(
            "These channels ({}) passed the filter and successfully parsed: {}",
            ok_names.len(),
            ok_names.join(", ")
        );
        log_debug!(
            "These channels ({}) did NOT pass the filter: {}",
            failed_names.len(),
            failed_names.join(", ")
        );
        log_info!("Loaded {added} channels into the lineup from {}", src.name);
        if added == 0 {
            log_info!(
                "Check your filter; {} channels were blocked by it",
                failed_names.len()
            );
        }
        Ok((added, None))
    }

    #[allow(clippy::type_complexity)]
    fn prepare_provider(&self, src: &SourceConfig) -> Result<Result<PrepResult, String>, GoPanic> {
        log_info!("Loading M3U from {}", redact(&src.m3u));
        let data = match get_file(&src.m3u) {
            Fetch::Ok(d) => Ok(d),
            Fetch::ReadErr(e) => Err((false, e)),
            Fetch::Err(e) => Err((true, e)),
        };
        let tracks = match data {
            Err((true, e)) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "unable to get m3u file",
                    &e,
                );
                return Ok(Err(e));
            }
            Err((false, e)) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "unable to parse m3u file",
                    &e,
                );
                return Ok(Err(e));
            }
            Ok(d) => match m3u::decode(&d) {
                Ok(t) => t,
                Err(m3u::DecodeError::Err(e)) => {
                    crate::logrus::with_error(
                        crate::logrus::Level::Error,
                        "unable to parse m3u file",
                        &e,
                    );
                    return Ok(Err(e));
                }
                Err(m3u::DecodeError::Panic(p)) => return Err(p),
            },
        };
        for t in &tracks {
            let Some(uri) = &t.uri else {
                return Err(GoPanic::nil_deref());
            };
            if (uri.scheme == "http" || uri.scheme == "udp") && !self.ffmpeg_enabled {
                log_error!(
                    "The playlist you tried to add has at least one entry using a protocol other than http or udp and you have ffmpeg disabled in your config. This will most likely not work. Offending URI is {}",
                    uri.to_go_string()
                );
            }
        }
        match self.prepare_epg(src) {
            Ok((c, p)) => Ok(Ok((tracks, c, p))),
            Err(e) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "error when parsing EPG",
                    &e,
                );
                Ok(Err(e))
            }
        }
    }

    #[allow(clippy::type_complexity)]
    fn prepare_epg(
        &self,
        src: &SourceConfig,
    ) -> Result<(HashMap<String, Channel>, HashMap<String, Vec<Programme>>), String> {
        let mut channel_map = HashMap::new();
        let mut programme_map: HashMap<String, Vec<Programme>> = HashMap::new();
        if src.epg.is_empty() {
            return Ok((channel_map, programme_map));
        }
        log_info!("Loading XMLTV from {}", redact(&src.epg));
        let data = match get_file(&src.epg) {
            Fetch::Ok(d) => d,
            Fetch::Err(e) => return Err(e),
            Fetch::ReadErr(e) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "Could not decode xmltv programme",
                    &e,
                );
                return Err(e);
            }
        };
        let tv = match xmltv::decode(&data) {
            Ok(tv) => tv,
            Err(e) => {
                crate::logrus::with_error(
                    crate::logrus::Level::Error,
                    "Could not decode xmltv programme",
                    &e,
                );
                return Err(e);
            }
        };
        let mut have_all: Vec<(String, Vec<Programme>)> = Vec::new();
        for ch in &tv.channels {
            channel_map.insert(ch.id.clone(), ch.clone());
            let progs: Vec<Programme> = tv
                .programmes
                .iter()
                .filter(|p| p.channel == ch.id)
                .cloned()
                .collect();
            if progs.is_empty() {
                continue;
            }
            match have_all.iter_mut().find(|(k, _)| *k == ch.id) {
                Some((_, v)) => v.extend(progs),
                None => have_all.push((ch.id.clone(), progs)),
            }
        }
        if let Some(sd) = &self.sd {
            augment_with_sd(sd, crate::sd::DEFAULT_BASE_URL, &mut have_all);
        }
        for (_, programmes) in have_all {
            for programme in programmes {
                let mut processed = programme.clone();
                let mut has_xmltv = false;
                let mut item_type = String::new();
                for ep in &processed.episode_nums {
                    if ep.system == "dd_progid" {
                        match dd_prog_type(&ep.value) {
                            Ok(t) => item_type = t,
                            Err(e) => {
                                crate::logrus::with_error(
                                    crate::logrus::Level::Error,
                                    "error extracting dd_progid",
                                    &e,
                                );
                                continue;
                            }
                        }
                    }
                    if ep.system == "xmltv_ns" {
                        has_xmltv = true;
                    }
                }
                if (item_type == "SH" || item_type == "EP")
                    && !has_xmltv
                    && let Some(d) = processed.date
                {
                    processed.episode_nums.push(EpisodeNum {
                        system: "original-air-date".into(),
                        value: d.format_air_date(),
                    });
                }
                programme_map
                    .entry(programme.channel.clone())
                    .or_default()
                    .push(processed);
            }
        }
        Ok((channel_map, programme_map))
    }

    fn filter_track(&self, src: &SourceConfig, track: &Track) -> Result<bool, GoPanic> {
        let include_only = src.include_only.as_deref().unwrap_or(&[]);
        if src.filter.is_empty() && include_only.is_empty() {
            return Ok(true);
        }
        if let Some(v) = track.tags.get(&src.include_only_tag)
            && !include_only.is_empty()
        {
            return Ok(include_only.contains(v));
        }
        let re = match Regex::new(&src.filter) {
            Ok(r) => r,
            Err(e) => {
                return Err(GoPanic::logrus(
                    "your regex is invalid",
                    &[("error", go_regex_error(&src.filter, &e))],
                ));
            }
        };
        if src.filter_raw {
            return Ok(re.is_match(&track.raw));
        }
        log_debug!("track.Tags {}", go_map_fmt(&track.tags));
        let empty = String::new();
        let value = track.tags.get(&src.filter_key).unwrap_or(&empty);
        log_debug!(
            "Checking if filter ({}) matches string {}",
            src.filter,
            value
        );
        Ok(re.is_match(value))
    }

    fn parse_track(
        &self,
        src: &SourceConfig,
        track: Track,
        channel_map: &HashMap<String, Channel>,
    ) -> Result<Result<ProviderChannel, String>, GoPanic> {
        let tag = |k: &str| track.tags.get(k).cloned().unwrap_or_default();
        let channel_val = if src.channel_number_key.is_empty() {
            tag("tvg-chno")
        } else {
            tag(&src.channel_number_key)
        };
        let num = go_atoi(&channel_val).unwrap_or(0);
        let name = if src.name_key.is_empty() {
            track.name.clone()
        } else {
            tag(&src.name_key)
        };
        let logo = if src.logo_key.is_empty() {
            tag("tvg-logo")
        } else {
            tag(&src.logo_key)
        };
        let Some(uri) = &track.uri else {
            return Err(GoPanic::nil_deref());
        };
        let mut ch = ProviderChannel {
            name,
            logo,
            number: num,
            stream_url: uri.to_go_string(),
            hd: track.name.to_lowercase().contains("hd"),
            ..Default::default()
        };
        if !src.udpxy.is_empty() {
            let parsed = match crate::gourl::Url::parse(&ch.stream_url) {
                Ok(u) => u,
                Err(e) => return Ok(Err(e)),
            };
            if go_ip_is_multicast(&parsed.hostname()) {
                let new = format!("http://{}/udp/{}/", src.udpxy, parsed.host);
                log_debug!(
                    "Multicast stream detected and udpxy is configured, track URL rewritten from {} to {}",
                    uri.to_go_string(),
                    new
                );
                ch.stream_url = new;
            }
        }
        let epg_val = if src.epg_match_key.is_empty() {
            tag("tvg-id")
        } else {
            tag(&src.epg_match_key)
        };
        if let Some(c) = channel_map.get(&epg_val) {
            ch.epg_match = epg_val;
            ch.epg_channel = Some(c.clone());
        }
        ch.track = track;
        Ok(Ok(ch))
    }

    fn process_channel(
        &self,
        mut ch: ProviderChannel,
        programme_map: &HashMap<String, Vec<Programme>>,
        assigned: &mut i64,
    ) -> ProviderChannel {
        if ch.epg_channel.is_some() {
            ch.epg_programmes = programme_map
                .get(&ch.epg_match)
                .cloned()
                .unwrap_or_default();
        }
        if !self.settings.xmltv_channel_numbers || ch.number == 0 {
            ch.number = *assigned;
            *assigned += 1;
        }
        let number = ch.number;
        let logo = ch.logo.clone();
        if let Some(epg) = ch.epg_channel.as_mut() {
            if epg.lcn == 0 {
                epg.lcn = number;
            }
            if !logo.is_empty() && !epg.icons.iter().any(|i| i.source == logo) {
                if self.settings.ignore_epg_icons {
                    epg.icons.clear();
                }
                epg.icons.push(Icon {
                    source: logo,
                    ..Default::default()
                });
            }
        }
        ch
    }

    /// `xmlTV`: the EPG document is computed once when the routes are set up.
    pub fn build_epg(&self, generator_name: &str) -> Result<Vec<u8>, xmltv::MissingStart> {
        let mut tv = xmltv::Tv::default();
        for item in self.sorted_items() {
            if let Some(c) = &item.channel.epg_channel {
                tv.channels.push(c.clone());
                tv.programmes
                    .extend(item.channel.epg_programmes.iter().cloned());
            }
        }
        tv.channels.sort_by_key(|c| c.lcn);
        let body = xmltv::marshal_indent(generator_name, "https://github.com/tellytv/telly", &tv)?;
        let mut out = Vec::with_capacity(body.len() + 80);
        out.extend_from_slice(
            b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE tv SYSTEM \"xmltv.dtd\">\n",
        );
        out.extend_from_slice(body.as_bytes());
        Ok(out)
    }
}

/// `net.ParseIP(h).IsMulticast()`.
fn go_ip_is_multicast(h: &str) -> bool {
    match h.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V4(v4)) => v4.is_multicast(),
        Ok(std::net::IpAddr::V6(v6)) => match v6.to_ipv4_mapped() {
            Some(v4) => v4.is_multicast(),
            None => v6.is_multicast(),
        },
        Err(_) => false,
    }
}

/// Go `regexp` error text approximation (`error parsing regexp: ...`).
fn go_regex_error(expr: &str, e: &regex::Error) -> String {
    let _ = e;
    format!(
        "error parsing regexp: invalid or unsupported Perl syntax: {}",
        go_quote(expr)
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redaction_matches_go() {
        assert_eq!(
            redact("http://h/get.php?username=me&password=secret&type=m3u&token=abc"),
            "http://h/get.php?username=REDACTED&password=REDACTED&type=m3u&token=bm90Zm9yeW91"
        );
    }

    #[test]
    fn mapstructure_weak_decoding() {
        let t = Value::Table(vec![
            ("name".into(), Value::Str("n".into())),
            ("filterraw".into(), Value::Str("1".into())),
            ("Favorites".into(), Value::Str("a,b".into())),
            ("IncludeOnly".into(), Value::Array(vec![])),
            ("udpxy".into(), Value::Int(5)),
        ]);
        let s = decode_sources(Some(Value::Array(vec![t.clone()]))).unwrap();
        assert_eq!(s[0].name, "n");
        assert!(s[0].filter_raw);
        assert_eq!(s[0].favorites, Some(vec!["a".into(), "b".into()]));
        assert_eq!(s[0].include_only, Some(vec![]));
        assert_eq!(s[0].udpxy, "5");
        assert_eq!(decode_sources(Some(t)).unwrap().len(), 1);
        assert!(decode_sources(Some(Value::Array(vec![Value::Str("x".into())]))).is_err());
        let mut j = String::new();
        s[0].to_json(&mut j);
        assert!(j.contains("\"Favorites\":[\"a\",\"b\"]") && j.contains("\"IncludeOnly\":[]"));
    }

    #[test]
    fn multicast_detection() {
        assert!(go_ip_is_multicast("239.1.2.3"));
        assert!(go_ip_is_multicast("::ffff:239.1.2.3"));
        assert!(!go_ip_is_multicast("10.0.0.1"));
        assert!(!go_ip_is_multicast("streamsrv"));
    }

    #[test]
    fn legacy_playlist_dedupe() {
        assert!(same_playlist("/media/list.m3u", " /media/list.m3u "));
        assert!(same_playlist("Cargo.toml", "./Cargo.toml"));
        assert!(!same_playlist("/media/a.m3u", "/media/b.m3u"));
        let mut v = Viper::new(crate::cli::Parsed::default());
        v.set("iptv.playlist", Value::Str("Cargo.toml".into()));
        v.set(
            "source",
            Value::Array(vec![Value::Table(vec![
                ("name".into(), Value::Str("cfg".into())),
                ("m3u".into(), Value::Str("./Cargo.toml".into())),
            ])]),
        );
        assert_eq!(Lineup::new(&v).unwrap().sources.len(), 1);
        v.set("iptv.playlist", Value::Str("/other.m3u".into()));
        assert_eq!(Lineup::new(&v).unwrap().sources.len(), 2);
    }

    #[test]
    fn playlist_over_http() {
        let m3u = "#EXTM3U\n#EXTINF:-1 tvg-id=\"a\",A\nhttp://example.invalid/a.ts\n";
        let (base, _) = crate::sd::tests::mock(vec![("/list.m3u", 200, m3u.into())]);
        match get_file(&format!("{base}list.m3u")) {
            Fetch::Ok(d) => assert_eq!(d, m3u.as_bytes()),
            _ => panic!("fetch failed"),
        }
    }

    #[test]
    fn schedules_direct_augmentation() {
        let (base, seen) = crate::sd::tests::mock(vec![
            ("/token", 200, r#"{"code":0,"token":"t"}"#.into()),
            (
                "/metadata/programs",
                200,
                r#"[{"programID":"EP01234567","data":[{"uri":"a.jpg","width":"1","height":"2"}]}]"#.into(),
            ),
            (
                "/programs",
                200,
                r#"[{"programID":"EP012345670002","titles":[{"title120":"SD title"}],"hasEpisodeArtwork":true,
                    "metadata":[{"Gracenote":{"season":2,"episode":3}}]}]"#
                    .into(),
            ),
        ]);
        let sd = crate::sd::Client::new(&base, "u", "p").unwrap();
        let prog = |id: &str, title: &str| Programme {
            channel: "c1".into(),
            titles: vec![crate::xmltv::CommonElement {
                lang: String::new(),
                value: title.into(),
            }],
            episode_nums: if id.is_empty() {
                vec![]
            } else {
                vec![crate::xmltv::EpisodeNum {
                    system: "dd_progid".into(),
                    value: id.into(),
                }]
            },
            ..Default::default()
        };
        let mut have_all = vec![(
            "c1".to_string(),
            vec![
                prog("", "plain"),
                prog("EP01234567.0002", "known"),
                prog("EP07654321.0001", "unknown to SD"),
                prog("XX1", "invalid id"),
            ],
        )];
        augment_with_sd(&sd, &base, &mut have_all);
        let titles: Vec<Vec<&str>> = have_all[0]
            .1
            .iter()
            .map(|p| p.titles.iter().map(|t| t.value.as_str()).collect())
            .collect();
        // without dd_progid first (unchanged order), then the SD candidates; none is lost
        assert_eq!(titles.len(), 4);
        assert_eq!(titles[0], ["plain"]);
        assert_eq!(titles[1], ["invalid id"]);
        assert_eq!(titles[2], ["known", "SD title"]);
        assert_eq!(titles[3], ["unknown to SD"]);
        let known = &have_all[0].1[2];
        assert_eq!(known.icons[0].source, format!("{base}20141201/image/a.jpg"));
        assert!(
            known
                .episode_nums
                .iter()
                .any(|e| e.system == "xmltv_ns" && e.value == "1.2.0")
        );
        let s = seen.lock().unwrap();
        assert_eq!(s[1].2, r#"["EP012345670002","EP076543210001"]"#);
    }

    #[test]
    fn scan_full_testdata() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/test/data/full");
        let src = SourceConfig {
            name: "testsource".into(),
            provider: "Custom".into(),
            m3u: format!("{dir}/list.m3u"),
            epg: format!("{dir}/epg.xml"),
            ..Default::default()
        };
        let l = Lineup::for_test(
            vec![src],
            LineupSettings {
                starting_channel: 10000,
                xmltv_channel_numbers: true,
                base_address: "192.0.2.10:6077".into(),
                ..Default::default()
            },
        );
        l.scan().unwrap();
        let nums: Vec<i64> = l.sorted_items().iter().map(|i| i.guide_number).collect();
        assert_eq!(nums, vec![7, 42, 10000, 10001, 10002, 10003, 10004, 10005]);
        assert!(l.build_epg("telly ").is_ok());
    }
}
