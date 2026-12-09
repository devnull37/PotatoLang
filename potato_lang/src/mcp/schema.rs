//! Validation of the JSON Schema vocabulary used by the MCP input schemas.
use super::json::Json;

pub(crate) fn validate(value: &Json, schema: &Json) -> Result<(), String> {
    if let Some(expected) = schema.get("const") {
        if value != expected { return Err("unexpected constant value".into()); }
    }
    if let Some(options) = schema.get("enum").and_then(Json::array) {
        if !options.contains(value) { return Err("value is outside the declared enum".into()); }
    }
    if let Some(kind) = schema.get("type") {
        let matches = |kind: &str| match (kind, value) {
            ("object", Json::Object(_)) | ("array", Json::Array(_)) | ("string", Json::String(_)) |
            ("boolean", Json::Bool(_)) | ("null", Json::Null) | ("number", Json::Number(_)) => true,
            ("integer", Json::Number(n)) => n.parse::<f64>().is_ok_and(|n| n.is_finite() && n.fract() == 0.),
            _ => false,
        };
        let good = kind.text().is_some_and(matches) || kind.array().is_some_and(|ks| ks.iter().any(|k| k.text().is_some_and(matches)));
        if !good { return Err(format!("expected {}", kind.dump())); }
    }
    if let Json::Object(object) = value {
        if let Some(required) = schema.get("required").and_then(Json::array) {
            for key in required.iter().filter_map(Json::text) {
                if !object.contains_key(key) { return Err(format!("missing `{key}`")); }
            }
        }
        let properties = schema.get("properties").and_then(|p| p.object().ok());
        for (key, value) in object {
            if let Some(property) = properties.and_then(|p| p.get(key)) {
                validate(value, property).map_err(|e| format!("{key}: {e}"))?;
            } else if schema.get("additionalProperties") == Some(&Json::Bool(false)) {
                return Err(format!("unknown argument `{key}`"));
            }
        }
    }
    if let Json::Array(values) = value {
        if let Some(items) = schema.get("items") { for v in values { validate(v, items)?; } }
        if let Some(min) = number(schema.get("minItems")) {
            if (values.len() as f64) < min { return Err("array has too few items".into()); }
        }
    }
    if let Json::String(s) = value {
        let length = s.chars().count() as f64;
        if number(schema.get("minLength")).is_some_and(|n| length < n) || number(schema.get("maxLength")).is_some_and(|n| length > n) {
            return Err("string length is outside the declared bounds".into());
        }
    }
    if let Json::Number(n) = value {
        let n = n.parse::<f64>().map_err(|_| "invalid number")?;
        if !n.is_finite() { return Err("number must be finite".into()); }
        if number(schema.get("minimum")).is_some_and(|m| n < m) || number(schema.get("maximum")).is_some_and(|m| n > m) || number(schema.get("exclusiveMinimum")).is_some_and(|m| n <= m) {
            return Err("number is outside the declared bounds".into());
        }
    }
    if let Some(branches) = schema.get("oneOf").and_then(Json::array) {
        if branches.iter().filter(|s| validate(value, s).is_ok()).count() != 1 { return Err("provide exactly one of the declared alternatives".into()); }
    }
    if let Some(branches) = schema.get("anyOf").and_then(Json::array) {
        if !branches.iter().any(|s| validate(value, s).is_ok()) { return Err("no declared alternative matches".into()); }
    }
    if let Some(forbidden) = schema.get("not") {
        if validate(value, forbidden).is_ok() { return Err("arguments match a forbidden combination".into()); }
    }
    Ok(())
}
fn number(value: Option<&Json>) -> Option<f64> {
    if let Some(Json::Number(n)) = value { n.parse().ok() } else { None }
}
