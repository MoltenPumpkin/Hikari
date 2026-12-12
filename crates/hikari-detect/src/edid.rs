//! Parsing EDID blocks into a monitor identity.

/// What Hikari needs from a monitor's EDID.
#[derive(Debug, Clone, PartialEq)]
pub struct Edid {
    /// Three-letter PNP manufacturer code, e.g. `DEL`.
    pub vendor_code: String,
    pub product: u16,
    pub serial_number: u32,
    pub serial_text: Option<String>,
    pub name: Option<String>,
    pub width_mm: u32,
    pub height_mm: u32,
    /// Preferred mode: width, height, refresh in millihertz.
    pub preferred: Option<(u32, u32, u32)>,
    /// A short hash of the base block, used when there is no serial number.
    pub hash: u32,
}

impl Edid {
    /// Parse the 128-byte base block. Returns `None` for anything that is not an EDID.
    pub fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() < 128 || bytes[..8] != [0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00] {
            return None;
        }
        let b = &bytes[..128];
        let mfg = u16::from_be_bytes([b[8], b[9]]);
        let letter = |shift: u16| -> char { (b'A' - 1 + ((mfg >> shift) & 0x1F) as u8) as char };
        let vendor_code: String = [letter(10), letter(5), letter(0)].iter().collect();
        if !vendor_code.chars().all(|c| c.is_ascii_uppercase()) {
            return None;
        }
        let product = u16::from_le_bytes([b[10], b[11]]);
        let serial_number = u32::from_le_bytes([b[12], b[13], b[14], b[15]]);

        let mut name = None;
        let mut serial_text = None;
        let mut preferred = None;
        let mut size_mm = (u32::from(b[21]) * 10, u32::from(b[22]) * 10);
        for d in b[54..126].as_chunks::<18>().0 {
            if d[0] == 0 && d[1] == 0 {
                let text = || -> Option<String> {
                    let raw: Vec<u8> = d[5..18].iter().copied().take_while(|&c| c != 0x0A).collect();
                    let s = String::from_utf8_lossy(&raw).trim().to_string();
                    (!s.is_empty()).then_some(s)
                };
                match d[3] {
                    0xFC => name = text(),
                    0xFF => serial_text = text(),
                    _ => {}
                }
            } else if preferred.is_none() {
                let clock_10khz = u32::from(u16::from_le_bytes([d[0], d[1]]));
                let h_active = u32::from(d[2]) | (u32::from(d[4] & 0xF0) << 4);
                let h_blank = u32::from(d[3]) | (u32::from(d[4] & 0x0F) << 8);
                let v_active = u32::from(d[5]) | (u32::from(d[7] & 0xF0) << 4);
                let v_blank = u32::from(d[6]) | (u32::from(d[7] & 0x0F) << 8);
                let total = u64::from(h_active + h_blank) * u64::from(v_active + v_blank);
                if let Some(mhz) = (u64::from(clock_10khz) * 10_000 * 1000 + total / 2).checked_div(total) {
                    preferred = Some((h_active, v_active, mhz as u32));
                }
                let w = u32::from(d[12]) | (u32::from(d[14] & 0xF0) << 4);
                let h = u32::from(d[13]) | (u32::from(d[14] & 0x0F) << 8);
                if w > 0 && h > 0 {
                    size_mm = (w, h);
                }
            }
        }
        Some(Self {
            vendor_code,
            product,
            serial_number,
            serial_text,
            name,
            width_mm: size_mm.0,
            height_mm: size_mm.1,
            preferred,
            hash: fnv1a(b),
        })
    }

    /// A stable identifier: manufacturer, product and serial (or a hash when there is no serial).
    pub fn stable_id(&self) -> String {
        let serial = self
            .serial_text
            .as_ref()
            .map(|s| s.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>())
            .filter(|s| !s.is_empty())
            .or_else(|| (self.serial_number != 0).then(|| self.serial_number.to_string()))
            .unwrap_or_else(|| format!("h{:08x}", self.hash));
        format!("{}-{:04X}-{}", self.vendor_code, self.product, serial)
    }

    /// The serial number as shown to people, if the monitor reports one.
    pub fn serial(&self) -> Option<String> {
        self.serial_text.clone().or_else(|| (self.serial_number != 0).then(|| self.serial_number.to_string()))
    }
}

fn fnv1a(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811c_9dc5u32, |h, &b| (h ^ u32::from(b)).wrapping_mul(0x0100_0193))
}

