//! Reviewed shop settings catalog, defaults and validators shared by HTTP, CLI and installation.
use serde_json::{Value, json};

/// One reviewed configuration key with public visibility and validation metadata.
#[derive(serde::Serialize)]
pub struct Definition {
    pub key: &'static str,
    pub group: &'static str,
    pub kind: &'static str,
    pub max_length: Option<usize>,
    pub choices: Vec<String>,
    pub default: Option<Value>,
    pub public: bool,
}

/// Build the release-bound catalog without reading runtime secrets.
pub fn definitions() -> Vec<Definition> {
    let mut keys = Vec::new();
    for (group, entries) in [
        (
            "website",
            vec![
                ("site.name", "string", 255, None),
                ("site.description", "string", 2000, Some(json!(""))),
                ("site.url", "string", 2000, None),
                ("site.logo_media_id", "media", 0, Some(Value::Null)),
            ],
        ),
        (
            "localization",
            vec![
                ("site.locale", "string", 20, Some(json!("vi"))),
                (
                    "site.timezone",
                    "string",
                    64,
                    Some(json!("Asia/Ho_Chi_Minh")),
                ),
            ],
        ),
        (
            "commerce",
            vec![
                ("shop.country", "string", 2, Some(json!("VN"))),
                ("shop.currency", "string", 3, Some(json!("VND"))),
                ("shop.number_of_decimals", "integer", 0, Some(json!(0))),
                (
                    "shop.currency_position",
                    "string",
                    20,
                    Some(json!("right_space")),
                ),
            ],
        ),
        (
            "units",
            vec![
                ("shop.weight_unit", "string", 2, Some(json!("kg"))),
                ("shop.dimension_unit", "string", 2, Some(json!("cm"))),
                ("shop.thousand_separator", "string", 1, Some(json!("."))),
                ("shop.decimal_separator", "string", 1, Some(json!(","))),
            ],
        ),
        (
            "contact",
            vec![
                ("shop.phone", "string", 40, Some(json!(""))),
                ("shop.email", "string", 254, Some(json!(""))),
                ("shop.address", "object", 0, Some(address("VN"))),
            ],
        ),
        (
            "identity",
            vec![
                ("site.favicon_media_id", "media", 0, Some(Value::Null)),
                ("shop.business_name", "string", 255, Some(json!(""))),
                ("shop.tax_code", "string", 50, Some(json!(""))),
            ],
        ),
        ("comments", vec![("comments.enabled", "boolean", 0, None)]),
    ] {
        for (key, kind, max, default) in entries {
            let choices = match key {
                "site.locale" => vec!["vi".into(), "en".into()],
                "shop.country" => countries(),
                "shop.currency" => serde_json::from_str(include_str!("data/currencies.json"))
                    .expect("embedded currency catalog"),
                "shop.currency_position" => ["left", "right", "left_space", "right_space"]
                    .map(String::from)
                    .to_vec(),
                "shop.thousand_separator" => [".", ",", " ", ""].map(String::from).to_vec(),
                "shop.decimal_separator" => [".", ","].map(String::from).to_vec(),
                "shop.weight_unit" => ["kg", "g", "lb", "oz"].map(String::from).to_vec(),
                "shop.dimension_unit" => ["mm", "cm", "m", "in", "yd"].map(String::from).to_vec(),
                _ => vec![],
            };
            keys.push(Definition {
                key,
                group,
                kind,
                max_length: (max > 0).then_some(max),
                choices,
                default,
                public: true,
            });
        }
    }
    keys
}

/// Read the embedded ISO country catalog, independent of host operating system files.
fn countries() -> Vec<String> {
    serde_json::from_str(include_str!("data/countries.json")).expect("embedded country catalog")
}

/// Construct an empty structured address using the effective shop country.
pub fn address(country: &str) -> Value {
    json!({"address_line":"", "address_line_2":"", "ward":"", "province":"", "country_code":country, "postal_code":""})
}

