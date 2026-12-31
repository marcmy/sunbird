//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord's CopyMessageTimestamp feature (EUPL-1.2).
//! https://github.com/xMitzux/velacord/tree/main/plugins/copy-message-timestamp
//! Independent Sunbird SDK implementation; no Velacord code imported.

mod timestamp;

use std::cell::RefCell;

use sunbird::plugin::{
   entities::Message,
   ui::{Action, Choice, MessageAction, add_message_action, copy, toast},
};
use timestamp::{FORMATS, markup};

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

struct CopyMessageTimestamp;

#[sunbird_sdk::plugin(
   grants: [],
   description: "Copies the sent time of a message as a Discord timestamp",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for CopyMessageTimestamp {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: Choice {
                  label: "Copy message timestamp".into(),
                  icon: None,
                  danger: false,
               },
               priority: 0,
               conditional: true,
               children: FORMATS
                  .iter()
                  .map(|(label, _)| Choice {
                     label: (*label).into(),
                     icon: None,
                     danger: false,
                  })
                  .collect(),
            },
         )
         .map_err(|err| err.name())?,
      ));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message.id().is_some()
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(id) = message.id() else {
         return;
      };
      let index = child.unwrap_or(0) as usize;
      if let Some(text) = markup(id, index) {
         copy(&text);
         toast("Timestamp copied");
      }
   }
}
