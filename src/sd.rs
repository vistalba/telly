//! Schedules Direct guide augmentation.
//!
//! Port of the parts of `github.com/tellytv/go.schedulesdirect` (commit 49735fc) and of
//! `MergeSchedulesDirectAndXMLTVProgramme` that telly 1.1.0.8 used: token login, program
//! information and program artwork for XMLTV programmes carrying a `dd_progid`.
//!
//! Deliberate fixes against the original (see docs/DECISIONS.md, ADR-9):
//! * a failed login or request logs an error and the guide is used unchanged
//!   (the original panicked at startup or dropped the whole source);
//! * programmes the service does not return, or with an invalid `dd_progid`, are kept
//!   (the original dropped them);
//! * titles, keywords and descriptions are merged without duplicates (the original
//!   appended the existing values a second time);
//! * ratings are emitted in a stable order (the original used Go map order);
//! * artwork URIs that are already absolute URLs are used as they are.

use std::collections::BTreeMap;
use std::time::Duration;

use serde_json::Value;
use sha1::{Digest, Sha1};

use crate::xmltv::{CommonElement, EpisodeNum, Icon, Programme, Rating};

pub const API_VERSION: &str = "20141201";
pub const DEFAULT_BASE_URL: &str = "https://json.schedulesdirect.org/";
const USER_AGENT: &str = "go.schedulesdirect (Go-http-client/1.1)";
/// Program IDs per `/programs` request (service limit).
pub const PROGRAM_CHUNK: usize = 5000;
/// Program IDs per `/metadata/programs` request (service limit).
pub const ARTWORK_CHUNK: usize = 500;

pub struct Client {
    base_url: String,
    token: String,
    http: reqwest::blocking::Client,
}

/// The fields of a `ProgramInfo` that the merge uses.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProgramInfo {
    pub program_id: String,
    pub titles: Vec<String>,
    pub keywords: Vec<String>,
    pub descriptions: Vec<String>,
    /// `(body, code)`
    pub content_ratings: Vec<(String, String)>,
    pub metadata: Vec<Metadata>,
    pub has_artwork: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Metadata {
    pub season: i64,
    pub episode: i64,
    pub total_seasons: i64,
    pub total_episodes: i64,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Artwork {
    pub uri: String,
    pub width: i64,
    pub height: i64,
}

impl Client {
    /// `NewClient`: logs in and keeps the token.
    pub fn new(base_url: &str, username: &str, password: &str) -> Result<Client, String> {
        crate::lineup::init_tls();
        let http = reqwest::blocking::Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| e.to_string())?;
        let mut c = Client {
            base_url: base_url.to_string(),
            token: String::new(),
            http,
        };
        let hash = hex(&Sha1::digest(password.as_bytes()));
        let body = serde_json::json!({ "username": username, "password": hash });
        let data = c
            .post("/token", &body, false)
            .map_err(|e| format!("error getting token from schedules direct: {e}"))?;
        c.token = data
            .get("token")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if c.token.is_empty() {
            return Err("error getting token from schedules direct: empty token".into());
        }
        Ok(c)
    }

    /// `GetProgramInfo` for at most [`PROGRAM_CHUNK`] IDs.
    pub fn program_info(&self, ids: &[String]) -> Result<Vec<ProgramInfo>, String> {
        let data = self.post("/programs", &serde_json::json!(ids), true)?;
        let arr = data
            .as_array()
            .ok_or("unexpected /programs response, expected an array")?;
        Ok(arr.iter().map(parse_program).collect())
    }

    /// `GetArtworkForProgramIDs` for at most [`ARTWORK_CHUNK`] IDs: program ID → artwork.
    /// The service keys artwork by the first 10 characters of the program ID.
    pub fn artwork(&self, ids: &[String]) -> Result<Vec<(String, Vec<Artwork>)>, String> {
        let short: Vec<String> = ids.iter().map(|i| i.chars().take(10).collect()).collect();
        let data = self.post("/metadata/programs", &serde_json::json!(short), true)?;
        let arr = data
            .as_array()
            .ok_or("unexpected /metadata/programs response, expected an array")?;
        let mut out = Vec::new();
        for entry in arr {
            let pid = str_field(entry, "programID");
            let Some(list) = entry.get("data").and_then(Value::as_array) else {
                continue; // per-program error object
            };
            if pid.is_empty() {
                continue;
            }
            let art = list
                .iter()
                .map(|a| Artwork {
                    uri: str_field(a, "uri"),
                    width: int_field(a, "width"),
                    height: int_field(a, "height"),
                })
                .collect();
            out.push((pid, art));
        }
        Ok(out)
    }

    /// `SendRequest` for a POST with a JSON body.
    fn post(&self, path: &str, body: &Value, needs_token: bool) -> Result<Value, String> {
        let url = format!("{}{API_VERSION}{path}", self.base_url);
        let mut req = self
            .http
            .post(&url)
            .header("Content-Type", "application/json")
            .body(body.to_string());
        if needs_token {
            req = req.header("token", &self.token);
        }
        let resp = req
            .send()
            .map_err(|e| format!("cannot reach server schedules direct service: {e}"))?;
        let status = resp.status().as_u16();
        let text = resp
            .text()
            .map_err(|e| format!("error when copying bytes of response to buffer: {e}"))?;
        let parsed: Option<Value> = serde_json::from_str(&text).ok();
        if let Some(v) = &parsed
            && let Some(code) = v.get("code").and_then(Value::as_i64)
            && code != 0
        {
            let mut msg = str_field(v, "message");
            if msg.is_empty() {
                msg = str_field(v, "response");
            }
            return Err(format!("{msg} ({code})"));
        }
        if status > 399 {
            return Err(format!(
                "status code was {status}, expected 2XX-3XX. received content: {text}"
            ));
        }
        parsed.ok_or_else(|| "invalid JSON in schedules direct response".to_string())
    }
}

