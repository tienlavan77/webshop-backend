//! Exact decimal validation for immutable order money and quantities.
//! Kiểm tra số thập phân chính xác cho tiền và số lượng đơn hàng.
use serde::{Deserialize, Serialize};

/// Fixed four-decimal amount, checked against DECIMAL(19,4).
/// Số có bốn chữ số thập phân, kiểm tra giới hạn DECIMAL(19,4).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Amount(pub i64);

impl Amount {
    /// Parse decimal text without floating point or silent rounding.
    /// Đọc decimal không dùng số thực và không làm tròn âm thầm.
    pub fn parse(value: &str) -> Result<Self, String> {
        let value = value.trim();
        let (negative, digits) = match value.strip_prefix('-') {
            Some(rest) => (true, rest),
            None => (false, value),
        };
        let mut parts = digits.split('.');
        let integer = parts.next().ok_or("missing decimal")?;
        let fraction = parts.next().unwrap_or("");
        if integer.is_empty()
            || !integer.bytes().all(|c| c.is_ascii_digit())
            || !fraction.bytes().all(|c| c.is_ascii_digit())
            || parts.next().is_some()
            || fraction
                .get(4..)
                .is_some_and(|s| s.bytes().any(|c| c != b'0'))
        {
            return Err("invalid decimal or unsupported precision".into());
        }
        let frac = &fraction[..fraction.len().min(4)];
        let number = integer
            .parse::<i64>()
            .map_err(|_| "decimal overflow")?
            .checked_mul(10_000)
            .and_then(|n| {
                n.checked_add(
                    frac.parse::<i64>().unwrap_or(0) * 10_i64.pow((4 - frac.len()) as u32),
                )
            })
            .ok_or("decimal overflow")?;
        Ok(Self(if negative { -number } else { number }))
    }

    /// Return canonical decimal text for binding to MariaDB.
    /// Chuỗi decimal chuẩn để bind vào MariaDB.
    pub fn text(self) -> String {
        let number = i128::from(self.0);
        format!(
            "{}{}.{:04}",
            if number < 0 { "-" } else { "" },
            number.abs() / 10_000,
            number.abs() % 10_000
        )
    }

    /// Add amounts with checked arithmetic.
    /// Cộng tiền có kiểm tra tràn.
    pub fn add(self, other: Self) -> Result<Self, String> {
        self.0
            .checked_add(other.0)
            .map(Self)
            .ok_or("amount overflow".into())
    }

    /// Subtract amounts with checked arithmetic.
    /// Trừ tiền có kiểm tra tràn.
    pub fn sub(self, other: Self) -> Result<Self, String> {
        self.0
            .checked_sub(other.0)
            .map(Self)
            .ok_or("amount overflow".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Preserve decimal precision and refuse lossy values.
    /// Giữ độ chính xác decimal và từ chối dữ liệu mất độ chính xác.
    #[test]
    fn exact_money() {
        assert_eq!(
            Amount::parse("0.1")
                .unwrap()
                .add(Amount::parse("0.2").unwrap())
                .unwrap()
                .text(),
            "0.3000"
        );
        assert_eq!(Amount::parse("-12.34000").unwrap().text(), "-12.3400");
        for bad in ["", "NaN", "1e5", "1.00001", "1.2.3", "999999999999999999"] {
            assert!(Amount::parse(bad).is_err(), "{bad}");
        }
    }
}
