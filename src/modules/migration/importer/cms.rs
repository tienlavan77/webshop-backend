//! CMS shared metrics and timestamp helpers, with the record-isolated importer entry point.
//! Tiện ích nội dung/ngày giờ CMS và importer cô lập lỗi từng bài; không chuyển revision.
pub use super::cms_pipeline::{CmsReport, import_cms};
use super::common;
use chrono::{FixedOffset, NaiveDateTime, TimeZone};
use scraper::Html;
use std::collections::BTreeMap;

/// Hash exact excerpt/body and estimate reading at 200 whitespace-delimited words/minute.
/// Hash chính xác excerpt/body; ước tính đọc 200 từ cách nhau bằng khoảng trắng mỗi phút.
pub(super) fn content_metrics(excerpt: &str, body: &str) -> Result<(String, u32, u32), String> {
    let html = Html::parse_fragment(body);
    let mut text = String::new();
    for node in html.tree.nodes() {
        if let Some(value) = node.value().as_text() {
            let hidden = node.ancestors().any(|ancestor| {
                ancestor.value().as_element().is_some_and(|e| {
                    matches!(e.name(), "script" | "style" | "template" | "noscript")
                })
            });
            if !hidden {
                // A separator prevents adjacent block/inline nodes from merging words.
                text.push_str(value);
                text.push(' ');
            }
        }
    }
    let words = u32::try_from(
        text.split_whitespace()
            .filter(|w| w.chars().any(char::is_alphanumeric))
            .count(),
    )
    .map_err(|_| "content word count overflow")?;
    let seconds = u32::try_from((u64::from(words) * 60).div_ceil(200))
        .map_err(|_| "reading time overflow")?;
    Ok((
        common::fingerprint(&(excerpt, body, "html"))?,
        words,
        seconds,
    ))
}

/// Resolve zero/missing GMT from valid local time and WordPress timezone; never invent dates.
/// Chuyển GMT thiếu từ ngày local và múi giờ WP; không tự tạo ngày hay đoán DST.
pub(super) fn source_timestamp(
    gmt: Option<&str>,
    local: Option<&str>,
    options: &BTreeMap<String, String>,
) -> Result<(NaiveDateTime, bool), String> {
    let missing = |value: &str| value.is_empty() || value == "0000-00-00 00:00:00";
    let parse = |value: &str| {
        NaiveDateTime::parse_from_str(value, "%Y-%m-%d %H:%M:%S")
            .map_err(|_| "invalid source datetime".to_string())
    };
    if let Some(gmt) = gmt.filter(|v| !missing(v)) {
        return Ok((parse(gmt)?, false));
    }
    let local = parse(
        local
            .filter(|v| !missing(v))
            .ok_or("GMT and local datetime are both missing")?,
    )?;
    let name = options
        .get("timezone_string")
        .map(String::as_str)
        .unwrap_or("");
    let utc = if !name.is_empty() {
        let timezone: chrono_tz::Tz = name
            .parse()
            .map_err(|_| "invalid WordPress timezone_string")?;
        timezone
            .from_local_datetime(&local)
            .single()
            .ok_or("ambiguous/nonexistent local datetime in WordPress timezone")?
            .naive_utc()
    } else {
        let raw = options
            .get("gmt_offset")
            .ok_or("missing WordPress timezone settings")?;
        let hours: f64 = raw.parse().map_err(|_| "invalid WordPress gmt_offset")?;
        let seconds = hours * 3600.0;
        if !seconds.is_finite()
            || !(-43200.0..=50400.0).contains(&seconds)
            || seconds.fract().abs() > 0.000001
        {
            return Err("invalid WordPress gmt_offset".into());
        }
        let offset =
            FixedOffset::east_opt(seconds.round() as i32).ok_or("invalid WordPress offset")?;
        offset
            .from_local_datetime(&local)
            .single()
            .ok_or("local datetime overflow")?
            .naive_utc()
    };
    Ok((utc, true))
}

#[cfg(test)]
use super::cms_source::thumbnail;
#[cfg(test)]
use super::cms_target::{content_state, destination_slug};
#[cfg(test)]
mod tests {
    use super::*;

    /// Preserve valid slugs and safely import empty auto-draft/draft slugs without source edits.
    /// Giữ slug có sẵn và xử lý slug rỗng ổn định, không sửa dữ liệu nguồn.
    #[test]
    fn empty_wordpress_slug_policy() {
        assert_eq!(destination_slug("", "post", 4519).unwrap(), "wp-post-4519");
        assert_eq!(destination_slug("  ", "page", 42).unwrap(), "wp-page-42");
        assert_eq!(
            destination_slug("gioi-thieu", "page", 42).unwrap(),
            "gioi-thieu"
        );
        assert_eq!(
            destination_slug("", "post", 4519).unwrap(),
            destination_slug("", "post", 4519).unwrap()
        );
        assert_ne!(
            destination_slug("", "post", 4519).unwrap(),
            destination_slug("", "post", 4520).unwrap()
        );
        assert_eq!(
            destination_slug(&"a".repeat(256), "post", 1).unwrap(),
            "wp-post-1"
        );
        assert_eq!(content_state("auto-draft").unwrap(), ("draft", "public"));
    }

