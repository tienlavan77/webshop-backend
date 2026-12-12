//! Catalog fixed-point validation tests reject rounding, exponents and oversized database amounts.
use super::api::decimal;

/// Currency and measurement input must fit exact schema precision without implicit coercion.
#[test]
fn decimal_contract_matches_schema() {
    for value in ["0", "123.4500", "999999999999999.9999"] {
        assert!(decimal(value, 4).is_ok(), "{value}");
    }
    for value in [
        "-1",
        "NaN",
        "1e3",
        "1.00001",
        "1000000000000000",
        "1.",
        ".1",
        " 1",
        "1..2",
    ] {
        assert!(decimal(value, 4).is_err(), "{value}");
    }
    assert!(decimal("1234567890123.123456", 6).is_ok());
    assert!(decimal("12345678901234.123456", 6).is_err());
}
