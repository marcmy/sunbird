//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord Text Encoder:
//! https://github.com/xMitzux/velacord/tree/388c0b1762fd1d482cb493085f0d8383276f1d56/plugins/text-encoder
//! Independent bounded hex/percent/base64 subset; transforms are never executed or sent.

mod encoding;
use std::cell::RefCell;
use sunbird::plugin::{
   entities::Message,
   ui::{Action, Choice, MessageAction, add_message_action, copy, toast},
};
thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}
fn choice(label: &str) -> Choice {
   Choice {
      label: label.into(),
      icon: None,
      danger: false,
   }
}
struct TextEncoder;
#[sunbird_sdk::plugin(
   grants: [],
   description: "Copy selected message text as hex, base64 or percent-encoded UTF-8, or decode it locally",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for TextEncoder {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: choice("Copy transformed text"),
               priority: 0,
               conditional: true,
               children: encoding::LABELS.iter().map(|label| choice(label)).collect(),
            },
         )
         .map_err(|err| err.name())?,
      ));
      Ok(())
   }
   fn action_visible(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| !text.is_empty() && text.len() <= encoding::MAX_INPUT)
   }
   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      let Some(index) = child else {
         return;
      };
      let Some(output) = message
         .content()
         .and_then(|text| encoding::transform(&text, index as usize))
      else {
         toast("Cannot transform this text");
         return;
      };
      copy(&output);
      toast("Copied transformed text");
   }
}
