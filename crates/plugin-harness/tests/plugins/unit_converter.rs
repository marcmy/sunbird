// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(
   converts_visible_message_quantities_without_requests,
   |app| {
      let row = app.action();
      assert!(!row.shown_on(&Message::new(900).saying("5 in the morning")));
      let message = Message::new(901).saying("32°F and 10 km");
      assert!(row.shown_on(&message));
      row.press(&message);
      assert!(app.copied().is_empty());
      app.pick(0);
      row.press(&message);
      assert_eq!(
         app.copied(),
         ["Approximate results (rounded):\n32 °F = 0 °C\n10 km = 6.214 mi"]
      );
      assert!(app.requests().is_empty());
   }
);
