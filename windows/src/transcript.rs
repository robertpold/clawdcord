use std::fmt;

use memchr::memmem;
use serde::de::{self, Deserializer, IgnoredAny, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};

use crate::time::{days_from_civil, SECONDS_PER_DAY, SECONDS_PER_HOUR, SECONDS_PER_MINUTE};

const ASSISTANT_MARKER: &[u8] = br#""type":"assistant""#;
const USER_MARKER: &[u8] = br#""type":"user""#;
const ASSISTANT_TYPE: &str = "assistant";
const USER_TYPE: &str = "user";
const SYNTHETIC_MODEL: &str = "<synthetic>";
const CLAUDE_PREFIX: &str = "claude-";
const MODEL_OPTIONS: char = '[';
const MODEL_SEPARATOR: char = '-';
const VERSION_SEPARATOR: &str = ".";
const DATE_SUFFIX_LENGTH: usize = 8;
const TOOL_USE_BLOCK: &str = "tool_use";
const TOOL_RESULT_BLOCK: &str = "tool_result";
const TOOL_USE_STOP: &str = "tool_use";
const WAITING_PREFIXES: [&str; 3] = ["[Request interrupted", "<command-", "<local-command"];
const SHORTEST_TIMESTAMP: usize = 20;
const OFFSET_LENGTH: usize = 6;
const FRACTION_DIGITS_KEPT: usize = 15;
const DECIMAL_BASE: f64 = 10.0;
const MAX_MONTH: i64 = 12;
const MAX_DAY: i64 = 31;
const MAX_HOUR: i64 = 23;
const MAX_MINUTE: i64 = 59;
const MAX_SECOND: i64 = 60;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Activity {
    Tool(String),
    Thinking,
    Waiting,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LineEvent {
    pub date: f64,
    pub cwd: Option<String>,
    pub sidechain: bool,
    pub model: Option<String>,
    pub message_id: Option<String>,
    pub tokens: i64,
    pub activity: Option<Activity>,
}

#[derive(Deserialize)]
struct RawLine {
    #[serde(rename = "type")]
    kind: Option<String>,
    timestamp: Option<String>,
    cwd: Option<String>,
    #[serde(rename = "isSidechain")]
    is_sidechain: Option<bool>,
    #[serde(rename = "isMeta")]
    is_meta: Option<bool>,
    message: Option<RawMessage>,
}

#[derive(Deserialize)]
struct RawMessage {
    id: Option<String>,
    model: Option<String>,
    stop_reason: Option<String>,
    usage: Option<RawUsage>,
    content: Option<RawContent>,
}

#[derive(Deserialize)]
struct RawUsage {
    input_tokens: Option<i64>,
    cache_creation_input_tokens: Option<i64>,
    cache_read_input_tokens: Option<i64>,
    output_tokens: Option<i64>,
}

impl RawUsage {
    fn total(&self) -> i64 {
        [self.input_tokens, self.cache_creation_input_tokens, self.cache_read_input_tokens, self.output_tokens]
            .into_iter()
            .flatten()
            .sum()
    }
}

#[derive(Deserialize)]
struct RawBlock {
    #[serde(rename = "type")]
    kind: Option<String>,
    name: Option<String>,
    text: Option<String>,
}

enum RawContent {
    Text(String),
    Blocks(Vec<RawBlock>),
}

impl<'de> Deserialize<'de> for RawContent {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<RawContent, D::Error> {
        deserializer.deserialize_any(ContentVisitor)
    }
}

struct ContentVisitor;

impl<'de> Visitor<'de> for ContentVisitor {
    type Value = RawContent;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("message content")
    }

    fn visit_str<E: de::Error>(self, value: &str) -> Result<RawContent, E> {
        Ok(RawContent::Text(value.to_owned()))
    }

    fn visit_string<E: de::Error>(self, value: String) -> Result<RawContent, E> {
        Ok(RawContent::Text(value))
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut sequence: A) -> Result<RawContent, A::Error> {
        let mut blocks = Vec::new();
        while let Some(block) = sequence.next_element::<RawBlock>()? {
            blocks.push(block);
        }
        Ok(RawContent::Blocks(blocks))
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<RawContent, A::Error> {
        while map.next_entry::<IgnoredAny, IgnoredAny>()?.is_some() {}
        Ok(RawContent::Blocks(Vec::new()))
    }

    fn visit_bool<E: de::Error>(self, _value: bool) -> Result<RawContent, E> {
        Ok(RawContent::Blocks(Vec::new()))
    }

    fn visit_i64<E: de::Error>(self, _value: i64) -> Result<RawContent, E> {
        Ok(RawContent::Blocks(Vec::new()))
    }

    fn visit_u64<E: de::Error>(self, _value: u64) -> Result<RawContent, E> {
        Ok(RawContent::Blocks(Vec::new()))
    }

    fn visit_f64<E: de::Error>(self, _value: f64) -> Result<RawContent, E> {
        Ok(RawContent::Blocks(Vec::new()))
    }
}

pub fn parse_bytes(bytes: &[u8]) -> Option<LineEvent> {
    if memmem::find(bytes, ASSISTANT_MARKER).is_none() && memmem::find(bytes, USER_MARKER).is_none() {
        return None;
    }
    parse(bytes)
}

pub fn parse(bytes: &[u8]) -> Option<LineEvent> {
    let raw: RawLine = serde_json::from_slice(bytes).ok()?;
    let date = parse_timestamp(raw.timestamp.as_deref()?)?;
    let message = raw.message?;
    let mut event = LineEvent {
        date,
        cwd: raw.cwd,
        sidechain: raw.is_sidechain.unwrap_or(false),
        model: None,
        message_id: None,
        tokens: 0,
        activity: None,
    };
    match raw.kind.as_deref() {
        Some(ASSISTANT_TYPE) => {
            event.activity = Some(assistant_activity(message.content.as_ref(), message.stop_reason.as_deref()));
            event.tokens = message.usage.as_ref().map_or(0, RawUsage::total);
            event.message_id = message.id;
            event.model = message.model.filter(|model| model != SYNTHETIC_MODEL);
        }
        Some(USER_TYPE) => {
            if raw.is_meta != Some(true) {
                event.activity = Some(user_activity(message.content.as_ref()));
            }
        }
        _ => return None,
    }
    Some(event)
}

fn assistant_activity(content: Option<&RawContent>, stop_reason: Option<&str>) -> Activity {
    if let Some(RawContent::Blocks(blocks)) = content {
        let tool = blocks.iter().rev().find(|block| block.kind.as_deref() == Some(TOOL_USE_BLOCK));
        if let Some(name) = tool.and_then(|block| block.name.as_ref()) {
            return Activity::Tool(name.clone());
        }
    }
    match stop_reason {
        None | Some(TOOL_USE_STOP) => Activity::Thinking,
        Some(_) => Activity::Waiting,
    }
}

fn user_activity(content: Option<&RawContent>) -> Activity {
    let texts: Vec<&str> = match content {
        Some(RawContent::Text(text)) => vec![text.as_str()],
        Some(RawContent::Blocks(blocks)) => {
            if blocks.iter().any(|block| block.kind.as_deref() == Some(TOOL_RESULT_BLOCK)) {
                return Activity::Thinking;
            }
            blocks.iter().filter_map(|block| block.text.as_deref()).collect()
        }
        None => Vec::new(),
    };
    let waiting = texts.iter().any(|text| WAITING_PREFIXES.iter().any(|prefix| text.starts_with(prefix)));
    if waiting {
        Activity::Waiting
    } else {
        Activity::Thinking
    }
}

fn number(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() || !bytes.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(bytes.iter().fold(0i64, |value, digit| value * 10 + i64::from(digit - b'0')))
}

pub fn parse_timestamp(text: &str) -> Option<f64> {
    let bytes = text.as_bytes();
    if bytes.len() < SHORTEST_TIMESTAMP
        || bytes[4] != b'-'
        || bytes[7] != b'-'
        || bytes[10] != b'T'
        || bytes[13] != b':'
        || bytes[16] != b':'
    {
        return None;
    }
    let year = number(&bytes[0..4])?;
    let month = number(&bytes[5..7])?;
    let day = number(&bytes[8..10])?;
    let hour = number(&bytes[11..13])?;
    let minute = number(&bytes[14..16])?;
    let second = number(&bytes[17..19])?;
    if !(1..=MAX_MONTH).contains(&month)
        || !(1..=MAX_DAY).contains(&day)
        || hour > MAX_HOUR
        || minute > MAX_MINUTE
        || second > MAX_SECOND
    {
        return None;
    }
    let mut index = 19;
    let mut fraction = 0.0;
    if bytes[index] == b'.' {
        let start = index + 1;
        let end = start + bytes[start..].iter().take_while(|byte| byte.is_ascii_digit()).count();
        if end == start {
            return None;
        }
        let mut scale = 1.0;
        for digit in bytes[start..end].iter().take(FRACTION_DIGITS_KEPT) {
            scale /= DECIMAL_BASE;
            fraction += f64::from(digit - b'0') * scale;
        }
        index = end;
    }
    let offset = match bytes.get(index) {
        Some(b'Z') if index + 1 == bytes.len() => 0,
        Some(sign @ (b'+' | b'-')) if index + OFFSET_LENGTH == bytes.len() && bytes[index + 3] == b':' => {
            let hours = number(&bytes[index + 1..index + 3])?;
            let minutes = number(&bytes[index + 4..index + 6])?;
            let magnitude = hours * SECONDS_PER_HOUR + minutes * SECONDS_PER_MINUTE as i64;
            if *sign == b'+' {
                magnitude
            } else {
                -magnitude
            }
        }
        _ => return None,
    };
    let seconds = days_from_civil(year, month, day) * SECONDS_PER_DAY
        + hour * SECONDS_PER_HOUR
        + minute * SECONDS_PER_MINUTE as i64
        + second
        - offset;
    Some(seconds as f64 + fraction)
}

pub fn display_model(id: Option<&str>) -> Option<String> {
    let lowered = id?.to_lowercase();
    let name = lowered.split(MODEL_OPTIONS).next().unwrap_or_default();
    let rest = name.strip_prefix(CLAUDE_PREFIX)?;
    let mut parts: Vec<&str> = rest.split(MODEL_SEPARATOR).filter(|part| !part.is_empty()).collect();
    if parts.last().is_some_and(|last| last.len() == DATE_SUFFIX_LENGTH && last.bytes().all(|byte| byte.is_ascii_digit())) {
        parts.pop();
    }
    let family = parts.iter().find(|part| part.chars().all(char::is_alphabetic))?;
    let version: Vec<&str> = parts.iter().copied().filter(|part| part.bytes().all(|byte| byte.is_ascii_digit())).collect();
    if version.is_empty() {
        return None;
    }
    let mut letters = family.chars();
    let first = letters.next()?;
    Some(format!("{}{} {}", first.to_uppercase(), letters.as_str(), version.join(VERSION_SEPARATOR)))
}
