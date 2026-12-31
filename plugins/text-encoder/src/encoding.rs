//! SPDX-License-Identifier: EUPL-1.2
//! Independent bounded text transformations inspired by Velacord.
pub(crate) const MAX_INPUT: usize = 4096;
pub(crate) const LABELS: [&str; 6] = [
   "Hex encode",
   "Hex decode",
   "Percent encode",
   "Percent decode",
   "Base64 encode",
   "Base64 decode",
];
const B64: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

fn hex(digit: u8) -> Option<u8> {
   match digit {
      b'0'..=b'9' => Some(digit - b'0'),
      b'a'..=b'f' => Some(digit - b'a' + 10),
      b'A'..=b'F' => Some(digit - b'A' + 10),
      _ => None,
   }
}
fn octet(pair: &[u8]) -> Option<u8> {
   let [a, b] = pair else {
      return None;
   };
   Some((hex(*a)? << 4) | hex(*b)?)
}
fn plain_utf8(bytes: Vec<u8>) -> Option<String> {
   let text = String::from_utf8(bytes).ok()?;
   // Do not put invisible terminal control commands or NULs on the clipboard.
   (!text
      .chars()
      .any(|ch| ch.is_control() && !matches!(ch, '\r' | '\n' | '\t')))
   .then_some(text)
}

fn base64_encode(input: &[u8]) -> String {
   let mut result = String::with_capacity(input.len().div_ceil(3) * 4);
   for chunk in input.chunks(3) {
      let value = (u32::from(chunk[0]) << 16)
         | (u32::from(chunk.get(1).copied().unwrap_or(0)) << 8)
         | u32::from(chunk.get(2).copied().unwrap_or(0));
      for index in 0..4 {
         let byte = if index <= chunk.len() {
            B64[((value >> (18 - index * 6)) & 63) as usize]
         } else {
            b'='
         };
         result.push(char::from(byte));
      }
   }
   result
}

fn base64_decode(input: &str) -> Option<String> {
   let bytes = input.as_bytes();
   if bytes.len() % 4 != 0 {
      return None;
   }
   let mut result = Vec::with_capacity(bytes.len() / 4 * 3);
   let value = |byte| B64.iter().position(|b| *b == byte).map(|n| n as u32);
   for (i, chunk) in bytes.chunks_exact(4).enumerate() {
      let a = value(chunk[0])?;
      let b = value(chunk[1])?;
      let last = i + 1 == bytes.len() / 4;
      let c = if chunk[2] == b'=' {
         if !last || chunk[3] != b'=' || b & 15 != 0 {
            return None;
         }
         None
      } else {
         Some(value(chunk[2])?)
      };
      let d = if chunk[3] == b'=' {
         if !last || c.is_some_and(|third| third & 3 != 0) {
            return None;
         }
         None
      } else {
         c?;
         Some(value(chunk[3])?)
      };
      result.push(((a << 2) | (b >> 4)) as u8);
      if let Some(c) = c {
         result.push(((b << 4) | (c >> 2)) as u8);
         if let Some(d) = d {
            result.push(((c << 6) | d) as u8);
         }
      }
   }
   plain_utf8(result)
}

pub(crate) fn transform(input: &str, operation: usize) -> Option<String> {
   if input.len() > MAX_INPUT {
      return None;
   }
   let mut out = String::new();
   const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
   match operation {
      0 | 2 => {
         for b in input.bytes() {
            if operation == 2 && (b.is_ascii_alphanumeric() || b"-._~".contains(&b)) {
               out.push(char::from(b));
            } else {
               if operation == 2 {
                  out.push('%');
               }
               out.push(char::from(DIGITS[usize::from(b >> 4)]));
               out.push(char::from(DIGITS[usize::from(b & 15)]));
            }
         }
      },
      1 => {
         let bytes = input.as_bytes();
         if bytes.len() % 2 != 0 {
            return None;
         }
         let decoded = bytes
            .chunks_exact(2)
            .map(octet)
            .collect::<Option<Vec<_>>>()?;
         out = plain_utf8(decoded)?;
      },
      3 => {
         let mut remaining = input.as_bytes();
         let mut decoded = Vec::with_capacity(remaining.len());
         while let Some((&first, rest)) = remaining.split_first() {
            if first == b'%' {
               let (pair, tail) = rest.split_at_checked(2)?;
               decoded.push(octet(pair)?);
               remaining = tail;
            } else {
               decoded.push(first);
               remaining = rest;
            }
         }
         out = plain_utf8(decoded)?;
      },
      4 => return Some(base64_encode(input.as_bytes())),
      5 => return base64_decode(input),
      _ => return None,
   }
   Some(out)
}
#[cfg(test)]
mod tests {
   use super::*;
   #[test]
   fn utf8_hex_roundtrip() {
      assert_eq!(transform("Hi é", 0).as_deref(), Some("486920C3A9"));
      assert_eq!(transform("486920c3a9", 1).as_deref(), Some("Hi é"));
   }
   #[test]
   fn percent_encoding_is_not_form_encoding() {
      assert_eq!(
         transform("é +/a?b=", 2).as_deref(),
         Some("%C3%A9%20%2B%2Fa%3Fb%3D")
      );
      assert_eq!(
         transform("%C3%A9%20%2B%2Fa%3Fb%3D", 3).as_deref(),
         Some("é +/a?b=")
      );
      assert_eq!(transform("a+b", 3).as_deref(), Some("a+b"));
   }
   #[test]
   fn malformed_binary_and_unknown_operations_fail() {
      for (text, op) in [
         ("1", 1),
         ("xy", 1),
         ("FF", 1),
         ("%", 3),
         ("%F", 3),
         ("%xx", 3),
         ("%FF", 3),
         ("00", 1),
         ("%1B", 3),
         ("hello", 6),
      ] {
         assert!(transform(text, op).is_none(), "{text} {op}");
      }
   }
   #[test]
   fn base64_canonical_roundtrip_and_rejects_invalid_padding() {
      for (decoded, encoded) in [
         ("", ""),
         ("f", "Zg=="),
         ("fo", "Zm8="),
         ("foo", "Zm9v"),
         ("é", "w6k="),
      ] {
         assert_eq!(transform(decoded, 4).as_deref(), Some(encoded));
         assert_eq!(transform(encoded, 5).as_deref(), Some(decoded));
      }
      for invalid in ["Zg=", "Zh==", "Zm9=", "Zg==Zg==", "====", "AA==", "////"] {
         assert!(transform(invalid, 5).is_none(), "{invalid}");
      }
   }
   #[test]
   fn bounds_output_expansion() {
      assert!(transform(&"x".repeat(MAX_INPUT + 1), 0).is_none());
      assert_eq!(
         transform(&" ".repeat(MAX_INPUT), 2).unwrap().len(),
         MAX_INPUT * 3
      );
      assert_eq!(LABELS.len(), 6);
   }
}
