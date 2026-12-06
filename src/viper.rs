//! Configuration lookup equivalent to spf13/viper v1.1.0 as configured by telly:
//! override > changed flag > `TELLY_<KEY>` environment (AutomaticEnv, no key
//! replacer) > config file > flag default. Keys are case-insensitive.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use crate::cli::{self, Kind, Parsed};
use crate::gofmt::{go_format_float, go_parse_bool, go_parse_int_base0};

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Str(String),
    Int(i64),
    Float(f64),
    Bool(bool),
    Datetime(String),
    Array(Vec<Value>),
    /// Keys as written in the file (viper lowercases nested map keys itself).
    Table(Vec<(String, Value)>),
}

impl Value {
    /// spf13/cast `ToString`.
    pub fn to_go_string(&self) -> String {
        match self {
            Value::Str(s) => s.clone(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => go_format_float(*f),
            Value::Bool(b) => b.to_string(),
            _ => String::new(),
        }
    }

    /// spf13/cast `ToInt`.
    pub fn to_go_int(&self) -> i64 {
        match self {
            Value::Int(i) => *i,
            Value::Float(f) => *f as i64,
            Value::Bool(b) => i64::from(*b),
            Value::Str(s) => go_parse_int_base0(s).unwrap_or(0),
            _ => 0,
        }
    }

    /// spf13/cast `ToBool`.
    pub fn to_go_bool(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0,
            Value::Str(s) => go_parse_bool(s).unwrap_or(false),
            _ => false,
        }
    }
}

pub struct Viper {
    overrides: BTreeMap<String, Value>,
    flags: Parsed,
    automatic_env: bool,
    env_replacer: bool,
    config: Vec<(String, Value)>,
}

fn lower_table(t: Vec<(String, Value)>) -> Vec<(String, Value)> {
    t.into_iter()
        .map(|(k, v)| {
            let v = match v {
                Value::Table(inner) => Value::Table(lower_table(inner)),
                other => other,
            };
            (k.to_lowercase(), v)
        })
        .collect()
}

fn from_toml(v: toml::Value) -> Value {
    match v {
        toml::Value::String(s) => Value::Str(s),
        toml::Value::Integer(i) => Value::Int(i),
        toml::Value::Float(f) => Value::Float(f),
        toml::Value::Boolean(b) => Value::Bool(b),
        toml::Value::Datetime(d) => Value::Datetime(d.to_string()),
        toml::Value::Array(a) => Value::Array(a.into_iter().map(from_toml).collect()),
        toml::Value::Table(t) => {
            Value::Table(t.into_iter().map(|(k, v)| (k, from_toml(v))).collect())
        }
    }
}

fn from_json(v: serde_json::Value) -> Value {
    match v {
        serde_json::Value::Null => Value::Str(String::new()),
        serde_json::Value::Bool(b) => Value::Bool(b),
        serde_json::Value::Number(n) => match n.as_i64() {
            Some(i) => Value::Float(i as f64),
            None => Value::Float(n.as_f64().unwrap_or(0.0)),
        },
        serde_json::Value::String(s) => Value::Str(s),
        serde_json::Value::Array(a) => Value::Array(a.into_iter().map(from_json).collect()),
        serde_json::Value::Object(o) => {
            Value::Table(o.into_iter().map(|(k, v)| (k, from_json(v))).collect())
        }
    }
}

const SUPPORTED_EXTS: &[&str] = &[
    "json",
    "toml",
    "yaml",
    "yml",
    "properties",
    "props",
    "prop",
    "hcl",
];

pub enum ReadError {
    NotFound,
    Fatal(String),
}

fn search(t: &[(String, Value)], path: &[&str]) -> Option<Value> {
    // viper.searchMapWithPathPrefixes: try every prefix of the path as a key.
    if path.is_empty() {
        return Some(Value::Table(t.to_vec()));
    }
    for i in (1..=path.len()).rev() {
        let prefix = path[..i].join(".");
        if let Some((_, v)) = t.iter().find(|(k, _)| k.eq_ignore_ascii_case(&prefix)) {
            if i == path.len() {
                return Some(v.clone());
            }
            if let Value::Table(inner) = v {
                if let Some(found) = search(inner, &path[i..]) {
                    return Some(found);
                }
            }
        }
    }
    None
}

fn flag_value(kind: Kind, s: &str) -> Value {
    match kind {
        Kind::Str => Value::Str(s.to_string()),
        Kind::Int => Value::Int(go_parse_int_base0(s).unwrap_or(0)),
        Kind::Bool => Value::Bool(go_parse_bool(s).unwrap_or(false)),
    }
}

