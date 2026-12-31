// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(
   copies_explicit_transform_and_refuses_control_decoding,
   |app| {
      let row = app.action();
      let message = Message::new(900).saying("é +");
      assert!(row.shown_on(&message));
      row.press(&message);
      assert!(app.copied().is_empty());
      row.press_row(2, &message);
      row.press_row(5, &Message::new(901).saying("w6k="));
      row.press_row(5, &Message::new(902).saying("AA=="));
      assert_eq!(app.copied(), ["%C3%A9%20%2B", "é"]);
      assert!(app.requests().is_empty());
   }
);
