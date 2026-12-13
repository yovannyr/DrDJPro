//! Bounded, local Smart Crate predicates. Parse on edit or activation, never per row.
use super::SearchRecord;
use drdjpro_ui_spike::analysis::keys::CamelotKey;
use std::sync::Arc;

// Old catalogs only admitted printable text. This prefix disambiguates saved rules
// from every valid legacy query, including queries that themselves resemble rules.
pub(crate) const PREFIX: char = '\u{1e}';
const INVALID: &str = "Invalid filter. Check the field, operator and value.";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum Filter {
    #[default]
    All,
    Literal(Arc<str>),
    Rules(Arc<Rules>),
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Rules {
    expression: String,
    groups: Vec<Vec<Clause>>,
}
#[derive(Debug, PartialEq, Eq)]
enum Clause {
    Text(TextField, bool, String),
    Key(CamelotKey),
    Number(NumberField, Comparison),
}
#[derive(Debug, PartialEq, Eq)]
enum TextField {
    Title,
    Artist,
    Album,
    Genre,
    Comment,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum NumberField {
    Bpm,
    Year,
    Rating,
}
#[derive(Debug, PartialEq, Eq)]
enum Comparison {
    Equal(i32),
    Greater(i32),
    Less(i32),
    Between(i32, i32),
}

impl NumberField {
    fn value(self, s: &str) -> Result<i32, String> {
        let n: f64 = s.parse().map_err(|_| INVALID)?;
        let (min, max, scale) = match self {
            Self::Bpm => (0.1, 999.0, 10.0),
            Self::Year => (1900.0, 2100.0, 1.0),
            Self::Rating => (0.0, 5.0, 20.0),
        };
        let scaled = n * scale;
        if !(min..=max).contains(&n) || (scaled.round() - scaled).abs() > 0.000001 {
            return Err(INVALID.into());
        }
        Ok(scaled.round() as i32)
    }
}

impl Clause {
    fn parse(field: &str, op: &str, value: &str) -> Result<Self, String> {
        if value.is_empty() || value.chars().any(char::is_control) {
            return Err(INVALID.into());
        }
        let number = match field {
            "bpm" => NumberField::Bpm,
            "year" => NumberField::Year,
            "rating" => NumberField::Rating,
            "key" if op == "=" => {
                return CamelotKey::parse(&value.to_ascii_uppercase())
                    .map(Self::Key)
                    .ok_or_else(|| INVALID.into());
            }
            _ => {
                let field = match field {
                    "title" => TextField::Title,
                    "artist" => TextField::Artist,
                    "album" => TextField::Album,
                    "genre" => TextField::Genre,
                    "comment" => TextField::Comment,
                    _ => return Err(INVALID.into()),
                };
                if op != "=" && op != "contains" {
                    return Err(INVALID.into());
                }
                return Ok(Self::Text(field, op == "contains", value.to_lowercase()));
            }
        };
        let comparison = match op {
            "=" => Comparison::Equal(number.value(value)?),
            ">" => Comparison::Greater(number.value(value)?),
            "<" => Comparison::Less(number.value(value)?),
            "between" => {
                let (lo, hi) = value.split_once("..").ok_or(INVALID)?;
                let (lo, hi) = (number.value(lo)?, number.value(hi)?);
                if lo > hi {
                    return Err(INVALID.into());
                }
                Comparison::Between(lo, hi)
            }
            _ => return Err(INVALID.into()),
        };
        Ok(Self::Number(number, comparison))
    }

    fn matches(&self, record: &SearchRecord) -> bool {
        match self {
            Self::Text(field, contains, value) => {
                let text: &str = match field {
                    TextField::Title => {
                        if record.has_title {
                            &record.search.title
                        } else {
                            &record.search.name
                        }
                    }
                    TextField::Artist => &record.search.artist,
                    TextField::Album => &record.search.album,
                    TextField::Genre => record.search.normalized_genre(),
                    TextField::Comment => &record.search.comment_text,
                };
                if *contains {
                    text.contains(value.as_str())
                } else {
                    text == value
                }
            }
            Self::Key(key) => record.planning.key == Some(*key),
            Self::Number(field, comparison) => {
                let value = match field {
                    NumberField::Bpm => (record.planning.bpm > 0.0)
                        .then(|| (record.planning.bpm * 10.0).round() as i32),
                    NumberField::Year => record.search.year_text.parse().ok(),
                    NumberField::Rating => record.planning.rating_percent.map(i32::from),
                };
                value.is_some_and(|v| match comparison {
                    Comparison::Equal(n) => v == *n,
                    Comparison::Greater(n) => v > *n,
                    Comparison::Less(n) => v < *n,
                    Comparison::Between(lo, hi) => (*lo..=*hi).contains(&v),
                })
            }
        }
    }
}

fn tokens(mut input: &str) -> Result<Vec<String>, String> {
    let mut result = Vec::new();
    loop {
        input = input.trim_start();
        if input.is_empty() {
            return Ok(result);
        }
        if input.starts_with('"') {
            let mut reader = serde_json::Deserializer::from_str(input).into_iter::<String>();
            let token = reader.next().ok_or(INVALID)?.map_err(|_| INVALID)?;
            input = &input[reader.byte_offset()..];
            if !input.is_empty() && !input.starts_with(char::is_whitespace) {
                return Err(INVALID.into());
            }
            result.push(token);
        } else {
            let end = input.find(char::is_whitespace).unwrap_or(input.len());
            result.push(input[..end].to_owned());
            input = &input[end..];
        }
    }
}

impl Filter {
    pub(crate) fn saved(text: Option<&str>) -> Result<Self, String> {
        match text {
            None => Ok(Self::All),
            Some(s) if s.starts_with(PREFIX) => Self::parse(&s[PREFIX.len_utf8()..], true),
            Some(s) => Ok(Self::Literal(Arc::from(s))),
        }
    }
    pub(crate) fn parse(text: &str, allow_or: bool) -> Result<Self, String> {
        let expression = text.trim().to_lowercase();
        if expression.is_empty()
            || expression.chars().count() > 511
            || expression.chars().any(char::is_control)
        {
            return Err(INVALID.into());
        }
        let parts = tokens(&expression)?;
        let mut group = Vec::new();
        let mut groups = Vec::new();
        let mut it = parts.iter();
        loop {
            let field = it.next().ok_or(INVALID)?;
            let op = it.next().ok_or(INVALID)?;
            let value = it.next().ok_or(INVALID)?;
            group.push(Clause::parse(field, op, value)?);
            match it.next().map(String::as_str) {
                None => break,
                Some("and") => (),
                Some("or") if allow_or => groups.push(std::mem::take(&mut group)),
                _ => return Err(INVALID.into()),
            }
        }
        groups.push(group);
        Ok(Self::Rules(Arc::new(Rules { expression, groups })))
    }
    pub(crate) fn expression(&self) -> &str {
        match self {
            Self::All => "",
            Self::Literal(text) => text,
            Self::Rules(rules) => &rules.expression,
        }
    }
    pub(super) fn indexed_literal(&self) -> &str {
        if let Self::Literal(text) = self {
            text
        } else {
            ""
        }
    }
    pub(super) fn matches(&self, record: &SearchRecord) -> bool {
        match self {
            Self::All => true,
            Self::Literal(text) => record.matches(text),
            Self::Rules(rules) => rules
                .groups
                .iter()
                .any(|g| g.iter().all(|c| c.matches(record))),
        }
    }
}