/// A human name for a PNP manufacturer code, using `pnp.ids` when installed.
pub fn vendor_name(code: &str, pnp_ids: Option<&str>) -> String {
    if let Some(name) = pnp_ids.and_then(|text| {
        text.lines().find_map(|l| l.strip_prefix(code)?.strip_prefix('\t').map(|n| n.trim().to_string()))
    }) {
        return name;
    }
    let known = match code {
        "ACR" => "Acer",
        "AOC" => "AOC",
        "APP" => "Apple",
        "AUO" => "AU Optronics",
        "AUS" => "ASUS",
        "BNQ" => "BenQ",
        "BOE" => "BOE",
        "CMN" => "Chimei Innolux",
        "DEL" => "Dell",
        "ENC" => "EIZO",
        "GBT" => "Gigabyte",
        "GSM" => "LG Electronics",
        "HPN" | "HWP" => "HP",
        "IVO" => "InfoVision",
        "LEN" => "Lenovo",
        "LGD" => "LG Display",
        "MSI" => "MSI",
        "NCP" => "Nreal",
        "PHL" => "Philips",
        "SAM" => "Samsung",
        "SDC" => "Samsung Display",
        "SHP" => "Sharp",
        "SNY" => "Sony",
        "VSC" => "ViewSonic",
        _ => code,
    };
    known.to_string()
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Build a synthetic EDID with a 3840x2160@60 preferred mode, a name and a serial.
    pub fn sample(vendor: &str, product: u16, serial: Option<&str>, name: &str) -> Vec<u8> {
        let mut b = vec![0u8; 128];
        b[..8].copy_from_slice(&[0x00, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0x00]);
        let v: Vec<u16> = vendor.bytes().map(|c| u16::from(c - b'A' + 1)).collect();
        let mfg = (v[0] << 10) | (v[1] << 5) | v[2];
        b[8..10].copy_from_slice(&mfg.to_be_bytes());
        b[10..12].copy_from_slice(&product.to_le_bytes());
        b[21] = 60;
        b[22] = 34;
        // Detailed timing: 3840x2160, 533.25 MHz, blanking 160 x 62 -> 59.997 Hz.
        let d = &mut b[54..72];
        d[0..2].copy_from_slice(&53325u16.to_le_bytes());
        d[2] = (3840 & 0xFF) as u8;
        d[3] = 160;
        d[4] = (((3840 >> 8) as u8) << 4) & 0xF0;
        d[5] = (2160 & 0xFF) as u8;
        d[6] = 62;
        d[7] = (((2160 >> 8) as u8) << 4) & 0xF0;
        d[12] = (600 & 0xFF) as u8;
        d[13] = (340 & 0xFF) as u8;
        d[14] = (((600 >> 8) as u8) << 4) | ((340 >> 8) as u8);
        let mut put_text = |off: usize, tag: u8, text: &str| {
            b[off + 3] = tag;
            let mut field = [0x20u8; 13];
            let t = text.as_bytes();
            field[..t.len()].copy_from_slice(t);
            if t.len() < 13 {
                field[t.len()] = 0x0A;
            }
            b[off + 5..off + 18].copy_from_slice(&field);
        };
        put_text(72, 0xFC, name);
        if let Some(s) = serial {
            put_text(90, 0xFF, s);
        }
        b
    }

    #[test]
    fn parses_identity_and_mode() {
        let e = Edid::parse(&sample("DEL", 0x41A8, Some("7XYZ123"), "DELL U2723QE")).unwrap();
        assert_eq!(e.vendor_code, "DEL");
        assert_eq!(e.product, 0x41A8);
        assert_eq!(e.name.as_deref(), Some("DELL U2723QE"));
        assert_eq!(e.serial_text.as_deref(), Some("7XYZ123"));
        assert_eq!((e.width_mm, e.height_mm), (600, 340));
        let (w, h, mhz) = e.preferred.unwrap();
        assert_eq!((w, h), (3840, 2160));
        assert!((59_990..=60_005).contains(&mhz), "{mhz}");
        assert_eq!(e.stable_id(), "DEL-41A8-7XYZ123");
    }

    #[test]
    fn no_serial_falls_back_to_hash() {
        let e = Edid::parse(&sample("BOE", 0x0BCA, None, "NE135A1M-NY1")).unwrap();
        assert!(e.stable_id().starts_with("BOE-0BCA-h"));
        assert_eq!(e.serial(), None);
    }

    #[test]
    fn rejects_garbage() {
        assert!(Edid::parse(&[0u8; 128]).is_none());
        assert!(Edid::parse(&[]).is_none());
    }

    #[test]
    fn vendor_names() {
        assert_eq!(vendor_name("DEL", None), "Dell");
        assert_eq!(vendor_name("XYZ", Some("XYZ\tExample Corp\n")), "Example Corp");
        assert_eq!(vendor_name("QQQ", None), "QQQ");
    }
}
