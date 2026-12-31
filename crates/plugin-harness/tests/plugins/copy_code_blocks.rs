// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(
   copies_single_fenced_block_without_delimiters_or_network,
   |app| {
      let row = app.action();
      assert!(!row.shown_on(&Message::new(900).saying("plain text")));
      let message = Message::new(901).saying("```rust\n  let x = 1;\n```");
      assert!(row.shown_on(&message));
      row.press(&message);
      assert_eq!(app.copied(), ["  let x = 1;"]);
      assert!(app.requests().is_empty());
   }
);

scenario!(
   copies_selected_or_all_blocks_and_respects_cancellation,
   |app| {
      let message = Message::new(900).saying("`one` then `two`");
      let row = app.action();
      row.press(&message);
      assert!(app.copied().is_empty());
      app.pick(1);
      row.press(&message);
      app.pick(2);
      row.press(&message);
      assert_eq!(app.copied(), ["two", "one\n\ntwo"]);
      assert!(app.requests().is_empty());
   }
);
