//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord Text Stats:
//! https://github.com/xMitzux/velacord/tree/388c0b1762fd1d482cb493085f0d8383276f1d56/plugins/text-stats
//! Independent Sunbird SDK implementation; no external source incorporated.

mod stats;
use std::cell::RefCell;
use sunbird::plugin::{
   entities::Message,
   host::current_user,
   ui::{Action, Choice, MessageAction, add_message_action, choose, copy, toast},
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
struct TextStats;

#[sunbird_sdk::plugin(
   grants: [],
   description: "Show local counts and estimated reading time for a selected text message",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for TextStats {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: choice("Text statistics"),
               priority: 0,
               conditional: true,
               children: vec![],
            },
         )
         .map_err(|err| err.name())?,
      ));
      Ok(())
   }

   fn action_visible(_tag: u32, message: &Message) -> bool {
      message
         .content()
         .is_some_and(|text| !text.is_empty() && text.len() <= stats::MAX_BYTES)
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(numbers) = message
         .content()
         .filter(|text| !text.is_empty())
         .and_then(|text| stats::stats(&text))
      else {
         return;
      };
      let summary = numbers.summary();
      let user = current_user();
      if choose(
         Some("Text statistics".into()),
         Some(summary.clone()),
         vec![choice("Copy summary"), choice("Close")],
      )
      .await
         == Some(0)
         && current_user() == user
      {
         copy(&summary);
         toast("Copied text statistics");
      }
   }
}
