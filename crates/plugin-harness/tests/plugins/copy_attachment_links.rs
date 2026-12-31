// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Message, scenario};

scenario!(copies_all_message_attachments_without_requests, |app| {
   let row = app.action();
   assert!(!row.shown_on(&Message::new(900)));
   let message = Message::new(901).file("cat.png").file("notes.txt");
   assert!(row.shown_on(&message));
   row.press(&message);
   assert_eq!(
      app.copied(),
      [
         "https://cdn.discordapp.com/attachments/901/1/cat.png\nhttps://cdn.discordapp.com/attachments/901/2/notes.txt"
      ]
   );
   assert!(app.requests().is_empty());
});
