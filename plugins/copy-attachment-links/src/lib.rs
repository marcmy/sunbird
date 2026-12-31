//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by Velacord's Copy Attachment Links feature:
//! https://github.com/xMitzux/velacord/tree/main/plugins/copy-attachment-links
//! Implemented against Sunbird's native SDK, no external code incorporated.

mod links;

use std::cell::RefCell;

use links::unique_links;
use sunbird::plugin::{
   entities::Message,
   ui::{Action, Choice, MessageAction, add_message_action, copy, toast},
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "includeEmbeds",
      title = "Include embed media links",
      description = "Also copy image and video URLs from link previews already on the message",
      default = false
   )]
   include_embeds: bool,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
}

fn message_links(message: &Message, include_embeds: bool) -> Vec<String> {
   let mut links = message
      .attachments()
      .iter()
      .filter_map(|attachment| attachment.url())
      .collect::<Vec<_>>();
   if include_embeds {
      for embed in message.embeds() {
         links.extend(
            [embed.image(), embed.video()]
               .into_iter()
               .flatten()
               .filter_map(|media| media.url()),
         );
      }
   }
   unique_links(links)
}

struct CopyAttachmentLinks;

#[sunbird_sdk::plugin(
   grants: [],
   settings: Options,
   description: "Adds a message menu row to copy all attached file URLs",
   version: "0.1.0",
   author: "Sunbird fork contributors (inspired by Velacord)",
   enabled: false,
)]
impl Plugin for CopyAttachmentLinks {
   async fn init() -> Result<(), String> {
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: Choice {
                  label: "Copy attachment links".into(),
                  icon: None,
                  danger: false,
               },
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
      !message_links(message, Options::load().include_embeds).is_empty()
   }

   async fn message_action(_tag: u32, _child: Option<u32>, message: &Message) {
      let links = message_links(message, Options::load().include_embeds);
      if links.is_empty() {
         toast("No attachment links to copy");
         return;
      }
      copy(&links.join("\n"));
      toast(&format!("Copied {} attachment link(s)", links.len()));
   }
}