impl Viper {
    pub fn new(flags: Parsed) -> Self {
        Viper {
            overrides: BTreeMap::new(),
            flags,
            automatic_env: false,
            env_replacer: false,
            config: Vec::new(),
        }
    }

    pub fn automatic_env(&mut self) {
        self.automatic_env = true;
    }

    pub fn set_env_key_replacer(&mut self) {
        self.env_replacer = true;
    }

    pub fn set(&mut self, key: &str, v: Value) {
        self.overrides.insert(key.to_lowercase(), v);
    }

    /// Environment variable names checked for `key`, in order: with the
    /// replacer the underscore form first, then always viper's literal form
    /// (`TELLY_IPTV.PLAYLIST`), so both spellings keep working.
    fn env_names(&self, key: &str) -> Vec<String> {
        let literal = format!("TELLY_{}", key.to_uppercase());
        if self.env_replacer {
            vec![literal.replace(['.', '-'], "_"), literal]
        } else {
            vec![literal]
        }
    }

    pub fn find(&self, key: &str) -> Option<Value> {
        let key = key.to_lowercase();
        if let Some(v) = self.overrides.get(&key) {
            return Some(v.clone());
        }
        let def = cli::lookup(&key);
        if let (Some(def), Some(v)) = (def, self.flags.changed.get(key.as_str())) {
            return Some(flag_value(def.kind, v));
        }
        if self.automatic_env {
            for name in self.env_names(&key) {
                if let Ok(v) = std::env::var(name) {
                    if !v.is_empty() {
                        return Some(Value::Str(v));
                    }
                }
            }
        }
        let path: Vec<&str> = key.split('.').collect();
        if let Some(v) = search(&self.config, &path) {
            return Some(v);
        }
        def.map(|d| flag_value(d.kind, d.default))
    }

    pub fn get_string(&self, key: &str) -> String {
        self.find(key).map(|v| v.to_go_string()).unwrap_or_default()
    }

    pub fn get_int(&self, key: &str) -> i64 {
        self.find(key).map(|v| v.to_go_int()).unwrap_or(0)
    }

    pub fn get_bool(&self, key: &str) -> bool {
        self.find(key).map(|v| v.to_go_bool()).unwrap_or(false)
    }

    pub fn is_set(&self, key: &str) -> bool {
        self.find(key).is_some()
    }

    fn parse_file(path: &Path) -> Result<Vec<(String, Value)>, ReadError> {
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_string();
        if !SUPPORTED_EXTS.contains(&ext.as_str()) {
            return Err(ReadError::Fatal(format!(
                "Unsupported Config Type {}",
                crate::gofmt::go_quote(&ext)
            )));
        }
        let data = std::fs::read(path).map_err(|e| {
            ReadError::Fatal(crate::gofmt::go_io_error(
                "open",
                &path.to_string_lossy(),
                &e,
            ))
        })?;
        let text = String::from_utf8_lossy(&data);
        let table = match ext.as_str() {
            "toml" => match text.parse::<toml::Table>() {
                Ok(t) => t.into_iter().map(|(k, v)| (k, from_toml(v))).collect(),
                Err(e) => {
                    return Err(ReadError::Fatal(format!(
                        "While parsing config: {}",
                        e.message()
                    )));
                }
            },
            "json" => match serde_json::from_str::<serde_json::Value>(&text) {
                Ok(serde_json::Value::Object(o)) => {
                    o.into_iter().map(|(k, v)| (k, from_json(v))).collect()
                }
                Ok(_) => Vec::new(),
                Err(e) => return Err(ReadError::Fatal(format!("While parsing config: {e}"))),
            },
            other => {
                return Err(ReadError::Fatal(format!(
                    "While parsing config: config type {other} is not supported by the telly rust port"
                )));
            }
        };
        Ok(lower_table(table))
    }

