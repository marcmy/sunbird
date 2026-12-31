// SPDX-License-Identifier: EUPL-1.2
use plugin_harness::{Api, Message, scenario};

scenario!(copies_nearby_messages_in_order_on_explicit_press, |app| {
   let request = Api::Messages { channel: 77 };
   app.reply_with(
      request.clone(),
      200,
      &[
         Message::new(10).in_channel(77).saying("second"),
         Message::new(9).in_channel(77).saying("first"),
         Message::new(9).in_channel(77).saying("first"),
      ],
   );
   let anchor = Message::new(11).in_channel(77).saying("last");
   assert!(app.requests().is_empty());
   app.setting("includeTimestamps").switch(false);
   app.action().press_row(0, &anchor);
   assert_eq!(app.requests(), [request]);
   let raw = app.raw_requests();
   assert_eq!(raw.len(), 1);
   assert_eq!(raw[0].method, "GET");
   assert_eq!(raw[0].url, "/channels/77/messages?limit=99&before=11");
   assert_eq!(raw[0].user, Some(app.me()));
   assert_eq!(
      app.copied(),
      ["someone:\nfirst\n\nsomeone:\nsecond\n\nsomeone:\nlast"]
   );
});

scenario!(refuses_forbidden_or_wrong_channel_reads, |app| {
   let request = Api::Messages { channel: 77 };
   let anchor = Message::new(11).in_channel(77).saying("anchor");
   app.reply(request.clone(), 403);
   app.action().press_row(0, &anchor);
   assert!(app.copied().is_empty());
   app.reply_with(
      request,
      200,
      &[Message::new(12).in_channel(88).saying("other")],
   );
   app.action().press_row(1, &anchor);
   assert!(app.copied().is_empty());
});
