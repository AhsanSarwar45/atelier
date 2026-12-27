//! Whether an answer matches the JSON Schema it was asked for.
//!
//! Not every provider checks its own answer. Only the keywords Atelier's
//! requests use are known; a schema with another one is refused instead of
//! checked in part.

use serde_json::Value;

/// Keywords that describe and do not restrict.
const NOTES: [&str; 5] = ["$schema", "title", "description", "default", "examples"];

/// Where `value` does not match `schema`, or `Ok`.
pub(super) fn check(schema: &Value, value: &Value) -> Result<(), String> {
    check_at(schema, value, "the answer")
}

fn check_at(schema: &Value, value: &Value, at: &str) -> Result<(), String> {
    let Some(schema) = schema.as_object() else { return Ok(()) };
    let limit = |rule: &Value| rule.as_f64().unwrap_or_default();
    let not = |what: String| Err(format!("{at} {what}"));
    for (keyword, rule) in schema {
        match keyword.as_str() {
            "type" => {
                let one = rule.as_str().into_iter();
                if !one.chain(rule.as_array().into_iter().flatten().filter_map(Value::as_str)).any(|kind| is(value, kind)) {
                    return not(format!("is not of type {rule}"));
                }
            }
            "enum" if !rule.as_array().is_some_and(|allowed| allowed.contains(value)) => return not(format!("is not one of {rule}")),
            "const" if rule != value => return not(format!("is not {rule}")),
            "enum" | "const" => {}
            "minimum" if value.as_f64().is_some_and(|number| number < limit(rule)) => return not(format!("is below {rule}")),
            "maximum" if value.as_f64().is_some_and(|number| number > limit(rule)) => return not(format!("is above {rule}")),
            "minLength" if value.as_str().is_some_and(|text| (text.chars().count() as f64) < limit(rule)) => {
                return not(format!("is shorter than {rule} characters"))
            }
            "maxLength" if value.as_str().is_some_and(|text| text.chars().count() as f64 > limit(rule)) => {
                return not(format!("is longer than {rule} characters"))
            }
            "minItems" if value.as_array().is_some_and(|items| (items.len() as f64) < limit(rule)) => return not(format!("has fewer than {rule} items")),
            "maxItems" if value.as_array().is_some_and(|items| items.len() as f64 > limit(rule)) => return not(format!("has more than {rule} items")),
            "minimum" | "maximum" | "minLength" | "maxLength" | "minItems" | "maxItems" => {}
            "required" => {
                if let Some(fields) = value.as_object() {
                    if let Some(missing) = rule.as_array().into_iter().flatten().filter_map(Value::as_str).find(|name| !fields.contains_key(*name)) {
                        return not(format!("has no \"{missing}\""));
                    }
                }
            }
            "properties" => {
                for (name, rule) in rule.as_object().into_iter().flatten() {
                    if let Some(field) = value.get(name) {
                        check_at(rule, field, &format!("{at}.{name}"))?;
                    }
                }
            }
            "additionalProperties" => {
                let known = schema.get("properties").and_then(Value::as_object);
                for (name, field) in value.as_object().into_iter().flatten().filter(|(name, _)| !known.is_some_and(|known| known.contains_key(*name))) {
                    if rule == &Value::Bool(false) {
                        return not(format!("has an unknown \"{name}\""));
                    }
                    check_at(rule, field, &format!("{at}.{name}"))?;
                }
            }
            "items" => {
                for (index, item) in value.as_array().into_iter().flatten().enumerate() {
                    check_at(rule, item, &format!("{at}[{index}]"))?;
                }
            }
            "anyOf" => {
                if !rule.as_array().into_iter().flatten().any(|one| check_at(one, value, at).is_ok()) {
                    return not("matches none of the allowed forms".into());
                }
            }
            known if NOTES.contains(&known) => {}
            unknown => return Err(format!("its schema uses \"{unknown}\", which is not checked")),
        }
    }
    Ok(())
}

fn is(value: &Value, kind: &str) -> bool {
    match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "number" => value.is_number(),
        "integer" => value.as_f64().is_some_and(|number| number.fract() == 0.0),
        "boolean" => value.is_boolean(),
        "null" => value.is_null(),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::check;
    use serde_json::json;

    #[test]
    fn an_answer_is_checked_to_its_innermost_part() {
        let schema = json!({"type": "object", "required": ["claims"], "additionalProperties": false, "properties": {
            "claims": {"type": "array", "maxItems": 2, "items": {"type": "object", "required": ["kind"], "properties": {
                "kind": {"enum": ["fact", "opinion"]}, "at": {"type": ["integer", "null"], "minimum": 0}}}}}});
        assert_eq!(check(&schema, &json!({"claims": [{"kind": "fact", "at": null}, {"kind": "opinion", "at": 3}]})), Ok(()));
        for (wrong, said) in [
            (json!([]), "is not of type"),
            (json!({}), "has no \"claims\""),
            (json!({"claims": [], "more": 1}), "unknown \"more\""),
            (json!({"claims": [{"kind": "guess"}]}), "claims[0].kind is not one of"),
            (json!({"claims": [{"kind": "fact", "at": -1}]}), "claims[0].at is below 0"),
            (json!({"claims": [{"kind": "fact", "at": 1.5}]}), "claims[0].at is not of type"),
            (json!({"claims": [{"kind": "fact"}, {"kind": "fact"}, {"kind": "fact"}]}), "more than 2 items"),
        ] {
            let found = check(&schema, &wrong).unwrap_err();
            assert!(found.contains(said), "{wrong}: {found}");
        }
    }

    #[test]
    fn a_keyword_that_is_not_checked_is_refused() {
        assert!(check(&json!({"pattern": "^a"}), &json!("b")).unwrap_err().contains("pattern"));
    }
}
