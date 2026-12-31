// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(shows_and_copies_local_statistics_only_on_request, |app| {
   let row = app.action();
   assert!(!row.shown_on(&Message::new(900)));
   let message = Message::new(901).saying("é 💡");
   assert!(row.shown_on(&message));
   row.press(&message);
   assert!(app.copied().is_empty());
   app.pick(0);
   row.press(&message);
   let values = app.copied();
   assert_eq!(values.len(), 1);
   assert!(values[0].contains("Characters (Unicode scalars): 3"));
   assert!(values[0].contains("UTF-16 units: 4"));
   assert!(app.requests().is_empty());
});
