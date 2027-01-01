//! JSON Schemas of tools.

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
    }
}

/// What follows `to` in the reference, if it is to that or to something in it.
fn rest<'a>(reference: &'a str, to: &str) -> Option<&'a str> {
    let rest = reference.strip_prefix(to)?;
    (rest.is_empty() || rest.starts_with('/')).then_some(rest)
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
}
