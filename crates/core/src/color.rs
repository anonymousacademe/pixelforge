//! Colors and the grid characters cels are stored with.

use crate::Error;

/// Grid character for each palette index. Index 0 is always transparent.
pub const GRID_CHARS: &str = ".123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";
pub const MAX_COLORS: usize = GRID_CHARS.len() - 1;

pub type Rgba = [u8; 4];

pub fn grid_char(index: u8) -> char {
    GRID_CHARS.as_bytes()[index as usize] as char
}

pub fn grid_index(ch: char) -> Option<u8> {
    GRID_CHARS.find(ch).map(|i| i as u8)
}

/// `#rgb`, `#rgba`, `#rrggbb` or `#rrggbbaa` (the `#` is optional).
pub fn parse_hex(color: &str) -> Result<Rgba, Error> {
    let s = color.trim().trim_start_matches('#');
    let mut s: String = if matches!(s.len(), 3 | 4) { s.chars().flat_map(|c| [c, c]).collect() } else { s.to_string() };
    if s.len() == 6 {
        s.push_str("ff");
    }
    if s.len() != 8 || !s.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(Error::Invalid(format!("Invalid color {color:?}; use #rrggbb or #rrggbbaa")));
    }
    let byte = |i: usize| u8::from_str_radix(&s[i..i + 2], 16).unwrap();
    Ok([byte(0), byte(2), byte(4), byte(6)])
}

pub fn to_hex([r, g, b, a]: Rgba) -> String {
    if a == 255 { format!("#{r:02x}{g:02x}{b:02x}") } else { format!("#{r:02x}{g:02x}{b:02x}{a:02x}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_forms() {
        assert_eq!(parse_hex("#fff").unwrap(), [255, 255, 255, 255]);
        assert_eq!(parse_hex("0d1a1466").unwrap(), [13, 26, 20, 102]);
        assert_eq!(to_hex([13, 26, 20, 102]), "#0d1a1466");
        assert!(parse_hex("#12345").is_err());
    }

    #[test]
    fn grid_chars_round_trip() {
        assert_eq!(MAX_COLORS, 61);
        assert_eq!(grid_char(10), 'a');
        assert_eq!(grid_index('Z'), Some(61));
    }
}
