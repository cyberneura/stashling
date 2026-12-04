//! Text → QR code SVG.

use qrcode::bits::Bits;
use qrcode::types::QrError;
use qrcode::{EcLevel, QrCode, Version};

const EC_LEVEL: EcLevel = EcLevel::M;
/// ECI assignment number for UTF-8.
const ECI_UTF8: u32 = 26;

/// `QrCode::new` picks Kanji mode for byte pairs that look like Shift_JIS, which
/// many UTF-8 sequences do, so readers would decode Japanese text as mojibake.
/// Non-ASCII text is therefore sent as bytes tagged with the UTF-8 ECI.
fn bits_for(text: &str, version: Version) -> Option<Bits> {
    let mut bits = Bits::new(version);
    let data = if text.is_ascii() {
        bits.push_optimal_data(text.as_bytes())
    } else {
        bits.push_eci_designator(ECI_UTF8)
            .and_then(|_| bits.push_byte_data(text.as_bytes()))
    };
    data.and_then(|_| bits.push_terminator(EC_LEVEL)).ok()?;
    Some(bits)
}

fn encode(text: &str) -> Result<QrCode, QrError> {
    let bits = (1..=40)
        .find_map(|v| bits_for(text, Version::Normal(v)))
        .ok_or(QrError::DataTooLong)?;
    QrCode::with_bits(bits, EC_LEVEL)
}

pub fn svg(text: &str) -> Result<String, String> {
    let code = encode(text).map_err(|e| match e {
        QrError::DataTooLong => "Too long for a 2D code (about 2,300 bytes at most).".to_string(),
        e => e.to_string(),
    })?;
    Ok(code
        .render::<qrcode::render::svg::Color>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn decode(code: &QrCode) -> String {
        let w = code.width();
        let colors = code.to_colors();
        let mut img = rqrr::PreparedImage::prepare_from_greyscale(w + 8, w + 8, |x, y| {
            let inside = (4..w + 4).contains(&x) && (4..w + 4).contains(&y);
            if inside && colors[(y - 4) * w + (x - 4)] == qrcode::Color::Dark {
                0
            } else {
                255
            }
        });
        let grids = img.detect_grids();
        assert_eq!(grids.len(), 1);
        grids[0].decode().unwrap().1
    }

    #[test]
    fn japanese_text_round_trips_as_utf8() {
        // Arrange
        let text = "ああ、日本語のテキスト";
        // Act
        let code = encode(text).unwrap();
        // Assert
        assert_eq!(decode(&code), text);
    }

    #[test]
    fn japanese_text_starts_with_the_utf8_eci() {
        // Arrange: rqrr returns Kanji-mode data as raw bytes, so the round trip
        // above cannot tell Kanji mode from byte mode; check the mode header instead.
        let bits = bits_for("ああ", Version::Normal(1)).unwrap();
        // Act
        let bytes = bits.into_bytes();
        // Assert: ECI mode (0111), then designator 26
        assert_eq!(bytes[0], 0b0111_0001);
        assert_eq!(bytes[1] >> 4, 0b1010);
    }

    #[test]
    fn ascii_text_round_trips() {
        let text = "https://example.com/?q=1";
        assert_eq!(decode(&encode(text).unwrap()), text);
    }

    #[test]
    fn too_long_text_is_rejected() {
        assert!(svg(&"あ".repeat(2000)).unwrap_err().starts_with("Too long"));
        assert!(svg(&"a".repeat(5000)).unwrap_err().starts_with("Too long"));
    }
}