/// Validate and canonicalize one catalog value without touching the database.
pub fn validate(def: &Definition, value: &Value) -> Result<Value, String> {
    match def.kind {
        "integer" => {
            return value
                .as_u64()
                .filter(|n| *n <= 4)
                .map(|n| json!(n))
                .ok_or("Expected integer between 0 and 4".into());
        }
        "media" => {
            if value.is_null() {
                return Ok(Value::Null);
            }
            if let Some(id) = value
                .as_str()
                .and_then(|s| s.parse::<u64>().ok())
                .filter(|id| *id > 0)
            {
                return Ok(json!(id.to_string()));
            }
            return Err("Expected positive media ID string or null".into());
        }
        "boolean" => {
            return value
                .as_bool()
                .map(Value::Bool)
                .ok_or("Expected boolean".into());
        }
        "object" => {
            let obj = value.as_object().ok_or("Expected address object")?;
            let fields = [
                ("address_line", 500),
                ("address_line_2", 500),
                ("ward", 150),
                ("province", 150),
                ("country_code", 2),
                ("postal_code", 20),
            ];
            if obj.len() != fields.len() || fields.iter().any(|(key, _)| !obj.contains_key(*key)) {
                return Err("Address requires exactly address_line, address_line_2, ward, province, country_code, postal_code".into());
            }
            let mut result = serde_json::Map::new();
            for (key, max) in fields {
                let text = obj[key]
                    .as_str()
                    .ok_or_else(|| format!("{key}: expected string"))?
                    .trim();
                if text.chars().count() > max || text.chars().any(char::is_control) {
                    return Err(format!("{key}: invalid or too long"));
                }
                let text = if key == "country_code" {
                    text.to_ascii_uppercase()
                } else {
                    text.to_owned()
                };
                if key == "country_code" && !countries().contains(&text) {
                    return Err("Invalid address country".into());
                }
                result.insert(key.into(), json!(text));
            }
            return Ok(result.into());
        }
        _ => {}
    }
    // A literal space is a supported thousands separator, not surrounding whitespace to trim.
    let raw = value.as_str().ok_or("Expected string")?;
    let mut text = if def.key == "shop.thousand_separator" {
        raw.to_owned()
    } else {
        raw.trim().to_owned()
    };
    if text.chars().count() > def.max_length.unwrap_or(2000) || text.chars().any(char::is_control) {
        return Err("Invalid characters or excessive length".into());
    }
    if matches!(def.key, "shop.country" | "shop.currency") {
        text = text.to_ascii_uppercase();
    }
    if !def.choices.is_empty() && !def.choices.contains(&text) {
        return Err("Value is outside supported choices".into());
    }
    match def.key {
        "site.name" if text.is_empty() => return Err("Site name is required".into()),
        "site.url" => {
            let u = url::Url::parse(&text).map_err(|_| "Invalid site URL")?;
            if !matches!(u.scheme(), "http" | "https")
                || u.host_str().is_none()
                || !u.username().is_empty()
                || u.password().is_some()
            {
                return Err("Expected HTTP(S) URL without credentials".into());
            }
        }
        "site.timezone" => {
            text.parse::<chrono_tz::Tz>()
                .map_err(|_| "Invalid IANA timezone")?;
        }
        "shop.email" if !text.is_empty() => {
            let (local, domain) = text.rsplit_once('@').ok_or("Invalid email")?;
            if local.starts_with('.')
                || local.ends_with('.')
                || local.contains("..")
                || !local
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b".!#$%&'*+-/=?^_`{|}~".contains(&b))
                || local.is_empty()
                || local.len() > 64
                || local.contains('@')
                || text.chars().any(char::is_whitespace)
                || !domain.contains('.')
                || domain.split('.').any(|p| {
                    p.is_empty()
                        || p.starts_with('-')
                        || p.ends_with('-')
                        || !p.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                })
            {
                return Err("Invalid email".into());
            }
        }
        "shop.phone"
            if !text
                .chars()
                .all(|c| c.is_ascii_digit() || "+ ()-".contains(c)) =>
        {
            return Err("Invalid phone".into());
        }
        _ => {}
    }
    Ok(json!(text))
}
