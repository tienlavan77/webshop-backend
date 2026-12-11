//! Bounded, non-executing PHP serialization parser for WordPress role metadata.
//! Phân tích PHP serialized có giới hạn; không hỗ trợ object/reference hay thực thi PHP.

use std::collections::BTreeMap;

#[derive(Debug, PartialEq)]
pub(crate) enum Value {
    Text(String),
    Bool(bool),
    Array(BTreeMap<String, Value>),
}

/// Parse a complete bounded PHP array, rejecting objects, duplicate keys and trailing bytes.
/// Đọc hết mảng PHP với giới hạn kích thước/độ sâu, từ chối object và khóa trùng.
pub(crate) fn parse(text: &str) -> Result<Value, String> {
    if text.len() > 1_048_576 {
        return Err("serialized payload exceeds 1 MiB".into());
    }
    let mut parser = Parser {
        bytes: text.as_bytes(),
        offset: 0,
    };
    let result = parser.value(0)?;
    if parser.offset != parser.bytes.len() {
        return Err("trailing serialized bytes".into());
    }
    Ok(result)
}

/// Extract a map of boolean permissions without flattening unsupported types.
/// Chỉ chấp nhận capability boolean; không ép kiểu giá trị quyền khác.
pub(crate) fn booleans(text: &str) -> Result<BTreeMap<String, bool>, String> {
    let Value::Array(entries) = parse(text)? else {
        return Err("expected capability array".into());
    };
    entries
        .into_iter()
        .map(|(key, value)| match value {
            Value::Bool(value) => Ok((key, value)),
            _ => Err("expected boolean capability".into()),
        })
        .collect()
}

/// Extract the discovered WordPress role registry and validate its permission definitions.
/// Đọc danh mục role WordPress đã khai báo, không đoán role theo tên capability.
pub(crate) fn registry(text: &str) -> Result<BTreeMap<String, String>, String> {
    let Value::Array(entries) = parse(text)? else {
        return Err("expected role registry array".into());
    };
    let mut roles = BTreeMap::new();
    for (key, definition) in entries {
        let Value::Array(mut definition) = definition else {
            return Err("invalid role definition".into());
        };
        let Some(Value::Text(name)) = definition.remove("name") else {
            return Err("role name missing".into());
        };
        let Some(Value::Array(capabilities)) = definition.remove("capabilities") else {
            return Err("role capabilities missing".into());
        };
        if !definition.is_empty()
            || capabilities
                .values()
                .any(|value| !matches!(value, Value::Bool(_)))
        {
            return Err("unsupported role definition".into());
        }
        roles.insert(key, name);
    }
    Ok(roles)
}

struct Parser<'a> {
    bytes: &'a [u8],
    offset: usize,
}

