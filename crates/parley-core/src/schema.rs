//! JSON Schemas of tools.

use std::borrow::Cow;

use percent_encoding::percent_decode_str;
use serde_json::{Map, Value};

const DEFINITIONS: &str = "$defs";

/// Something taken out of a schema.
#[derive(Debug, Clone)]
pub struct Removed {
    /// How the schema refers to it, such as `#/anyOf`.
    reference: String,
    schema: Value,
    /// Where it is within `schema`.
    within: String,
}

impl Removed {
    /// A keyword at the root with its value.
    pub fn keyword(name: &str, value: Value) -> Self {
        Self {
            reference: format!("#/{name}"),
            schema: Map::from_iter([(name.to_owned(), value)]).into(),
            within: format!("/{name}"),
        }
    }

    /// A property at the root.
    pub fn property(name: &str, schema: Value) -> Self {
        let name = name.replace('~', "~0").replace('/', "~1");
        Self {
            reference: format!("#/properties/{name}"),
            schema,
            within: String::new(),
        }
    }
}

/// Puts what the schema still refers to under `$defs`, so that no reference leads
/// nowhere.
pub fn keep_referenced(schema: &mut Value, mut removed: Vec<Removed>) {
    // What is put back may refer to others.
    while let Some(index) = removed.iter().position(|r| refers(schema, &r.reference)) {
        let part = removed.swap_remove(index);
        let Some(root) = schema.as_object_mut() else {
            return;
        };
        let definitions = root.entry(DEFINITIONS).or_insert_with(|| Map::new().into());
        let Some(definitions) = definitions.as_object_mut() else {
            return;
        };
        let mut number = 1;
        while definitions.contains_key(&format!("part_{number}")) {
            number += 1;
        }
        let name = format!("part_{number}");
        let to = format!("#/{DEFINITIONS}/{name}{}", part.within);
        definitions.insert(name, part.schema);
        redirect(schema, &part.reference, &to);
        for other in &mut removed {
            redirect(&mut other.schema, &part.reference, &to);
        }
    }
}

/// What a reference such as `#/$defs/a` leads to in the schema with this root.
pub fn referenced<'a>(root: &'a Value, reference: &str) -> Option<&'a Value> {
    root.pointer(&decoded(reference.strip_prefix('#')?))
}

/// References are parts of URLs: `$` may be `%24`.
fn decoded(reference: &str) -> Cow<'_, str> {
    percent_decode_str(reference).decode_utf8_lossy()
}

/// What follows `to` in the reference, if it is to that or to something in it.
fn rest<'a>(reference: &'a str, to: &str) -> Option<&'a str> {
    let depth = to.matches('/').count();
    let end = reference.match_indices('/').nth(depth);
    let (start, rest) = reference.split_at(end.map_or(reference.len(), |(end, _)| end));
    (decoded(start) == to).then_some(rest)
}

fn refers(value: &Value, to: &str) -> bool {
    match value {
        Value::Object(map) => map.iter().any(|(key, value)| match value {
            Value::String(text) if key == "$ref" => rest(text, to).is_some(),
            value => refers(value, to),
        }),
        Value::Array(items) => items.iter().any(|item| refers(item, to)),
        _ => false,
    }
}

fn redirect(value: &mut Value, from: &str, to: &str) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::String(text) if key == "$ref" => {
                        if let Some(rest) = rest(text, from) {
                            *text = format!("{to}{rest}");
                        }
                    }
                    value => redirect(value, from, to),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                redirect(item, from, to);
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn only_what_is_referred_to_is_kept() {
        let removed = || {
            vec![
                Removed::keyword(
                    "anyOf",
                    json!([{"items": {"$ref": "#/anyOf/0"}}, {"$ref": "#/properties/a~1b"}]),
                ),
                Removed::property("a/b", json!({"type": "string"})),
                Removed::property("$x", json!({})),
            ]
        };
        for (given, expected) in [
            // `#/anyOfX` is something else.
            (
                json!({"properties": {"q": {"$ref": "#/anyOfX"}}}),
                json!({"properties": {"q": {"$ref": "#/anyOfX"}}}),
            ),
            (
                json!({
                    "properties": {"q": {"$ref": "#/anyOf/0/items"}, "r": {"$ref": "#/$defs/part_1"}},
                    "$defs": {"part_1": {}},
                }),
                json!({
                    "properties": {
                        "q": {"$ref": "#/$defs/part_2/anyOf/0/items"},
                        "r": {"$ref": "#/$defs/part_1"},
                    },
                    "$defs": {
                        "part_1": {},
                        "part_2": {"anyOf": [
                            {"items": {"$ref": "#/$defs/part_2/anyOf/0"}},
                            {"$ref": "#/$defs/part_3"},
                        ]},
                        "part_3": {"type": "string"},
                    },
                }),
            ),
        ] {
            let mut schema = given;
            keep_referenced(&mut schema, removed());
            assert_eq!(schema, expected);
        }
    }

    #[test]
    fn removed_parts_may_refer_to_each_other() {
        let mut schema = json!({"properties": {
            "a": {"$ref": "#/properties/%24x"},
            "b": {"$ref": "#/properties/$y/items"},
        }});
        let removed = vec![
            Removed::property("$x", json!({"type": "string"})),
            Removed::property("$y", json!({"items": {"$ref": "#/properties/$x"}})),
        ];
        keep_referenced(&mut schema, removed);
        let expected = json!({
            "properties": {
                "a": {"$ref": "#/$defs/part_1"},
                "b": {"$ref": "#/$defs/part_2/items"},
            },
            "$defs": {
                "part_1": {"type": "string"},
                "part_2": {"items": {"$ref": "#/$defs/part_1"}},
            },
        });
        assert_eq!(schema, expected);
    }

    #[test]
    fn references_may_be_encoded() {
        let root = json!({"$defs": {"a b": 1, "50%": 2}});
        for (reference, expected) in [
            ("#/$defs/a b", Some(1)),
            ("#/%24defs/a%20b", Some(1)),
            ("#/$defs/50%25", Some(2)),
            ("#/$defs/c", None),
            ("other.json#/$defs/a b", None),
        ] {
            let found = referenced(&root, reference).and_then(Value::as_i64);
            assert_eq!(found, expected, "{reference}");
        }
        assert_eq!(rest("#/%24defs/a/b%25/c", "#/$defs/a"), Some("/b%25/c"));
        assert_eq!(rest("#/$defs/ab", "#/$defs/a"), None);
        assert_eq!(rest("#/$defs", "#/$defs/a"), None);
    }
}
