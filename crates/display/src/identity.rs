//! Stable display identifiers.
//!
//! GDI names (`\\.\DISPLAY1`) change when monitors are reconnected, so profiles refer
//! to monitors by an ID built from their EDID: `MFG` + product code + serial. Two
//! identical monitors without a serial get `#2`, `#3`… in enumeration order.

use std::collections::HashMap;

use crate::edid::Edid;

/// Builds the base ID for one monitor. `model_hint` is the model segment of the
/// Windows device path (e.g. "SAM7142"), used when no EDID could be read.
pub fn base_id(edid: Option<&Edid>, model_hint: Option<&str>) -> String {
    match edid {
        Some(e) => {
            let model = format!("{}{:04X}", e.manufacturer, e.product_code);
            match (&e.serial_text, e.serial_number) {
                (Some(text), _) => format!("{model}-{}", sanitize(text)),
                (None, n) if n != 0 => format!("{model}-{n:08X}"),
                _ => model,
            }
        }
        None => model_hint.map_or_else(|| "UNKNOWN".to_owned(), sanitize),
    }
}

/// Appends `#2`, `#3`… to repeated IDs, keeping the first occurrence unchanged.
pub fn disambiguate(ids: Vec<String>) -> Vec<String> {
    let mut seen: HashMap<String, usize> = HashMap::new();
    ids.into_iter()
        .map(|id| {
            let count = seen.entry(id.clone()).or_insert(0);
            *count += 1;
            if *count == 1 {
                id
            } else {
                format!("{id}#{count}")
            }
        })
        .collect()
}

/// Splits a monitor device path such as
/// `\\?\DISPLAY#SAM7142#5&2b3a8e4f&0&UID4352#{e6f07b5f-…}` into its model
/// (`SAM7142`) and the registry key holding its EDID
/// (`SYSTEM\CurrentControlSet\Enum\DISPLAY\SAM7142\5&2b3a8e4f&0&UID4352\Device Parameters`).
pub fn parse_device_path(path: &str) -> Option<(String, String)> {
    let rest = path.strip_prefix(r"\\?\")?;
    let mut parts = rest.split('#');
    let class = parts.next()?;
    let model = parts.next()?;
    let instance = parts.next()?;
    if !class.eq_ignore_ascii_case("DISPLAY") || model.is_empty() || instance.is_empty() {
        return None;
    }
    let key =
        format!(r"SYSTEM\CurrentControlSet\Enum\{class}\{model}\{instance}\Device Parameters");
    Some((model.to_owned(), key))
}

fn sanitize(s: &str) -> String {
    s.chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edid::tests::sample;

    #[test]
    fn prefers_serial_string() {
        let edid = Edid::parse(&sample()).unwrap();
        assert_eq!(base_id(Some(&edid), None), "DELA1B2-ABC123");
    }

    #[test]
    fn falls_back_to_numeric_serial_then_model() {
        let mut edid = Edid::parse(&sample()).unwrap();
        edid.serial_text = None;
        assert_eq!(base_id(Some(&edid), None), "DELA1B2-01020304");
        edid.serial_number = 0;
        assert_eq!(base_id(Some(&edid), None), "DELA1B2");
        assert_eq!(base_id(None, Some("SAM7142")), "SAM7142");
        assert_eq!(base_id(None, None), "UNKNOWN");
    }

    #[test]
    fn duplicates_get_suffixes() {
        let ids = disambiguate(vec!["A".into(), "B".into(), "A".into(), "A".into()]);
        assert_eq!(ids, ["A", "B", "A#2", "A#3"]);
    }

    #[test]
    fn parses_monitor_device_path() {
        let path =
            r"\\?\DISPLAY#SAM7142#5&2b3a8e4f&0&UID4352#{e6f07b5f-ee97-4a90-b076-33f57bf4eaa7}";
        let (model, key) = parse_device_path(path).unwrap();
        assert_eq!(model, "SAM7142");
        assert_eq!(
            key,
            r"SYSTEM\CurrentControlSet\Enum\DISPLAY\SAM7142\5&2b3a8e4f&0&UID4352\Device Parameters"
        );
        assert_eq!(parse_device_path("garbage"), None);
    }
}