fn hex(b: &[u8]) -> String {
    b.iter().map(|x| format!("{x:02x}")).collect()
}

fn str_field(v: &Value, k: &str) -> String {
    v.get(k)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// Number or numeric string (the service sends `"width": "240"`).
fn int_field(v: &Value, k: &str) -> i64 {
    match v.get(k) {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => s.parse().unwrap_or(0),
        _ => 0,
    }
}

fn parse_program(v: &Value) -> ProgramInfo {
    let mut p = ProgramInfo {
        program_id: str_field(v, "programID"),
        ..Default::default()
    };
    if let Some(titles) = v.get("titles").and_then(Value::as_array) {
        p.titles = titles.iter().map(|t| str_field(t, "title120")).collect();
    }
    if let Some(kw) = v.get("keyWords").and_then(Value::as_object) {
        for list in kw.values().filter_map(Value::as_array) {
            p.keywords
                .extend(list.iter().filter_map(Value::as_str).map(str::to_string));
        }
    }
    if let Some(d) = v.get("descriptions").and_then(Value::as_object) {
        for list in d.values().filter_map(Value::as_array) {
            p.descriptions.extend(
                list.iter()
                    .map(|x| str_field(x, "description"))
                    .filter(|s| !s.is_empty()),
            );
        }
    }
    if let Some(r) = v.get("contentRating").and_then(Value::as_array) {
        p.content_ratings = r
            .iter()
            .map(|x| (str_field(x, "body"), str_field(x, "code")))
            .collect();
    }
    if let Some(m) = v.get("metadata").and_then(Value::as_array) {
        for entry in m.iter().filter_map(Value::as_object) {
            for md in entry.values() {
                p.metadata.push(Metadata {
                    season: int_field(md, "season"),
                    episode: int_field(md, "episode"),
                    total_seasons: int_field(md, "totalSeasons"),
                    total_episodes: int_field(md, "totalEpisodes"),
                });
            }
        }
    }
    p.has_artwork = [
        "hasEpisodeArtwork",
        "hasImageArtwork",
        "hasMovieArtwork",
        "hasSeriesArtwork",
        "hasSportsArtwork",
    ]
    .iter()
    .any(|k| v.get(*k).and_then(Value::as_bool).unwrap_or(false));
    p
}

/// `getImageURL`
pub fn image_url(base_url: &str, uri: &str) -> String {
    if uri.starts_with("https://") || uri.starts_with("http://") {
        return uri.to_string();
    }
    format!("{base_url}{API_VERSION}/image/{uri}")
}

/// Appends the values of `new` that are not in `existing` yet.
fn merge_elements(existing: &mut Vec<CommonElement>, new: &[String]) {
    for v in new {
        if !v.is_empty() && !existing.iter().any(|e| &e.value == v) {
            existing.push(CommonElement {
                lang: String::new(),
                value: v.clone(),
            });
        }
    }
}

/// `MergeSchedulesDirectAndXMLTVProgramme`. `part` is `(part number, total parts)` from the
/// programme's `dd_progid`.
pub fn merge(
    programme: &mut Programme,
    info: &ProgramInfo,
    artwork: &[Artwork],
    base_url: &str,
    part: (i64, i64),
) {
    merge_elements(&mut programme.titles, &info.titles);
    merge_elements(&mut programme.keywords, &info.keywords);
    merge_elements(&mut programme.descriptions, &info.descriptions);

    let mut ratings: BTreeMap<String, String> = programme
        .ratings
        .iter()
        .map(|r| (r.system.clone(), r.value.clone()))
        .collect();
    for (body, code) in &info.content_ratings {
        ratings.insert(body.clone(), code.clone());
    }
    programme.ratings = ratings
        .into_iter()
        .map(|(system, value)| Rating {
            value,
            icons: Vec::new(),
            system,
        })
        .collect();

    for a in artwork {
        programme.icons.push(Icon {
            source: image_url(base_url, &a.uri),
            width: a.width,
            height: a.height,
        });
    }

    if programme
        .episode_nums
        .iter()
        .any(|e| e.system == "xmltv_ns")
    {
        return;
    }
    let (mut season, mut episode, mut total_seasons, mut total_episodes) = (0, 0, 0, 0);
    let mut filled = false;
    for m in &info.metadata {
        if m.season > 0 {
            season = m.season - 1; // Schedules Direct counts from 1, xmltv_ns from 0
            filled = true;
        }
        if m.episode > 0 {
            episode = m.episode - 1;
            filled = true;
        }
        if m.total_episodes > 0 {
            total_episodes = m.total_episodes;
            filled = true;
        }
        if m.total_seasons > 0 {
            total_seasons = m.total_seasons;
            filled = true;
        }
    }
    if !filled {
        return;
    }
    let with_total = |n: i64, total: i64| {
        if total > 0 {
            format!("{n}/{total}")
        } else {
            n.to_string()
        }
    };
    let part_str = if part.0 > 0 {
        with_total(part.0, part.1)
    } else {
        "0".into()
    };
    programme.episode_nums.push(EpisodeNum {
        system: "xmltv_ns".into(),
        value: format!(
            "{}.{}.{part_str}",
            with_total(season, total_seasons),
            with_total(episode, total_episodes)
        ),
    });
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// Requests seen by the mock: `(path, token, body)`.
    pub type Seen = Arc<Mutex<Vec<(String, String, String)>>>;

    /// Minimal HTTP server answering `path → (status, body)`; records the requests.
    pub fn mock(routes: Vec<(&'static str, u16, String)>) -> (String, Seen) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}/", l.local_addr().unwrap());
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen2 = seen.clone();
        std::thread::spawn(move || {
            for s in l.incoming() {
                let Ok(mut s) = s else { break };
                let mut r = BufReader::new(s.try_clone().unwrap());
                let mut line = String::new();
                r.read_line(&mut line).unwrap();
                let path = line.split_whitespace().nth(1).unwrap_or("").to_string();
                let (mut len, mut token) = (0usize, String::new());
                loop {
                    let mut h = String::new();
                    r.read_line(&mut h).unwrap();
                    if h.trim().is_empty() {
                        break;
                    }
                    let (k, v) = h.split_once(':').unwrap();
                    match k.to_ascii_lowercase().as_str() {
                        "content-length" => len = v.trim().parse().unwrap(),
                        "token" => token = v.trim().to_string(),
                        _ => {}
                    }
                }
                let mut body = vec![0; len];
                r.read_exact(&mut body).unwrap();
                seen2
                    .lock()
                    .unwrap()
                    .push((path.clone(), token, String::from_utf8(body).unwrap()));
                let (status, resp) = routes
                    .iter()
                    .find(|(p, _, _)| path.ends_with(p))
                    .map(|(_, s, b)| (*s, b.clone()))
                    .unwrap_or((404, "{}".into()));
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp}",
                    resp.len()
                );
            }
        });
        (base, seen)
    }

    #[test]
    fn login_sends_sha1_and_errors_are_reported() {
        let (base, seen) = mock(vec![("/token", 200, r#"{"code":0,"token":"tok"}"#.into())]);
        let c = Client::new(&base, "user", "secret").unwrap();
        assert_eq!(c.token, "tok");
        let s = seen.lock().unwrap();
        assert_eq!(s[0].0, "/20141201/token");
        // sha1("secret")
        assert!(s[0].2.contains("e5e9fa1ba31ecd1ae84f75caaa474f3a663f05f4"));
        let (base, _) = mock(vec![(
            "/token",
            400,
            r#"{"code":4003,"message":"Invalid username or password."}"#.into(),
        )]);
        assert_eq!(
            Client::new(&base, "u", "p").err().unwrap(),
            "error getting token from schedules direct: Invalid username or password. (4003)"
        );
    }

    #[test]
    fn merge_adds_without_duplicates() {
        let mut p = Programme {
            titles: vec![CommonElement {
                lang: "de".into(),
                value: "Tatort".into(),
            }],
            ratings: vec![Rating {
                value: "12".into(),
                icons: vec![],
                system: "FSK".into(),
            }],
            ..Default::default()
        };
        let info = ProgramInfo {
            titles: vec!["Tatort".into(), "Crime Scene".into()],
            descriptions: vec!["d".into(), "d".into()],
            content_ratings: vec![("Freiwillige Selbstkontrolle".into(), "12".into())],
            metadata: vec![Metadata {
                season: 3,
                episode: 5,
                total_seasons: 0,
                total_episodes: 10,
            }],
            ..Default::default()
        };
        let art = [Artwork {
            uri: "assets/p1.jpg".into(),
            width: 240,
            height: 360,
        }];
        merge(&mut p, &info, &art, DEFAULT_BASE_URL, (1, 2));
        let titles: Vec<_> = p.titles.iter().map(|t| t.value.as_str()).collect();
        assert_eq!(titles, ["Tatort", "Crime Scene"]);
        assert_eq!(p.titles[0].lang, "de");
        assert_eq!(p.descriptions.len(), 1);
        assert_eq!(p.ratings.len(), 2);
        assert_eq!(
            p.icons[0].source,
            "https://json.schedulesdirect.org/20141201/image/assets/p1.jpg"
        );
        assert_eq!(p.episode_nums[0].value, "2.4/10.1/2");
        // existing xmltv_ns is kept
        merge(&mut p, &info, &[], DEFAULT_BASE_URL, (0, 0));
        assert_eq!(p.episode_nums.len(), 1);
    }

    #[test]
    fn program_and_artwork_parsing() {
        let programs = r#"[{"programID":"EP012345670001","titles":[{"title120":"T"}],
            "keyWords":{"Mood":["dark"]},"descriptions":{"description100":[{"description":"D"}]},
            "contentRating":[{"body":"B","code":"C"}],
            "metadata":[{"Gracenote":{"season":1,"episode":2}}],"hasImageArtwork":true}]"#;
        let art = r#"[{"programID":"EP01234567","data":[{"uri":"https://x/y.jpg","width":"10","height":"20"}]},
            {"programID":"EP99999999","data":{"code":5000,"message":"no image"}}]"#;
        let (base, seen) = mock(vec![
            ("/token", 200, r#"{"code":0,"token":"tok"}"#.into()),
            ("/metadata/programs", 200, art.into()),
            ("/programs", 200, programs.into()),
        ]);
        let c = Client::new(&base, "u", "p").unwrap();
        let p = c.program_info(&["EP012345670001".into()]).unwrap();
        assert_eq!(p[0].titles, ["T"]);
        assert_eq!(p[0].keywords, ["dark"]);
        assert_eq!(p[0].descriptions, ["D"]);
        assert_eq!(p[0].metadata[0].episode, 2);
        assert!(p[0].has_artwork);
        let a = c.artwork(&["EP012345670001".into()]).unwrap();
        assert_eq!(a.len(), 1);
        assert_eq!(a[0].1[0].width, 10);
        let s = seen.lock().unwrap();
        assert_eq!(s[1].1, "tok");
        assert_eq!(s[2].2, r#"["EP01234567"]"#);
    }
}
