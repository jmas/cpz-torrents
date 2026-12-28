//! User-facing sizes, speeds, ratios and parsers for settings fields.

/// A byte count in binary units, short enough for a list row.
pub fn bytes(n: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    const GB: f64 = MB * 1024.0;
    let n = n as f64;
    if n < KB {
        format!("{n:.0} B")
    } else if n < MB {
        format!("{:.0} KB", n / KB)
    } else if n < GB {
        let v = n / MB;
        if v >= 10.0 {
            format!("{v:.0} MB")
        } else {
            format!("{v:.1} MB")
        }
    } else {
        let v = n / GB;
        if v >= 10.0 {
            format!("{v:.0} GB")
        } else {
            format!("{v:.1} GB")
        }
    }
}

/// Bytes per second in the same units as [`bytes`], with `/s`.
pub fn speed(bps: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = KB * 1024.0;
    let n = bps as f64;
    if n < KB {
        format!("{n:.0} B/s")
    } else if n < MB {
        format!("{:.0} KB/s", n / KB)
    } else {
        let v = n / MB;
        if v >= 10.0 {
            format!("{v:.0} MB/s")
        } else {
            format!("{v:.1} MB/s")
        }
    }
}

/// A limit in KiB/s as the settings row shows it.
pub fn limit(kib: u32) -> String {
    if kib == 0 {
        "Unlimited".into()
    } else if kib < 1024 {
        format!("{kib} KB/s")
    } else {
        let mib = kib as f64 / 1024.0;
        if mib >= 10.0 || kib.is_multiple_of(1024) {
            format!("{mib:.0} MB/s")
        } else {
            format!("{mib:.1} MB/s")
        }
    }
}

/// A seed ratio from hundredths, or Unlimited for zero.
pub fn ratio(centi: u32) -> String {
    if centi == 0 {
        "Unlimited".into()
    } else if centi.is_multiple_of(100) {
        format!("{}", centi / 100)
    } else if centi.is_multiple_of(10) {
        format!("{:.1}", centi as f64 / 100.0)
    } else {
        format!("{:.2}", centi as f64 / 100.0)
    }
}

/// Parses a ratio such as `1.5` into hundredths. Zero means no limit.
pub fn parse_ratio_centi(text: &str) -> Option<u32> {
    let s = text.trim();
    if s.is_empty() {
        return None;
    }
    let mut parts = s.split('.');
    let whole = parts.next()?;
    if whole.is_empty() || !whole.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let frac = parts.next();
    if parts.next().is_some() {
        return None;
    }
    let frac = frac.unwrap_or("");
    if frac.len() > 2 || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let whole: u32 = whole.parse().ok()?;
    let hundredths = match frac.len() {
        0 => 0,
        1 => frac.parse::<u32>().ok()? * 10,
        _ => frac.parse::<u32>().ok()?,
    };
    let centi = whole.checked_mul(100)?.checked_add(hundredths)?;
    (centi <= 10_000).then_some(centi)
}

/// Parses a speed limit in KiB/s.
pub fn parse_limit(text: &str) -> Option<u32> {
    let s = text.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let kib: u32 = s.parse().ok()?;
    (kib <= 1_000_000).then_some(kib)
}

/// Parses a peer port.
pub fn parse_port(text: &str) -> Option<u16> {
    let s = text.trim();
    if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let port: u16 = s.parse().ok()?;
    (port > 0).then_some(port)
}

/// Whether text looks like something the torrent engine can add.
pub fn looks_like_source(text: &str) -> bool {
    let s = text.trim();
    let low = s.to_ascii_lowercase();
    low.starts_with("magnet:")
        || low.starts_with("http://")
        || low.starts_with("https://")
        || (s.len() == 40 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        || low.ends_with(".torrent")
}

/// The first usable line of clipboard bytes when it looks like a torrent
/// source.
pub fn clipboard_source(data: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(data);
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if !looks_like_source(line) {
            return None;
        }
        return Some(line.chars().take(1024).collect());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_speeds_stay_compact() {
        assert_eq!(bytes(900), "900 B");
        assert_eq!(bytes(1536), "2 KB");
        assert_eq!(bytes(12 * 1024 * 1024), "12 MB");
        assert_eq!(bytes(3 * 1024 * 1024), "3.0 MB");
        assert_eq!(speed(80 * 1024), "80 KB/s");
        assert_eq!(speed(1536 * 1024), "1.5 MB/s");
        assert_eq!(limit(0), "Unlimited");
        assert_eq!(limit(512), "512 KB/s");
        assert_eq!(limit(2048), "2 MB/s");
    }

    #[test]
    fn ratios_parse_and_show() {
        assert_eq!(parse_ratio_centi("0"), Some(0));
        assert_eq!(parse_ratio_centi("1.5"), Some(150));
        assert_eq!(parse_ratio_centi("2"), Some(200));
        assert_eq!(parse_ratio_centi("1.25"), Some(125));
        assert_eq!(parse_ratio_centi("-1"), None);
        assert_eq!(parse_ratio_centi("1.234"), None);
        assert_eq!(ratio(0), "Unlimited");
        assert_eq!(ratio(150), "1.5");
        assert_eq!(ratio(200), "2");
        assert_eq!(ratio(125), "1.25");
    }

    #[test]
    fn limits_and_ports_parse() {
        assert_eq!(parse_limit("0"), Some(0));
        assert_eq!(parse_limit("500"), Some(500));
        assert_eq!(parse_limit("12k"), None);
        assert_eq!(parse_port("51413"), Some(51413));
        assert_eq!(parse_port("0"), None);
        assert_eq!(parse_port("70000"), None);
    }

    #[test]
    fn clipboard_links_are_picked() {
        let magnet = b"\n  magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01  \nother";
        assert_eq!(
            clipboard_source(magnet).as_deref(),
            Some("magnet:?xt=urn:btih:abcdef0123456789abcdef0123456789abcdef01")
        );
        assert_eq!(
            clipboard_source(b"https://example.com/a.torrent").as_deref(),
            Some("https://example.com/a.torrent")
        );
        assert_eq!(clipboard_source(b"hello world"), None);
        assert_eq!(clipboard_source(b""), None);
    }
}
