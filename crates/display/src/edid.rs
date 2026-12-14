//! Minimal EDID parsing: just what is needed to identify a monitor.

/// Identity fields of an EDID base block.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edid {
    /// Three-letter PNP manufacturer ID, e.g. "SAM".
    pub manufacturer: String,
    pub product_code: u16,
    /// Numeric serial (0 when the vendor did not fill it in).
    pub serial_number: u32,
    /// Serial number string descriptor (tag 0xFF), if present.
    pub serial_text: Option<String>,
    /// Monitor name descriptor (tag 0xFC), if present.
    pub name: Option<String>,
}

const HEADER: [u8; 8] = [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00];

impl Edid {
    /// Parses the 128-byte base block. Extension blocks are ignored.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        let block = bytes.get(..128)?;
        if block[..8] != HEADER {
            return None;
        }
        let mfg = u16::from_be_bytes([block[8], block[9]]);
        let letter = |shift: u16| {
            let v = ((mfg >> shift) & 0x1F) as u8;
            (1..=26).contains(&v).then(|| char::from(b'A' + v - 1))
        };
        let manufacturer: String = [letter(10)?, letter(5)?, letter(0)?].iter().collect();

        let mut edid = Self {
            manufacturer,
            product_code: u16::from_le_bytes([block[10], block[11]]),
            serial_number: u32::from_le_bytes([block[12], block[13], block[14], block[15]]),
            serial_text: None,
            name: None,
        };
        for offset in [54, 72, 90, 108] {
            let d = &block[offset..offset + 18];
            if d[..3] != [0, 0, 0] {
                continue; // detailed timing descriptor
            }
            let text = descriptor_text(&d[5..]);
            match d[3] {
                0xFF => edid.serial_text = text,
                0xFC => edid.name = text,
                _ => {}
            }
        }
        Some(edid)
    }
}

fn descriptor_text(raw: &[u8]) -> Option<String> {
    let end = raw.iter().position(|&b| b == 0x0A).unwrap_or(raw.len());
    let text: String = raw[..end]
        .iter()
        .filter(|b| b.is_ascii_graphic() || **b == b' ')
        .map(|&b| char::from(b))
        .collect();
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A synthetic but well-formed EDID: "DEL", product 0xA1B2, serial 0x01020304,
    /// serial string "ABC123", name "DELL TEST".
    pub(crate) fn sample() -> Vec<u8> {
        let mut e = vec![0u8; 128];
        e[..8].copy_from_slice(&HEADER);
        // 'D'=4, 'E'=5, 'L'=12 -> 00100 00101 01100
        let mfg: u16 = (4 << 10) | (5 << 5) | 12;
        e[8..10].copy_from_slice(&mfg.to_be_bytes());
        e[10..12].copy_from_slice(&0xA1B2u16.to_le_bytes());
        e[12..16].copy_from_slice(&0x0102_0304u32.to_le_bytes());
        e[54] = 0x01; // first descriptor: a timing, must be skipped
        let mut put = |offset: usize, tag: u8, text: &[u8]| {
            e[offset + 3] = tag;
            let field = &mut e[offset + 5..offset + 18];
            field.fill(b' ');
            field[..text.len()].copy_from_slice(text);
            if text.len() < 13 {
                field[text.len()] = 0x0A;
            }
        };
        put(72, 0xFF, b"ABC123");
        put(90, 0xFC, b"DELL TEST");
        e
    }

    #[test]
    fn parses_identity_fields() {
        let edid = Edid::parse(&sample()).unwrap();
        assert_eq!(edid.manufacturer, "DEL");
        assert_eq!(edid.product_code, 0xA1B2);
        assert_eq!(edid.serial_number, 0x0102_0304);
        assert_eq!(edid.serial_text.as_deref(), Some("ABC123"));
        assert_eq!(edid.name.as_deref(), Some("DELL TEST"));
    }

    #[test]
    fn rejects_garbage() {
        assert_eq!(Edid::parse(&[0u8; 128]), None);
        assert_eq!(Edid::parse(&sample()[..100]), None);
    }
}
