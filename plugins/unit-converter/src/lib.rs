//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord Unit Converter:
//! https://github.com/xMitzux/velacord/tree/388c0b1762fd1d482cb493085f0d8383276f1d56/plugins/unit-converter
//! Independent on-demand implementation, no external source incorporated.

mod units;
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
struct UnitConverter;
#[sunbird_sdk::plugin(
   grants: [],
   description: "Convert common metric, imperial and temperature quantities in a selected message",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for UnitConverter {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: choice("Convert units"),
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
         .is_some_and(|text| units::conversions(&text).is_some_and(|rows| !rows.is_empty()))
   }
   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let Some(rows) = message
         .content()
         .and_then(|text| units::conversions(&text))
         .filter(|rows| !rows.is_empty())
      else {
         return;
      };
      let summary = format!("Approximate results (rounded):\n{}", rows.join("\n"));
      let user = current_user();
      if choose(
         Some("Unit conversions".into()),
         Some(summary.clone()),
         vec![choice("Copy results"), choice("Close")],
      )
      .await
         == Some(0)
         && current_user() == user
      {
         copy(&summary);
         toast("Copied conversions");
      }
   }
}
