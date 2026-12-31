// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(
   copies_the_chosen_timestamp_format_without_network_requests,
   |app| {
      let message = Message::new((1999 << 22) | 0x3FFFFF);
      let row = app.action();
      assert!(row.shown_on(&message));
      row.press_row(6, &message);
      row.press_row(2, &message);
      assert_eq!(app.copied(), ["<t:1420070401:R>", "<t:1420070401:t>"]);
      assert!(app.requests().is_empty());
   }
);
