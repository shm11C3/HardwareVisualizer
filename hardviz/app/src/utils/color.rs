pub fn hex_to_rgb(hex: &str) -> Result<[u8; 3], &str> {
  let Some(digits) = hex.strip_prefix('#').filter(|_| hex.len() == 7) else {
    return Err("Invalid hex format");
  };
  let &[r1, r0, g1, g0, b1, b0] = digits.as_bytes() else {
    return Err("Invalid hex format");
  };
  // Digit by digit: `u8::from_str_radix` would also accept a leading `+`.
  let channel = |high: u8, low: u8| -> Result<u8, &str> {
    let digit = |byte: u8| char::from(byte).to_digit(16).ok_or("Invalid hex value");
    u8::try_from(digit(high)? * 16 + digit(low)?).map_err(|_| "Invalid hex value")
  };
  Ok([channel(r1, r0)?, channel(g1, g0)?, channel(b1, b0)?])
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn test_valid_hex() {
    assert_eq!(hex_to_rgb("#FFFFFF").unwrap(), [255, 255, 255]);
    assert_eq!(hex_to_rgb("#000000").unwrap(), [0, 0, 0]);
    assert_eq!(hex_to_rgb("#123ABC").unwrap(), [18, 58, 188]);
    assert_eq!(hex_to_rgb("#abcdef").unwrap(), [171, 205, 239]);
  }

  #[test]
  fn test_invalid_format() {
    assert!(hex_to_rgb("123456").is_err());
    assert!(hex_to_rgb("#12345").is_err());
    assert!(hex_to_rgb("#1234567").is_err());
    assert!(hex_to_rgb("123ABC").is_err());
  }

  #[test]
  fn test_invalid_characters() {
    assert!(hex_to_rgb("#GGGGGG").is_err());
    assert!(hex_to_rgb("#ZZZZZZ").is_err());
    assert!(hex_to_rgb("#12345G").is_err());
  }

  #[test]
  fn a_multi_byte_character_is_an_error_instead_of_a_panic() {
    let input = "#a\u{e9}aaa";
    assert_eq!(input.len(), 7);
    assert!(hex_to_rgb(input).is_err());
  }

  #[test]
  fn a_signed_digit_pair_is_an_error() {
    assert!(hex_to_rgb("#+1+1+1").is_err());
  }
}
