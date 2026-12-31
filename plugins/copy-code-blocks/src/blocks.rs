//! SPDX-License-Identifier: EUPL-1.2
//! Independent parser for copying existing message code, inspired by Velacord.

const MAX_INPUT: usize = 65_536;
const MAX_BLOCKS: usize = 64;

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Block<'a> {
   pub language: Option<&'a str>,
   pub code: &'a str,
}

/// Record whole runs of backticks, not individual ticks. Odd preceding
/// backslashes escape openers. Byte positions are UTF-8 boundaries.
fn runs(text: &str) -> Vec<(usize, usize, bool, usize)> {
   let bytes = text.as_bytes();
   let mut i = 0;
   let mut out = Vec::new();
   let mut slash_run = 0;
   let mut line = 0;
   while i < bytes.len() {
      match bytes[i] {
         b'\\' => {
            slash_run += 1;
            i += 1;
         },
         b'`' => {
            let start = i;
            while i < bytes.len() && bytes[i] == b'`' {
               i += 1;
            }
            out.push((start, i - start, slash_run % 2 != 0, line));
            slash_run = 0;
         },
         _ => {
            line += usize::from(bytes[i] == b'\n');
            slash_run = 0;
            i += 1;
         },
      }
   }
   out
}

/// Preserve the code, removing only structural fence newlines and an optional
/// language identifier. Inline code must close on the same line. Unterminated
/// multiline fences never yield code. Bound malformed inputs.
pub(crate) fn extract(text: &str) -> Option<Vec<Block<'_>>> {
   if text.len() > MAX_INPUT {
      return None;
   }
   let delimiters = runs(text);
   let mut out = Vec::new();
   let mut cursor = 0;
   while cursor < delimiters.len() {
      let (start, width, escaped, line) = delimiters[cursor];
      cursor += 1;
      if escaped {
         continue;
      }
      let body_start = start + width;
      let mut ending = None;
      for (index, &(at, close_width, _, close_line)) in delimiters.iter().enumerate().skip(cursor) {
         if width < 3 && close_line != line {
            break;
         }
         if close_width == width || width >= 3 && close_width > width {
            ending = Some((index, at));
            break;
         }
      }
      let Some((index, end)) = ending else {
         if width >= 3 && text[body_start..].contains('\n') {
            break;
         }
         continue;
      };
      cursor = index + 1;
      let inner = &text[body_start..end];
      let (language, code) = if width >= 3 {
         extract_fenced(inner)
      } else {
         (None, inner)
      };
      if !code.trim().is_empty() {
         if out.len() == MAX_BLOCKS {
            return None;
         }
         out.push(Block { language, code });
      }
   }
   Some(out)
}

fn extract_fenced(inner: &str) -> (Option<&str>, &str) {
   let Some((first, rest)) = inner.split_once('\n') else {
      return (None, inner);
   };
   let candidate = first.trim();
   let language = if !candidate.is_empty()
      && candidate.len() <= 32
      && candidate
         .bytes()
         .all(|c| c.is_ascii_alphanumeric() || b"_+-.#".contains(&c))
   {
      Some(candidate)
   } else {
      None
   };
   let body = if candidate.is_empty() || language.is_some() {
      rest
   } else {
      inner
   };
   let body = body
      .strip_suffix("\r\n")
      .or_else(|| body.strip_suffix('\n'))
      .unwrap_or(body);
   (language, body)
}

pub(crate) fn selected(blocks: &[Block<'_>], index: usize) -> Option<String> {
   if blocks.is_empty() {
      return None;
   }
   if index == blocks.len() {
      Some(
         blocks
            .iter()
            .map(|block| block.code)
            .collect::<Vec<_>>()
            .join("\n\n"),
      )
   } else {
      blocks.get(index).map(|block| block.code.to_owned())
   }
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn preserves_indentation_including_final_blank_line() {
      let code = extract("before\n```rust\r\n  let x = 1;\r\n\r\n```\nafter").unwrap();
      assert_eq!(
         code,
         [Block {
            language: Some("rust"),
            code: "  let x = 1;\r\n"
         }]
      );
   }

   #[test]
   fn handles_inline_and_fenced_in_original_order() {
      let blocks = extract("use `one` then ```\n  two\n``` and `three`").unwrap();
      assert_eq!(
         blocks.iter().map(|b| b.code).collect::<Vec<_>>(),
         ["one", "  two", "three"]
      );
      assert_eq!(selected(&blocks, 0).unwrap(), "one");
      assert_eq!(selected(&blocks, 3).unwrap(), "one\n\n  two\n\nthree");
      assert!(selected(&blocks, 4).is_none());
   }

   #[test]
   fn respects_escaped_and_longer_delimiters() {
      assert!(extract(r"\`escaped").unwrap().is_empty());
      let blocks = extract("````txt\n```\n````").unwrap();
      assert_eq!(blocks[0].code, "```");
      let blocks = extract("``use `literal``").unwrap();
      assert_eq!(blocks[0].code, "use `literal");
   }

   #[test]
   fn does_not_copy_unclosed_multiline_fence_or_blank_code() {
      assert!(extract("```text\nunclosed").unwrap().is_empty());
      assert!(extract("` ` ```\n\n```").unwrap().is_empty());
      assert!(
         extract("`not closed\nthen `yes`")
            .unwrap()
            .iter()
            .any(|b| b.code == "yes")
      );
   }

   #[test]
   fn input_and_block_count_are_bounded() {
      assert!(extract(&"x".repeat(MAX_INPUT + 1)).is_none());
      assert!(extract(&"`x` ".repeat(MAX_BLOCKS + 1)).is_none());
      assert!(extract(&"` ` ".repeat(10_000)).unwrap().is_empty());
      assert!(selected(&[], 0).is_none());
   }
}
