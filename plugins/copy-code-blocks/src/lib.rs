//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord's Copy Code Blocks:
//! https://github.com/xMitzux/velacord/tree/main/plugins/copy-code-blocks
//! Independent Sunbird SDK implementation with a bounded local parser.

mod blocks;

use std::cell::RefCell;

use blocks::{extract, selected};
use sunbird::plugin::{
   entities::Message,
   host::current_user,
   ui::{Action, Choice, MessageAction, add_message_action, choose, copy, toast},
};

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn row(label: String) -> Choice {
   Choice {
      label,
      icon: None,
      danger: false,
   }
}

struct CopyCodeBlocks;

#[sunbird_sdk::plugin(
   grants: [],
   description: "Copy code from a message without its Markdown delimiters",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for CopyCodeBlocks {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: row("Copy code".into()),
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
         .is_some_and(|text| extract(&text).is_some_and(|blocks| !blocks.is_empty()))
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let text = message.content().unwrap_or_default();
      let Some(blocks) = extract(&text).filter(|blocks| !blocks.is_empty()) else {
         toast("No complete code blocks to copy");
         return;
      };
      let user = current_user();
      let choice = if blocks.len() == 1 {
         0
      } else {
         let mut choices = blocks
            .iter()
            .enumerate()
            .map(|(i, block)| {
               let label = match block.language {
                  Some(language) => format!("Block {} ({language})", i + 1),
                  None => format!("Block {}", i + 1),
               };
               row(label)
            })
            .collect::<Vec<_>>();
         choices.push(row("Copy all code blocks".into()));
         let Some(choice) = choose(Some("Copy which code?".into()), None, choices).await else {
            return;
         };
         if current_user() != user {
            return;
         }
         choice as usize
      };
      if let Some(code) = selected(&blocks, choice) {
         copy(&code);
         toast("Copied code");
      }
   }
}