    /// `viper.ReadInConfig` with telly's search paths, or the `--config.file`.
    pub fn read_in_config(&mut self, explicit: Option<&str>) -> Result<PathBuf, ReadError> {
        let file = match explicit {
            Some(f) => PathBuf::from(f),
            None => {
                let home = std::env::var("HOME").unwrap_or_default();
                let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
                let dirs = [
                    PathBuf::from("/etc/telly/"),
                    PathBuf::from(format!("{home}/.telly")),
                    cwd,
                ];
                let mut found = None;
                'outer: for d in dirs {
                    for ext in SUPPORTED_EXTS {
                        let p = d.join(format!("telly.config.{ext}"));
                        if std::fs::metadata(&p).map(|m| !m.is_dir()).unwrap_or(false) {
                            found = Some(p);
                            break 'outer;
                        }
                    }
                }
                found.ok_or(ReadError::NotFound)?
            }
        };
        self.config = Self::parse_file(&file)?;
        Ok(file)
    }

    /// `viper.AllSettings()` rendered as `json.MarshalIndent(..., "", "    ")` (debug log only).
    pub fn all_settings_json(&self) -> String {
        let mut keys: Vec<String> = cli::FLAGS.iter().map(|f| f.name.to_string()).collect();
        fn flatten(prefix: &str, t: &[(String, Value)], out: &mut Vec<String>) {
            for (k, v) in t {
                let key = if prefix.is_empty() {
                    k.clone()
                } else {
                    format!("{prefix}.{k}")
                };
                match v {
                    Value::Table(inner) => flatten(&key, inner, out),
                    _ => out.push(key),
                }
            }
        }
        flatten("", &self.config, &mut keys);
        keys.extend(self.overrides.keys().cloned());
        keys.sort();
        keys.dedup();
        #[derive(Default)]
        struct Node(BTreeMap<String, Node>, Option<Value>);
        let mut root = Node::default();
        for k in &keys {
            let mut n = &mut root;
            for part in k.split('.') {
                n = n.0.entry(part.to_string()).or_default();
            }
            n.1 = self.find(k);
        }
        fn val(v: &Value, ind: usize, out: &mut String) {
            match v {
                Value::Str(s) | Value::Datetime(s) => crate::gofmt::json_string(s, out),
                Value::Int(i) => out.push_str(&i.to_string()),
                Value::Float(f) => out.push_str(&go_format_float(*f)),
                Value::Bool(b) => out.push_str(&b.to_string()),
                Value::Array(a) => {
                    if a.is_empty() {
                        out.push_str("[]");
                        return;
                    }
                    out.push_str("[\n");
                    for (i, x) in a.iter().enumerate() {
                        out.push_str(&"    ".repeat(ind + 1));
                        val(x, ind + 1, out);
                        if i + 1 < a.len() {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    out.push_str(&"    ".repeat(ind));
                    out.push(']');
                }
                Value::Table(t) => {
                    let mut sorted: Vec<_> = t.iter().collect();
                    sorted.sort_by(|a, b| a.0.cmp(&b.0));
                    out.push_str("{\n");
                    for (i, (k, x)) in sorted.iter().enumerate() {
                        out.push_str(&"    ".repeat(ind + 1));
                        crate::gofmt::json_string(k, out);
                        out.push_str(": ");
                        val(x, ind + 1, out);
                        if i + 1 < sorted.len() {
                            out.push(',');
                        }
                        out.push('\n');
                    }
                    out.push_str(&"    ".repeat(ind));
                    out.push('}');
                }
            }
        }
        fn node(n: &Node, ind: usize, out: &mut String) {
            if let Some(v) = &n.1 {
                if n.0.is_empty() {
                    val(v, ind, out);
                    return;
                }
            }
            out.push_str("{\n");
            let len = n.0.len();
            for (i, (k, c)) in n.0.iter().enumerate() {
                out.push_str(&"    ".repeat(ind + 1));
                crate::gofmt::json_string(k, out);
                out.push_str(": ");
                node(c, ind + 1, out);
                if i + 1 < len {
                    out.push(',');
                }
                out.push('\n');
            }
            out.push_str(&"    ".repeat(ind));
            out.push('}');
        }
        let mut out = String::new();
        node(&root, 0, &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn viper_with(cfg: &str) -> Viper {
        let mut v = Viper::new(Parsed::default());
        let t: toml::Table = cfg.parse().unwrap();
        v.config = lower_table(t.into_iter().map(|(k, v)| (k, from_toml(v))).collect());
        v
    }

    #[test]
    fn config_case_insensitive_and_flag_defaults() {
        let v = viper_with("[IPTV]\nStreams = 4\n[Web]\nBase-Address = \"1.2.3.4:6077\"\n");
        assert_eq!(v.get_int("iptv.streams"), 4);
        assert_eq!(v.get_string("web.base-address"), "1.2.3.4:6077");
        assert_eq!(v.get_string("web.listen-address"), "localhost:6077");
        assert!(v.is_set("filter.regex"));
        assert!(!v.is_set("iptv.ffmpeg"));
        assert!(!v.is_set("source"));
    }

    #[test]
    fn env_without_replacer_ignores_underscore_names() {
        let mut v = viper_with("");
        assert_eq!(v.env_names("iptv.playlist"), ["TELLY_IPTV.PLAYLIST"]);
        v.set_env_key_replacer();
        assert_eq!(
            v.env_names("web.listen-address"),
            ["TELLY_WEB_LISTEN_ADDRESS", "TELLY_WEB.LISTEN-ADDRESS"]
        );
    }
}
