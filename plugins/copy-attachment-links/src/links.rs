//! SPDX-License-Identifier: EUPL-1.2
//! Independent implementation inspired by Velacord's Copy Attachment Links feature.

use std::collections::HashSet;

/// Keep actual HTTPS links in their original order, including signed query
/// parameters. Do not fetch or accept text that can introduce extra rows.
pub(crate) fn unique_links(links: impl IntoIterator<Item = String>) -> Vec<String> {
   let mut seen = HashSet::new();
   links
      .into_iter()
      .filter(|url| valid_https(url) && seen.insert(url.clone()))
      .collect()
}

fn valid_https(url: &str) -> bool {
   let Some(authority) = url
      .strip_prefix("https://")
      .and_then(|rest| rest.split(['/', '?', '#']).next())
   else {
      return false;
   };
   !authority.is_empty()
      && !authority.contains('@')
      && !url.contains('\\')
      && !url.chars().any(|c| c.is_whitespace() || c.is_control())
}

#[cfg(test)]
mod tests {
   use super::*;

   #[test]
   fn preserves_signed_query_and_order_and_deduplicates() {
      let a = "https://cdn.example.invalid/a?ex=123&hm=abc";
      let b = "https://cdn.example.invalid/b";
      assert_eq!(unique_links([a, b, a].map(str::to_owned)), [a, b]);
   }

   #[test]
   fn rejects_non_https_empty_and_injected_rows() {
      let input = [
         "",
         "https://",
         "http://example.invalid",
         "javascript:alert(1)",
         "https://example.invalid/a\nhttps://example.invalid/b",
         "https://example.invalid/a b",
         "https://example.invalid/a\0",
         "https:///abc",
         "https:// user@host.invalid/a",
         "https://user@host.invalid/a",
         "https://example.invalid/c",
      ]
      .map(str::to_owned);
      assert_eq!(unique_links(input), ["https://example.invalid/c"]);
   }

   #[test]
   fn no_links_is_empty() {
      assert!(unique_links(Vec::<String>::new()).is_empty());
   }
}