    /// Cover WordPress zero GMT, fixed/named zones, invalid dates and DST ambiguity.
    /// Kiểm tra GMT zero, múi giờ cố định/IANA, ngày sai và DST mơ hồ.
    #[test]
    fn wordpress_timestamp_policy() {
        let zero = Some("0000-00-00 00:00:00");
        let local = Some("2021-09-14 10:36:10");
        let mut options = BTreeMap::from([("gmt_offset".into(), "7".into())]);
        let expected =
            NaiveDateTime::parse_from_str("2021-09-14 03:36:10", "%Y-%m-%d %H:%M:%S").unwrap();
        assert_eq!(
            source_timestamp(zero, local, &options).unwrap(),
            (expected, true)
        );
        assert_eq!(
            source_timestamp(Some("2021-09-14 03:36:10"), None, &BTreeMap::new()).unwrap(),
            (expected, false)
        );
        options.insert("timezone_string".into(), "Asia/Ho_Chi_Minh".into());
        assert_eq!(source_timestamp(zero, local, &options).unwrap().0, expected);
        assert!(source_timestamp(zero, zero, &options).is_err());
        assert!(source_timestamp(Some("2021-02-30 10:00:00"), local, &options).is_err());
        assert!(source_timestamp(zero, local, &BTreeMap::new()).is_err());
        options.insert("timezone_string".into(), "America/New_York".into());
        assert!(source_timestamp(zero, Some("2021-11-07 01:30:00"), &options).is_err());
        assert!(source_timestamp(zero, Some("2021-03-14 02:30:00"), &options).is_err());
        options.remove("timezone_string");
        for raw in ["NaN", "25", "bad"] {
            options.insert("gmt_offset".into(), raw.into());
            assert!(source_timestamp(zero, local, &options).is_err());
        }
    }

    /// Decode entities, ignore non-content elements and preserve the exact source hash.
    /// Giải mã entity, bỏ script/style và giữ hash theo nội dung nguồn chính xác.
    #[test]
    fn metrics_html_and_hash() {
        let body = "<p>Xin chào&nbsp;anh!</p><script>ignore these words</script><style>ignore</style><p>Webshop</p>";
        let (hash, words, seconds) = content_metrics("Tóm tắt", body).unwrap();
        assert_eq!((words, seconds), (4, 2));
        assert_eq!(hash.len(), 64);
        assert_ne!(hash, content_metrics("Khác", body).unwrap().0);
        assert_ne!(
            hash,
            content_metrics("Tóm tắt", &format!("{body} ")).unwrap().0
        );
        assert_eq!(
            content_metrics("", "<!-- comment --><p>&amp; !!!</p>")
                .unwrap()
                .1,
            0
        );
        assert_eq!(content_metrics("", "").unwrap().2, 0);
    }

    /// Round up reading seconds without a one-minute minimum or arithmetic overflow.
    /// Làm tròn giây đọc lên, không ép tối thiểu một phút.
    #[test]
    fn reading_time_rounding() {
        for (words, seconds) in [(1, 1), (200, 60), (201, 61)] {
            let body = "word ".repeat(words);
            let (_, count, time) = content_metrics("", &body).unwrap();
            assert_eq!(count, words as u32);
            assert_eq!(time, seconds);
        }
    }

    /// Reject conflicting/invalid thumbnail keys and allow absent featured images.
    /// Từ chối thumbnail xung đột/sai; cho phép không có ảnh đại diện.
    #[test]
    fn thumbnail_policy() {
        assert_eq!(thumbnail(&[]).unwrap(), None);
        assert_eq!(thumbnail(&[Some("0".into())]).unwrap(), None);
        assert_eq!(
            thumbnail(&[Some("42".into()), Some("42".into())]).unwrap(),
            Some(42)
        );
        assert!(thumbnail(&[Some("42".into()), Some("43".into())]).is_err());
        assert!(thumbnail(&[Some("-1".into())]).is_err());
        assert!(thumbnail(&[None]).is_err());
    }

    /// Keep pending and scheduled publication semantics aligned with the approved schema.
    /// Giữ pending/scheduled đúng schema đã duyệt.
    #[test]
    fn publication_policy() {
        assert_eq!(
            content_state("pending").unwrap(),
            ("pending_review", "public")
        );
        assert_eq!(content_state("future").unwrap(), ("scheduled", "public"));
        assert_eq!(content_state("unknown").unwrap(), ("draft", "private"));
    }
}