impl Parser<'_> {
    /// Consume one expected delimiter without indexing past the input.
    /// Kiểm tra dấu phân cách và giữ truy cập trong giới hạn dữ liệu.
    fn byte(&mut self, expected: u8) -> Result<(), String> {
        if self.bytes.get(self.offset) != Some(&expected) {
            return Err(format!("invalid delimiter at byte {}", self.offset));
        }
        self.offset += 1;
        Ok(())
    }

    /// Read a checked serialized size/count.
    /// Đọc độ dài có kiểm tra tràn số.
    fn number(&mut self) -> Result<usize, String> {
        let start = self.offset;
        while self.bytes.get(self.offset).is_some_and(u8::is_ascii_digit) {
            self.offset += 1;
        }
        let text =
            std::str::from_utf8(&self.bytes[start..self.offset]).map_err(|_| "invalid length")?;
        text.parse()
            .map_err(|_| "invalid or overflowing length".into())
    }

    /// Decode a byte-counted UTF-8 string without evaluating serialized content.
    /// Giữ đúng độ dài byte của chuỗi UTF-8 và không thực thi dữ liệu.
    fn string(&mut self) -> Result<String, String> {
        self.byte(b's')?;
        self.byte(b':')?;
        let length = self.number()?;
        self.byte(b':')?;
        self.byte(b'"')?;
        let end = self.offset.checked_add(length).ok_or("length overflow")?;
        let bytes = self
            .bytes
            .get(self.offset..end)
            .ok_or("string exceeds input")?;
        let text = std::str::from_utf8(bytes)
            .map_err(|_| "invalid UTF-8")?
            .to_owned();
        self.offset = end;
        self.byte(b'"')?;
        self.byte(b';')?;
        Ok(text)
    }

    /// Decode only the scalar/array types used in role definitions within strict bounds.
    /// Chỉ đọc string/boolean/array dùng cho role; từ chối object, reference và đệ quy sâu.
    fn value(&mut self, depth: usize) -> Result<Value, String> {
        if depth > 8 {
            return Err("serialized nesting exceeds eight levels".into());
        }
        match self.bytes.get(self.offset) {
            Some(b's') => Ok(Value::Text(self.string()?)),
            Some(b'i') | Some(b'd') => {
                self.offset += 1;
                self.byte(b':')?;
                let start = self.offset;
                while self.bytes.get(self.offset).is_some_and(|b| *b != b';') {
                    self.offset += 1;
                }
                let value = std::str::from_utf8(&self.bytes[start..self.offset])
                    .map_err(|_| "invalid numeric UTF-8")?
                    .to_owned();
                if value.is_empty()
                    || !value
                        .bytes()
                        .all(|b| b.is_ascii_digit() || b == b'-' || b == b'.')
                {
                    return Err("unsupported serialized numeric format".into());
                }
                self.byte(b';')?;
                Ok(Value::Text(value))
            }
            Some(b'b') => {
                self.byte(b'b')?;
                self.byte(b':')?;
                let value = match self.bytes.get(self.offset) {
                    Some(b'0') => false,
                    Some(b'1') => true,
                    _ => return Err("invalid boolean".into()),
                };
                self.offset += 1;
                self.byte(b';')?;
                Ok(Value::Bool(value))
            }
            Some(b'a') => {
                self.byte(b'a')?;
                self.byte(b':')?;
                let count = self.number()?;
                if count > 10_000 {
                    return Err("serialized map exceeds 10000 entries".into());
                }
                self.byte(b':')?;
                self.byte(b'{')?;
                let mut entries = BTreeMap::new();
                for _ in 0..count {
                    let key = match self.value(depth + 1)? {
                        Value::Text(key) => key,
                        _ => return Err("invalid serialized array key".into()),
                    };
                    let value = self.value(depth + 1)?;
                    if entries.insert(key, value).is_some() {
                        return Err("duplicate serialized key".into());
                    }
                }
                self.byte(b'}')?;
                Ok(Value::Array(entries))
            }
            _ => Err("unsupported serialized type (objects/references forbidden)".into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Accept byte-counted Unicode strings and boolean capability denies.
    /// Kiểm tra chuỗi Unicode theo byte và quyền bị từ chối.
    #[test]
    fn parses_bools_and_unicode() {
        assert_eq!(
            booleans("a:1:{s:2:\"é\";b:0;}").unwrap().get("é"),
            Some(&false)
        );
    }

    /// Reject malformed, ambiguous and executable PHP forms.
    /// Từ chối dữ liệu hỏng, khóa trùng và payload object.
    #[test]
    fn rejects_unsafe_or_ambiguous_values() {
        for text in [
            "O:1:\"X\":0:{}",
            "a:1:{s:1:\"a\";R:1;}",
            "a:0:{}x",
            "a:2:{s:1:\"x\";b:0;s:1:\"x\";b:1;}",
            "a:999999:{}",
            "a:1:{s:999999:\"x\";b:1;}",
        ] {
            assert!(parse(text).is_err());
        }
    }
}
