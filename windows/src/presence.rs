use std::ops::RangeInclusive;

use serde_json::{json, Value};

use crate::config::{Config, Link, PluralText, Site, TextLanguage, Texts, MAX_BUTTONS};
use crate::tracker::Snapshot;

const NUMBER_PLACEHOLDER: &str = "{n}";
const FEW_ENDINGS: RangeInclusive<i64> = 2..=4;
const TEEN_ENDINGS: RangeInclusive<i64> = 11..=14;
const WHOLE_UNITS_FROM: f64 = 100.0;
const NEXT_UNIT_AT: f64 = 1000.0;
const UNIT_SCALES: [f64; 3] = [1e9, 1e6, 1e3];
const TENTHS: f64 = 10.0;
const GROUP_SIZE: usize = 3;
const MILLISECONDS_PER_SECOND: f64 = 1000.0;

#[derive(Clone, Debug, PartialEq)]
pub struct ActivityPayload {
    pub name: String,
    pub details: String,
    pub state: String,
    pub large_image: String,
    pub large_text: String,
    pub start: Option<f64>,
    pub buttons: Vec<Link>,
}

pub fn plural(count: i64, forms: &PluralText, language: TextLanguage) -> String {
    form(count, forms, language).replace(NUMBER_PLACEHOLDER, &count.to_string())
}

fn form(count: i64, forms: &PluralText, language: TextLanguage) -> &str {
    match language {
        TextLanguage::En => {
            if count == 1 {
                &forms.one
            } else {
                &forms.many
            }
        }
        TextLanguage::Ru => {
            let last_two = count % 100;
            let last = count % 10;
            if TEEN_ENDINGS.contains(&last_two) {
                &forms.many
            } else if last == 1 {
                &forms.one
            } else if FEW_ENDINGS.contains(&last) {
                forms.few.as_deref().unwrap_or(&forms.many)
            } else {
                &forms.many
            }
        }
    }
}

pub fn tokens(count: i64, texts: &Texts) -> String {
    let formats = [&texts.billion, &texts.million, &texts.thousand];
    let Some(mut index) = UNIT_SCALES.iter().position(|scale| count as f64 >= *scale) else {
        return plural(count, &texts.tokens, texts.language);
    };
    let mut value = short_value(count as f64 / UNIT_SCALES[index]);
    if value >= NEXT_UNIT_AT && index > 0 {
        index -= 1;
        value = short_value(count as f64 / UNIT_SCALES[index]);
    }
    let short = formats[index].replace(NUMBER_PLACEHOLDER, &format_number(value, texts.language));
    texts.tokens.many.replace(NUMBER_PLACEHOLDER, &short)
}

fn short_value(value: f64) -> f64 {
    if value >= WHOLE_UNITS_FROM {
        value.round()
    } else {
        (value * TENTHS).round() / TENTHS
    }
}

fn format_number(value: f64, language: TextLanguage) -> String {
    let tenths = (value * TENTHS).round() as i64;
    let whole = group(tenths / 10, grouping_separator(language));
    let fraction = tenths % 10;
    if fraction == 0 {
        whole
    } else {
        format!("{whole}{}{fraction}", decimal_separator(language))
    }
}

fn group(number: i64, separator: char) -> String {
    let digits = number.to_string();
    let mut grouped = String::with_capacity(digits.len() + digits.len() / GROUP_SIZE);
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % GROUP_SIZE == 0 {
            grouped.push(separator);
        }
        grouped.push(digit);
    }
    grouped
}

fn decimal_separator(language: TextLanguage) -> char {
    match language {
        TextLanguage::En => '.',
        TextLanguage::Ru => ',',
    }
}

fn grouping_separator(language: TextLanguage) -> char {
    match language {
        TextLanguage::En => ',',
        TextLanguage::Ru => '\u{a0}',
    }
}

pub fn lines(snapshot: &Snapshot, config: &Config) -> Vec<String> {
    let mut lines = Vec::new();
    if let Some(model) = &snapshot.model {
        lines.push(model.clone());
    }
    if snapshot.sessions > 0 {
        lines.push(plural(snapshot.sessions as i64, &config.texts.sessions, config.texts.language));
    }
    lines.push(tokens(snapshot.tokens, &config.texts));
    if let Some(site) = &snapshot.site {
        lines.push(site.label.clone());
    }
    lines
}

pub fn payload(snapshot: &Snapshot, config: &Config, frame: i64) -> Option<ActivityPayload> {
    let style = config.style_for(&snapshot.status_key)?;
    let lines = lines(snapshot, config);
    let index = (frame.unsigned_abs() % lines.len() as u64) as usize;
    let buttons = snapshot
        .site
        .iter()
        .map(Site::link)
        .chain(config.buttons.iter().flatten().cloned())
        .take(MAX_BUTTONS)
        .collect();
    let large_text = snapshot
        .site
        .as_ref()
        .map(|site| site.label.clone())
        .or_else(|| snapshot.model.clone())
        .unwrap_or_else(|| config.texts.title.clone());
    Some(ActivityPayload {
        name: config.texts.title.clone(),
        details: style.text.clone(),
        state: lines[index].clone(),
        large_image: style.image.clone(),
        large_text,
        start: snapshot.since,
        buttons,
    })
}

pub fn activity_json(payload: &ActivityPayload) -> Value {
    let mut activity = json!({
        "name": payload.name,
        "details": payload.details,
        "state": payload.state,
        "assets": { "large_image": payload.large_image, "large_text": payload.large_text },
    });
    if let Some(start) = payload.start {
        activity["timestamps"] = json!({ "start": (start * MILLISECONDS_PER_SECOND).round() as i64 });
    }
    if !payload.buttons.is_empty() {
        activity["buttons"] =
            payload.buttons.iter().map(|button| json!({ "label": button.label, "url": button.url })).collect();
    }
    activity
}
