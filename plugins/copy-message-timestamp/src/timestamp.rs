//! SPDX-License-Identifier: EUPL-1.2
//! Independently implemented Discord timestamp copy, inspired by Velacord's feature.

pub(crate) const FORMATS: [(&str, char); 7] = [
   ("Short date and time", 'f'),
   ("Long date and time", 'F'),
   ("Short time", 't'),
   ("Long time", 'T'),
   ("Short date", 'd'),
   ("Long date", 'D'),
   ("Relative time", 'R'),
];

/// Discord snowflakes carry milliseconds since the Discord epoch in their
/// upper 42 bits. Preserve seconds, never derive time from localized UI text.
pub(crate) fn markup(id: u64, index: usize) -> Option<String> {
   let (_, code) = FORMATS.get(index)?;
   let seconds = ((id >> 22) + 1_420_070_400_000) / 1000;
   Some(format!("<t:{seconds}:{code}>"))
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn epoch_and_lower_bits() {
      assert_eq!(markup(0, 0).unwrap(), "<t:1420070400:f>");
      assert_eq!(
         markup((1999 << 22) | 0x3FFFFF, 6).unwrap(),
         "<t:1420070401:R>"
      );
   }

   #[test]
   fn all_formats_and_invalid_child() {
      for (index, (_, code)) in FORMATS.iter().enumerate() {
         assert_eq!(markup(0, index).unwrap(), format!("<t:1420070400:{code}>"));
      }
      assert!(markup(0, FORMATS.len()).is_none());
   }

   #[test]
   fn largest_snowflake_cannot_overflow() {
      assert_eq!(markup(u64::MAX, 3).unwrap(), "<t:5818116911:T>");
   }
}
