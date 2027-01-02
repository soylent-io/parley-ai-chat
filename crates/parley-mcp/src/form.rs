//! Forms that servers ask the user to fill in: what Parley can show of their schema,
//! and whether the values fit it.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Map, Number, Value};
use url::Url;

const MAX_FIELDS: usize = 50;
/// Of all fields together.
const MAX_OPTIONS: usize = 1000;
/// Of all texts together, in bytes.
const MAX_TEXT: usize = 100 * 1024;
/// Without letters' case and other characters.
const SENSITIVE: [&str; 5] = ["password", "token", "secret", "apikey", "card"];

#[derive(Debug, Clone, PartialEq)]
pub struct FormSpec {
    pub fields: Vec<Field>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Field {
    pub name: String,
    /// For the user.
    pub title: String,
    pub description: Option<String>,
    pub is_required: bool,
    /// It seems to ask for something nobody should enter.
    pub is_sensitive: bool,
    pub kind: FieldKind,
    default: FieldValue,
}

#[derive(Debug, Clone, PartialEq)]
pub enum FieldKind {
    Text {
        /// In characters.
        min: Option<u64>,
        max: Option<u64>,
        format: Option<Format>,
    },
    Number {
        is_integer: bool,
        min: Option<f64>,
        max: Option<f64>,
    },
    Switch,
    One(Vec<Choice>),
    Many {
        options: Vec<Choice>,
        min: Option<u64>,
        max: Option<u64>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    Email,
    Uri,
    Date,
    DateTime,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Choice {
    pub value: String,
    /// For the user.
    pub title: String,
}

/// What the user entered; of the variant that belongs to the kind of the field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FieldValue {
    /// Also of numbers.
    Text(String),
    Switch(bool),
    /// An index of the options.
    One(Option<usize>),
    Many(BTreeSet<usize>),
}

/// Parley cannot show a form for the schema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unsupported;

/// What is wrong with the field at each index; for the user.
pub type FieldErrors = BTreeMap<usize, String>;

const REQUIRED: &str = "Required";

impl FormSpec {
    /// With the defaults of the server.
    pub fn values(&self) -> Vec<FieldValue> {
        self.fields.iter().map(|f| f.default.clone()).collect()
    }
}

impl Field {
    /// Of what the server wrote.
    fn text_size(&self) -> usize {
        let default = match &self.default {
            FieldValue::Text(text) => text.len(),
            _ => 0,
        };
        let options = self.kind.options().iter();
        let options = options.map(|option| option.value.len() + option.title.len());
        let description = self.description.as_ref().map_or(0, String::len);
        self.name.len() + self.title.len() + description + default + options.sum::<usize>()
    }
}

impl FieldKind {
    fn options(&self) -> &[Choice] {
        match self {
            Self::One(options) | Self::Many { options, .. } => options,
            _ => &[],
        }
    }
}

/// The form for a `requestedSchema`.
pub fn form_spec(schema: &Value) -> Result<FormSpec, Unsupported> {
    if schema["type"] != "object" {
        return Err(Unsupported);
    }
    let properties = schema["properties"].as_object().ok_or(Unsupported)?;
    if properties.len() > MAX_FIELDS {
        return Err(Unsupported);
    }
    let required: Vec<&str> = match schema.get("required") {
        Some(Value::Array(names)) => names.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    // Nobody could fill it in.
    if required.iter().any(|name| !properties.contains_key(*name)) {
        return Err(Unsupported);
    }
    let fields = properties.iter().map(|(name, schema)| {
        let text = |key: &str| {
            let text = schema[key].as_str().map(str::trim);
            text.filter(|text| !text.is_empty()).map(str::to_owned)
        };
        let title = text("title").unwrap_or_else(|| name.clone());
        let kind = field_kind(schema)?;
        Ok(Field {
            is_required: required.contains(&name.as_str()),
            is_sensitive: is_sensitive(name) || is_sensitive(&title),
            default: default_value(&kind, &schema["default"]),
            name: name.clone(),
            title,
            description: text("description"),
            kind,
        })
    });
    let fields = fields.collect::<Result<Vec<Field>, _>>()?;
    let options = || fields.iter().flat_map(|field| field.kind.options());
    let texts = fields.iter().map(Field::text_size);
    if options().count() > MAX_OPTIONS || texts.sum::<usize>() > MAX_TEXT {
        return Err(Unsupported);
    }
    Ok(FormSpec { fields })
}

fn is_sensitive(name: &str) -> bool {
    let letters = name.chars().filter(|c| c.is_alphanumeric());
    let letters: String = letters.flat_map(char::to_lowercase).collect();
    SENSITIVE.iter().any(|word| letters.contains(word))
}

fn field_kind(schema: &Value) -> Result<FieldKind, Unsupported> {
    let count = |key: &str| schema[key].as_u64();
    match schema["type"].as_str() {
        Some("string") => {
            if let Some(options) = options(schema, "oneOf")? {
                return Ok(FieldKind::One(options));
            }
            let format = match schema["format"].as_str() {
                Some("email") => Some(Format::Email),
                Some("uri") => Some(Format::Uri),
                Some("date") => Some(Format::Date),
                Some("date-time") => Some(Format::DateTime),
                _ => None,
            };
            Ok(FieldKind::Text {
                min: count("minLength"),
                max: count("maxLength"),
                format,
            })
        }
        Some(number @ ("number" | "integer")) => Ok(FieldKind::Number {
            is_integer: number == "integer",
            min: schema["minimum"].as_f64(),
            max: schema["maximum"].as_f64(),
        }),
        Some("boolean") => Ok(FieldKind::Switch),
        Some("array") => Ok(FieldKind::Many {
            options: options(&schema["items"], "anyOf")?.ok_or(Unsupported)?,
            min: count("minItems"),
            max: count("maxItems"),
        }),
        _ => Err(Unsupported),
    }
}

/// `titled`: the keyword of a list with a `const` and a `title` each.
fn options(schema: &Value, titled: &str) -> Result<Option<Vec<Choice>>, Unsupported> {
    let options: Option<Vec<Choice>> = match (schema.get(titled), schema.get("enum")) {
        (Some(options), _) => options.as_array().and_then(|options| {
            let options = options.iter().map(|option| {
                let value = option["const"].as_str()?.to_owned();
                let title = option["title"].as_str().unwrap_or(&value).to_owned();
                Some(Choice { value, title })
            });
            options.collect()
        }),
        (None, Some(values)) => values.as_array().and_then(|values| {
            // How older servers name them.
            let names = &schema["enumNames"];
            let options = values.iter().enumerate().map(|(index, value)| {
                let value = value.as_str()?.to_owned();
                let title = names[index].as_str().unwrap_or(&value).to_owned();
                Some(Choice { value, title })
            });
            options.collect()
        }),
        (None, None) => return Ok(None),
    };
    match options {
        Some(options) if !options.is_empty() => Ok(Some(options)),
        _ => Err(Unsupported),
    }
}

/// An unusable default counts as none.
fn default_value(kind: &FieldKind, default: &Value) -> FieldValue {
    let index = |options: &[Choice], value: &Value| {
        let value = value.as_str()?;
        options.iter().position(|option| option.value == value)
    };
    match kind {
        FieldKind::Text { .. } => FieldValue::Text(default.as_str().unwrap_or_default().into()),
        FieldKind::Number { .. } => FieldValue::Text(match default {
            Value::Number(number) => number.to_string(),
            _ => String::new(),
        }),
        FieldKind::Switch => FieldValue::Switch(default.as_bool().unwrap_or_default()),
        FieldKind::One(options) => FieldValue::One(index(options, default)),
        FieldKind::Many { options, .. } => {
            let chosen = default.as_array().into_iter().flatten();
            FieldValue::Many(chosen.filter_map(|value| index(options, value)).collect())
        }
    }
}

/// What the server gets. Fields that are not required may stay empty; the server gets
/// nothing for them.
pub fn validate(spec: &FormSpec, values: &[FieldValue]) -> Result<Map<String, Value>, FieldErrors> {
    let mut content = Map::new();
    let mut errors = FieldErrors::new();
    for (index, field) in spec.fields.iter().enumerate() {
        let value = values.get(index).unwrap_or(&field.default);
        match checked(field, value) {
            Ok(Some(value)) => {
                content.insert(field.name.clone(), value);
            }
            Ok(None) if field.is_required => {
                errors.insert(index, REQUIRED.into());
            }
            Ok(None) => {}
            Err(error) => {
                errors.insert(index, error);
            }
        }
    }
    if errors.is_empty() {
        Ok(content)
    } else {
        Err(errors)
    }
}

/// `None`: nothing was entered.
fn checked(field: &Field, value: &FieldValue) -> Result<Option<Value>, String> {
    match (&field.kind, value) {
        (FieldKind::Text { min, max, format }, FieldValue::Text(text)) => {
            if text.is_empty() {
                return Ok(None);
            }
            let length = text.chars().count() as u64;
            in_bounds(length, *min, *max, "character")?;
            if let Some(error) = format.and_then(|format| format.error(text)) {
                return Err(error.into());
            }
            Ok(Some(text.as_str().into()))
        }
        (
            FieldKind::Number {
                is_integer,
                min,
                max,
            },
            FieldValue::Text(text),
        ) => {
            let text = text.trim();
            if text.is_empty() {
                return Ok(None);
            }
            let whole = text.parse::<i64>().ok();
            let number = if *is_integer {
                whole.ok_or("Enter a whole number")?.into()
            } else {
                let number = text.parse().ok().and_then(Number::from_f64);
                let number = whole.map(Number::from).or(number);
                number.ok_or("Enter a number")?
            };
            let size = number.as_f64().unwrap_or_default();
            if let Some(min) = min.filter(|min| size < *min) {
                return Err(format!("Must be at least {min}"));
            }
            if let Some(max) = max.filter(|max| size > *max) {
                return Err(format!("Must be at most {max}"));
            }
            Ok(Some(Value::Number(number)))
        }
        (FieldKind::Switch, FieldValue::Switch(is_on)) => Ok(Some((*is_on).into())),
        (FieldKind::One(options), FieldValue::One(chosen)) => {
            let chosen = chosen.and_then(|index| options.get(index));
            Ok(chosen.map(|option| option.value.as_str().into()))
        }
        (FieldKind::Many { options, min, max }, FieldValue::Many(chosen)) => {
            if chosen.is_empty() && !field.is_required {
                return Ok(None);
            }
            in_bounds(chosen.len() as u64, *min, *max, "item")?;
            let chosen = chosen.iter().filter_map(|index| options.get(*index));
            let chosen = chosen.map(|option| Value::from(option.value.as_str()));
            Ok(Some(chosen.collect()))
        }
        _ => Ok(None),
    }
}

fn in_bounds(count: u64, min: Option<u64>, max: Option<u64>, what: &str) -> Result<(), String> {
    let named = |count: u64| format!("{count} {what}{}", if count == 1 { "" } else { "s" });
    if let Some(min) = min.filter(|min| count < *min) {
        return Err(format!("At least {}", named(min)));
    }
    if let Some(max) = max.filter(|max| count > *max) {
        return Err(format!("At most {}", named(max)));
    }
    Ok(())
}

impl Format {
    fn error(self, text: &str) -> Option<&'static str> {
        let (is_valid, error) = match self {
            Self::Email => (is_email(text), "Enter an email address"),
            Self::Uri => (
                Url::parse(text).is_ok() && !text.contains(char::is_whitespace),
                "Enter a complete address such as https://example.com",
            ),
            Self::Date => (is_date(text), "Enter a date as YYYY-MM-DD"),
            Self::DateTime => (
                text.parse::<jiff::Timestamp>().is_ok(),
                "Enter a time such as 2026-01-31T15:30:00Z",
            ),
        };
        (!is_valid).then_some(error)
    }
}

fn is_email(text: &str) -> bool {
    text.rsplit_once('@').is_some_and(|(name, host)| {
        !name.is_empty()
            && !text.contains(char::is_whitespace)
            && !name.contains('@')
            && host.split('.').all(|label| !label.is_empty())
    })
}

fn is_date(text: &str) -> bool {
    // `jiff` also reads other ways to write it.
    text.len() == "YYYY-MM-DD".len() && jiff::civil::Date::strptime("%Y-%m-%d", text).is_ok()
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn large_forms_are_unsupported() {
        let form = |fields: usize, schema: Value| {
            let properties = (0..fields).map(|index| (format!("f{index}"), schema.clone()));
            let properties: Map<String, Value> = properties.collect();
            form_spec(&json!({"type": "object", "properties": properties}))
        };
        let list = |options: usize| {
            let options: Vec<_> = (0..options).map(|index| index.to_string()).collect();
            json!({"type": "array", "items": {"enum": options}})
        };
        let text = |key: &str, size: usize| json!({"type": "string", key: "x".repeat(size)});
        assert!(form(50, text("title", 1000)).is_ok());
        assert!(form(2, list(500)).is_ok());
        for (fields, schema) in [
            (51, text("title", 1)),
            (2, list(501)),
            (1, text("title", 200_000)),
            (1, text("description", 200_000)),
            (1, text("default", 200_000)),
            (2, text("title", 60_000)),
            (1, json!({"type": "string", "enum": ["x".repeat(200_000)]})),
        ] {
            assert_eq!(form(fields, schema), Err(Unsupported), "{fields}");
        }
    }

    fn field(schema: &Value, is_required: bool) -> Result<FormSpec, Unsupported> {
        let required = if is_required { vec!["a"] } else { vec![] };
        form_spec(&json!({
            "type": "object",
            "properties": {"a": schema},
            "required": required,
        }))
    }

    /// The value the server gets, `null` if none, else the error.
    fn result(schema: &Value, is_required: bool, value: FieldValue) -> Result<Value, String> {
        let spec = field(schema, is_required).unwrap();
        match validate(&spec, &[value]) {
            Ok(mut content) => Ok(content.remove("a").unwrap_or_default()),
            Err(mut errors) => Err(errors.remove(&0).unwrap()),
        }
    }

    #[test]
    fn texts_and_numbers() {
        let uri = "Enter a complete address such as https://example.com";
        let time = "Enter a time such as 2026-01-31T15:30:00Z";
        let (whole, date) = ("Enter a whole number", "Enter a date as YYYY-MM-DD");
        let text = json!({"type": "string", "minLength": 2, "maxLength": 3});
        let format = |format: &str| json!({"type": "string", "format": format});
        let integer = json!({"type": "integer", "minimum": 1, "maximum": 9});
        let number = json!({"type": "number", "minimum": -0.5, "maximum": 1e3});
        for (schema, input, expected) in [
            (&text, "äö", Ok(json!("äö"))),
            (&text, "ä", Err("At least 2 characters")),
            (&text, "äöüß", Err("At most 3 characters")),
            (&text, "", Ok(Value::Null)),
            (
                &format("email"),
                "me@example.com",
                Ok(json!("me@example.com")),
            ),
            (&format("email"), "foo", Err("Enter an email address")),
            (&format("email"), "a b@c", Err("Enter an email address")),
            (&format("email"), "@c", Err("Enter an email address")),
            (&format("email"), "a@c..d", Err("Enter an email address")),
            (&format("uri"), "https://a/b", Ok(json!("https://a/b"))),
            (&format("uri"), "example.com", Err(uri)),
            (&format("date"), "2026-02-28", Ok(json!("2026-02-28"))),
            (&format("date"), "2026-02-30", Err(date)),
            (&format("date"), "20260228", Err(date)),
            (
                &format("date-time"),
                "2026-02-28T10:00:00+01:00",
                Ok(json!("2026-02-28T10:00:00+01:00")),
            ),
            (&format("date-time"), "2026-02-28", Err(time)),
            (&format("unknown"), "x", Ok(json!("x"))),
            (&integer, " 7 ", Ok(json!(7))),
            (&integer, "1.5", Err(whole)),
            (&integer, "0", Err("Must be at least 1")),
            (&integer, "10", Err("Must be at most 9")),
            (&number, "0.25", Ok(json!(0.25))),
            (&number, "3", Ok(json!(3))),
            (&number, "-1", Err("Must be at least -0.5")),
            (&number, "1001", Err("Must be at most 1000")),
            (&number, "NaN", Err("Enter a number")),
            (&number, "inf", Err("Enter a number")),
            (&number, " ", Ok(Value::Null)),
        ] {
            let value = FieldValue::Text(input.into());
            let expected = expected.map_err(str::to_owned);
            assert_eq!(result(schema, false, value), expected, "{schema} {input:?}");
        }
        let empty = FieldValue::Text(String::new());
        assert_eq!(result(&text, true, empty), Err(REQUIRED.into()));
    }

    #[test]
    fn choices() {
        let plain = json!({"type": "string", "enum": ["low", "high"]});
        let titled = json!({"type": "string", "oneOf": [
            {"const": "low", "title": "Low"}, {"const": "high", "title": "High"},
        ]});
        let older = json!({"type": "string", "enum": ["low"], "enumNames": ["Low"]});
        for (schema, title) in [(&plain, "low"), (&titled, "Low"), (&older, "Low")] {
            let spec = field(schema, true).unwrap();
            let FieldKind::One(options) = &spec.fields[0].kind else {
                panic!("{spec:?}");
            };
            assert_eq!(options[0].title, title);
            let chosen = |index| result(schema, true, FieldValue::One(index));
            assert_eq!(chosen(Some(0)), Ok(json!("low")));
            assert_eq!(chosen(None), Err(REQUIRED.into()));
        }

        let many = json!({
            "type": "array",
            "items": {"enum": ["a", "b", "c"]},
            "minItems": 1,
            "maxItems": 2,
        });
        let chosen = |is_required, chosen: &[usize]| {
            let value = FieldValue::Many(chosen.iter().copied().collect());
            result(&many, is_required, value)
        };
        assert_eq!(chosen(true, &[2, 0]), Ok(json!(["a", "c"])));
        assert_eq!(chosen(true, &[]), Err("At least 1 item".into()));
        assert_eq!(chosen(false, &[]), Ok(Value::Null));
        assert_eq!(chosen(true, &[0, 1, 2]), Err("At most 2 items".into()));
        let titled = json!({"type": "array", "items": {"anyOf": [{"const": "a", "title": "A"}]}});
        let value = FieldValue::Many([0].into());
        assert_eq!(result(&titled, true, value), Ok(json!(["a"])));
        let switch = json!({"type": "boolean"});
        let value = FieldValue::Switch(false);
        assert_eq!(result(&switch, true, value), Ok(json!(false)));
    }

    #[test]
    fn defaults_order_and_notes() {
        let spec = form_spec(&json!({
            "type": "object",
            "properties": {
                "z": {"type": "string", "default": "x", "title": "Zed", "description": "d"},
                "n": {"type": "integer", "default": 3},
                "b": {"type": "boolean", "default": true},
                "one": {"type": "string", "enum": ["p", "q"], "default": "q"},
                "many": {"type": "array", "items": {"enum": ["p", "q"]}, "default": ["q", "?"]},
                "odd": {"type": "integer", "default": "three"},
                "apiKey": {"type": "string"},
                "k": {"type": "string", "title": "Credit card"},
            },
            "required": ["z"],
        }));
        let spec = spec.unwrap();
        let names: Vec<_> = spec.fields.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["z", "n", "b", "one", "many", "odd", "apiKey", "k"]);
        assert_eq!(spec.fields[0].title, "Zed");
        assert_eq!(spec.fields[0].description.as_deref(), Some("d"));
        let required: Vec<_> = spec.fields.iter().map(|f| f.is_required).collect();
        assert_eq!(required.iter().filter(|is| **is).count(), 1);
        let sensitive = spec.fields.iter().filter(|f| f.is_sensitive);
        let sensitive: Vec<_> = sensitive.map(|f| f.name.as_str()).collect();
        assert_eq!(sensitive, ["apiKey", "k"]);
        let content = validate(&spec, &spec.values()).unwrap();
        let expected = json!({"z": "x", "n": 3, "b": true, "one": "q", "many": ["q"]});
        assert_eq!(Value::Object(content), expected);
    }

    #[test]
    fn other_schemas_are_unsupported() {
        for schema in [
            json!({"type": "object", "properties": {}}),
            json!({"type": "array", "items": {"type": "string"}}),
            json!({"type": "array"}),
            json!({"type": ["string", "null"]}),
            json!({"type": "string", "enum": []}),
            json!({"type": "string", "enum": [1]}),
            json!({"type": "string", "oneOf": [{"title": "no value"}]}),
            json!({"$ref": "#/$defs/a"}),
            json!(true),
        ] {
            assert_eq!(field(&schema, false), Err(Unsupported), "{schema}");
        }
        for schema in [
            json!({}),
            json!({"type": "string"}),
            json!({"type": "object"}),
            json!({"type": "object", "properties": {}, "required": ["a"]}),
        ] {
            assert_eq!(form_spec(&schema), Err(Unsupported), "{schema}");
        }
        let empty = json!({"type": "object", "properties": {}});
        assert_eq!(validate(&form_spec(&empty).unwrap(), &[]), Ok(Map::new()));
    }
}
