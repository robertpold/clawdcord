use std::collections::{HashMap, HashSet};
use std::ops::RangeInclusive;
use std::path::Path;

use serde::Deserialize;

pub const MIN_ROTATE_SECONDS: f64 = 5.0;
pub const MAX_BUTTONS: usize = 2;
const CLIENT_ID_LENGTHS: RangeInclusive<usize> = 17..=20;
const BUTTON_LABEL_LENGTHS: RangeInclusive<usize> = 1..=32;
const BUTTON_URL_LENGTHS: RangeInclusive<usize> = 1..=512;
const BUTTON_SCHEMES: [&str; 2] = ["http", "https"];
const SCHEME_SYMBOLS: &str = "+-.";
const SCHEME_END: char = ':';
const BYTE_ORDER_MARK: &[u8] = b"\xEF\xBB\xBF";
const HOME_SHORTCUT: char = '~';
const HOME_VARIABLE: &str = "USERPROFILE";
const SEPARATOR: char = '\\';
const FOREIGN_SEPARATOR: char = '/';

pub mod status_key {
    pub const THINK: &str = "think";
    pub const WAIT: &str = "wait";
    pub const IDLE: &str = "idle";
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Link {
    pub label: String,
    pub url: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Site {
    pub path: String,
    pub label: String,
    pub url: String,
}

impl Site {
    pub fn link(&self) -> Link {
        Link { label: self.label.clone(), url: self.url.clone() }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct StatusStyle {
    pub text: String,
    pub image: String,
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct PluralText {
    pub one: String,
    pub few: Option<String>,
    pub many: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TextLanguage {
    En,
    Ru,
}

impl TextLanguage {
    pub fn uses_few(self) -> bool {
        self == TextLanguage::Ru
    }

    pub fn code(self) -> &'static str {
        match self {
            TextLanguage::En => "en",
            TextLanguage::Ru => "ru",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize)]
pub struct Texts {
    pub title: String,
    pub language: TextLanguage,
    pub sessions: PluralText,
    pub tokens: PluralText,
    pub thousand: String,
    pub million: String,
    pub billion: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub client_id: String,
    pub rotate_seconds: f64,
    pub active_minutes: f64,
    pub streak_gap_minutes: f64,
    pub hide_after_minutes: f64,
    pub projects_dir: String,
    pub state_dir: Option<String>,
    pub claude_process: Option<String>,
    pub sites: Vec<Site>,
    pub buttons: Option<Vec<Link>>,
    pub statuses: HashMap<String, StatusStyle>,
    pub tools: HashMap<String, String>,
    pub default_tool: String,
    pub texts: Texts,
}

impl Config {
    pub fn load(path: &Path) -> Result<Config, String> {
        let data = std::fs::read(path).map_err(|error| format!("{}: {error}", path.display()))?;
        let config = Config::from_json(&data)?;
        config.validate()?;
        Ok(config)
    }

    pub fn from_json(data: &[u8]) -> Result<Config, String> {
        let body = data.strip_prefix(BYTE_ORDER_MARK).unwrap_or(data);
        serde_json::from_slice(body).map_err(|error| error.to_string())
    }

    pub fn validate(&self) -> Result<(), String> {
        if !is_client_id(&self.client_id) {
            return Err("clientId must be the Discord Application ID".to_owned());
        }
        if self.rotate_seconds < MIN_ROTATE_SECONDS {
            return Err(format!("rotateSeconds must be at least {MIN_ROTATE_SECONDS}"));
        }
        let mut needed: HashSet<&str> =
            [status_key::THINK, status_key::WAIT, status_key::IDLE, self.default_tool.as_str()].into_iter().collect();
        needed.extend(self.tools.values().map(String::as_str));
        let mut missing: Vec<&str> = needed.into_iter().filter(|key| !self.statuses.contains_key(*key)).collect();
        if !missing.is_empty() {
            missing.sort_unstable();
            return Err(format!("statuses missing: {}", missing.join(", ")));
        }
        let extra = self.buttons.as_deref().unwrap_or_default();
        if extra.len() > MAX_BUTTONS {
            return Err(format!("buttons: Discord shows at most {MAX_BUTTONS}"));
        }
        if let Some(bad) = self.sites.iter().map(Site::link).chain(extra.iter().cloned()).find(|link| !is_valid_button(link)) {
            return Err(format!(
                "button \"{}\": label must be 1-32 characters, url an http(s) link up to 512",
                bad.label
            ));
        }
        if self.texts.language.uses_few() && (self.texts.sessions.few.is_none() || self.texts.tokens.few.is_none()) {
            return Err(format!("texts: language {} needs the few form", self.texts.language.code()));
        }
        Ok(())
    }

    pub fn site_for_cwd(&self, cwd: Option<&str>) -> Option<&Site> {
        let cwd = comparable(cwd?);
        self.sites.iter().find(|site| {
            let root = comparable(&expand(&site.path));
            cwd == root || cwd.strip_prefix(root.as_str()).is_some_and(|rest| rest.starts_with(SEPARATOR))
        })
    }

    pub fn status_key_for_tool(&self, name: &str) -> String {
        if let Some(key) = self.tools.get(name) {
            return key.clone();
        }
        self.tools
            .iter()
            .filter(|(pattern, _)| pattern.strip_suffix('*').is_some_and(|prefix| name.starts_with(prefix)))
            .max_by_key(|(pattern, _)| pattern.len())
            .map_or_else(|| self.default_tool.clone(), |(_, key)| key.clone())
    }

    pub fn style_for(&self, key: &str) -> Option<&StatusStyle> {
        self.statuses.get(key).or_else(|| self.statuses.get(&self.default_tool))
    }
}

pub fn is_client_id(text: &str) -> bool {
    CLIENT_ID_LENGTHS.contains(&text.len()) && text.bytes().all(|byte| byte.is_ascii_digit())
}

fn is_valid_button(link: &Link) -> bool {
    BUTTON_LABEL_LENGTHS.contains(&link.label.chars().count())
        && BUTTON_URL_LENGTHS.contains(&link.url.chars().count())
        && url_scheme(&link.url).is_some_and(|scheme| BUTTON_SCHEMES.contains(&scheme.to_ascii_lowercase().as_str()))
}

fn url_scheme(url: &str) -> Option<&str> {
    if url.chars().any(|symbol| symbol.is_whitespace() || symbol.is_control()) {
        return None;
    }
    let (scheme, _) = url.split_once(SCHEME_END)?;
    let mut symbols = scheme.chars();
    let starts_with_letter = symbols.next()?.is_ascii_alphabetic();
    let rest_valid = symbols.all(|symbol| symbol.is_ascii_alphanumeric() || SCHEME_SYMBOLS.contains(symbol));
    (starts_with_letter && rest_valid).then_some(scheme)
}

pub fn expand(path: &str) -> String {
    let native = path.replace(FOREIGN_SEPARATOR, &SEPARATOR.to_string());
    if let Some(rest) = native.strip_prefix(HOME_SHORTCUT) {
        if rest.is_empty() || rest.starts_with(SEPARATOR) {
            if let Ok(home) = std::env::var(HOME_VARIABLE) {
                return format!("{home}{rest}");
            }
        }
    }
    native
}

fn comparable(path: &str) -> String {
    path.replace(FOREIGN_SEPARATOR, &SEPARATOR.to_string()).to_lowercase()
}
