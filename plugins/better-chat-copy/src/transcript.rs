//! SPDX-License-Identifier: EUPL-1.2
//! Independent implementation of the BetterChatCopy feature by marcmy (Vencord).

use std::fmt::Write;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Entry {
   pub id: u64,
   pub author: String,
   pub time: Option<String>,
   pub content: String,
   pub attachments: Vec<String>,
   pub reply: Option<String>,
}

#[derive(Clone, Copy)]
pub(crate) enum Direction {
   Before,
   After,
}

impl Direction {
   pub fn query(self) -> &'static str {
      match self {
         Self::Before => "before",
         Self::After => "after",
      }
   }

   fn accepts(self, candidate: u64, anchor: u64) -> bool {
      match self {
         Self::Before => candidate < anchor,
         Self::After => candidate > anchor,
      }
   }
}

pub(crate) const LIMIT: usize = 100;
pub(crate) const MAX_TEXT_BYTES: usize = 1_048_576;

/// Sort chronologically, include the anchor once, and select the nearest
/// entries in the requested direction irrespective of server response order.
pub(crate) fn nearby(anchor: Entry, mut batch: Vec<Entry>, direction: Direction) -> Vec<Entry> {
   batch.retain(|entry| direction.accepts(entry.id, anchor.id));
   batch.sort_by_key(|entry| entry.id);
   batch.dedup_by_key(|entry| entry.id);
   match direction {
      Direction::Before => {
         let skip = batch.len().saturating_sub(LIMIT - 1);
         batch.drain(..skip);
         batch.push(anchor);
      },
      Direction::After => {
         batch.truncate(LIMIT - 1);
         batch.insert(0, anchor);
      },
   }
   batch
}

pub(crate) fn render(
   entries: &[Entry],
   timestamps: bool,
   attachments: bool,
   replies: bool,
) -> Option<String> {
   let mut out = String::new();
   for entry in entries {
      if !out.is_empty() {
         out.push_str("\n\n");
      }
      // A name or timestamp never gets to create a transcript header of its own.
      write!(out, "{}", entry.author.replace(['\r', '\n'], " ")).ok()?;
      if timestamps {
         if let Some(time) = &entry.time {
            write!(out, " ({})", time.replace(['\r', '\n'], " ")).ok()?;
         }
      }
      out.push(':');
      if replies {
         if let Some(reply) = &entry.reply {
            write!(out, "\nReplying to {}", reply.replace(['\r', '\n'], " ")).ok()?;
         }
      }
      if !entry.content.is_empty() {
         out.push('\n');
         out.push_str(&entry.content);
      }
      if attachments {
         for url in &entry.attachments {
            write!(out, "\n[Attachment: {url}]").ok()?;
         }
      }
      if entry.content.is_empty() && (!attachments || entry.attachments.is_empty()) {
         out.push_str("\n[No text content]");
      }
      if out.len() > MAX_TEXT_BYTES {
         return None;
      }
   }
   Some(out)
}

#[cfg(test)]
mod tests {
   use super::*;

   fn entry(id: u64) -> Entry {
      Entry {
         id,
         author: "Someone".into(),
         time: Some("2026-12-31T01:00:00+00:00".into()),
         content: format!("message {id}"),
         attachments: vec![],
         reply: None,
      }
   }

   #[test]
   fn before_is_chronological_deduplicated_and_strictly_before() {
      let selected = nearby(
         entry(10),
         vec![entry(11), entry(8), entry(9), entry(9), entry(10)],
         Direction::Before,
      );
      assert_eq!(Direction::Before.query(), "before");
      assert_eq!(
         selected.iter().map(|e| e.id).collect::<Vec<_>>(),
         [8, 9, 10]
      );
   }

   #[test]
   fn after_is_chronological_deduplicated_and_strictly_after() {
      let selected = nearby(
         entry(10),
         vec![entry(12), entry(10), entry(9), entry(11), entry(12)],
         Direction::After,
      );
      assert_eq!(Direction::After.query(), "after");
      assert_eq!(
         selected.iter().map(|e| e.id).collect::<Vec<_>>(),
         [10, 11, 12]
      );
   }

   #[test]
   fn nearest_entries_capped_on_both_sides() {
      let before = nearby(entry(200), (1..200).map(entry).collect(), Direction::Before);
      assert_eq!(before.len(), LIMIT);
      assert_eq!(before.first().unwrap().id, 101);
      let after = nearby(
         entry(200),
         (201..400).rev().map(entry).collect(),
         Direction::After,
      );
      assert_eq!(after.len(), LIMIT);
      assert_eq!(after.last().unwrap().id, 299);
   }

   #[test]
   fn respects_format_options_and_preserves_body_whitespace() {
      let mut message = entry(42);
      message.author = "A\nB".into();
      message.content = "  line one\nline two  ".into();
      message.attachments = vec!["https://example.invalid/a".into()];
      message.reply = Some("C\r\nD".into());
      assert_eq!(
         render(&[message.clone()], true, true, true).unwrap(),
         "A B (2026-12-31T01:00:00+00:00):\nReplying to C  D\n  line one\nline two  \n[Attachment: https://example.invalid/a]"
      );
      assert_eq!(
         render(&[message], false, false, false).unwrap(),
         "A B:\n  line one\nline two  "
      );
   }

   #[test]
   fn refuses_oversized_clipboard_and_handles_blank_messages() {
      let mut message = entry(1);
      message.content.clear();
      assert_eq!(
         render(&[message.clone()], false, false, false).unwrap(),
         "Someone:\n[No text content]"
      );
      message.content = "x".repeat(MAX_TEXT_BYTES);
      assert!(render(&[message], false, false, false).is_none());
   }
}
