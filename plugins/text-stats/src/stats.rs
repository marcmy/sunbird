//! SPDX-License-Identifier: EUPL-1.2
//! Independent implementation of local text statistics, inspired by Velacord.

pub(crate) const MAX_BYTES: usize = 16_384;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Stats {
   pub scalars: usize,
   pub utf16_units: usize,
   pub bytes: usize,
   pub words: usize,
   pub lines: usize,
}

pub(crate) fn stats(text: &str) -> Option<Stats> {
   if text.len() > MAX_BYTES {
      return None;
   }
   Some(Stats {
      scalars: text.chars().count(),
      utf16_units: text.encode_utf16().count(),
      bytes: text.len(),
      words: text.split_whitespace().count(),
      lines: if text.is_empty() {
         0
      } else {
         text.lines().count()
      },
   })
}

impl Stats {
   pub(crate) fn summary(&self) -> String {
      let seconds = (self.words * 60).div_ceil(230);
      format!(
         "Characters (Unicode scalars): {}\nUTF-16 units: {}\nUTF-8 bytes: {}\nWords (whitespace-separated): {}\nLines: {}\nEstimated reading time: {} min {} sec",
         self.scalars,
         self.utf16_units,
         self.bytes,
         self.words,
         self.lines,
         seconds / 60,
         seconds % 60
      )
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn counts_ascii_lines_and_words() {
      assert_eq!(
         stats("one two\r\nthree").unwrap(),
         Stats {
            scalars: 14,
            utf16_units: 14,
            bytes: 14,
            words: 3,
            lines: 2
         }
      );
   }
   #[test]
   fn distinguishes_unicode_units_and_bytes() {
      let s = stats("é 💡").unwrap();
      assert_eq!((s.scalars, s.utf16_units, s.bytes, s.words), (3, 4, 7, 2));
   }
   #[test]
   fn empty_whitespace_and_trailing_newline() {
      assert_eq!(stats("").unwrap().lines, 0);
      assert_eq!(stats(" \n").unwrap().words, 0);
      assert_eq!(stats("a\n").unwrap().lines, 1);
   }
   #[test]
   fn bounded_input_and_reading_time() {
      assert!(stats(&"x".repeat(MAX_BYTES + 1)).is_none());
      let s = stats(&"word ".repeat(230)).unwrap();
      assert!(s.summary().ends_with("1 min 0 sec"));
      assert!(stats(&"x".repeat(MAX_BYTES)).is_some());
   }
}
