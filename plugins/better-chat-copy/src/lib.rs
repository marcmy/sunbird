//! SPDX-License-Identifier: EUPL-1.2
//! Inspired by marcmy's BetterChatCopy feature in Vencord.
//! https://github.com/marcmy/Vencord/tree/custom-plugins/src/plugins/betterChatCopy
//! Implemented anew against Sunbird's own typed SDK.

mod transcript;

use std::cell::{Cell, RefCell};

use sunbird::plugin::{
   discord::get_as,
   entities::Message,
   host::current_user,
   json::{Kind, Value},
   types::Icon,
   ui::{Action, Choice, MessageAction, add_message_action, copy, toast},
};
use transcript::{Direction, Entry, LIMIT, MAX_TEXT_BYTES, nearby, render};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "includeTimestamps",
      title = "Include timestamps",
      default = true
   )]
   timestamps: bool,
   #[setting(
      key = "includeAttachments",
      title = "Include attachment URLs",
      default = true
   )]
   attachments: bool,
   #[setting(key = "includeReplies", title = "Include reply author", default = true)]
   replies: bool,
}

thread_local! {
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static BUSY: Cell<bool> = const { Cell::new(false) };
}

fn text(value: &Value, field: &str) -> Option<String> {
   value.get(field)?.text()
}

fn author(value: &Value) -> String {
   value
      .get("author")
      .and_then(|author| {
         text(&author, "global_name")
            .filter(|name| !name.is_empty())
            .or_else(|| text(&author, "username"))
      })
      .filter(|name| !name.is_empty())
      .unwrap_or_else(|| "Unknown author".into())
}

/// Only accepts rows from the explicitly selected channel. No extra requests
/// for replies or attachments, and no message bodies are persisted.
fn decode(value: &Value, channel: u64, options: &Options) -> Option<Entry> {
   if value.get("channel_id")?.unsigned()? != channel {
      return None;
   }
   let id = value.get("id")?.unsigned()?;
   let attachments = if options.attachments {
      value
         .get("attachments")
         .map(|items| items.items())
         .unwrap_or_default()
         .iter()
         .filter_map(|attachment| text(attachment, "url"))
         .filter(|url| url.starts_with("https://"))
         .collect()
   } else {
      vec![]
   };
   let reply = if options.replies {
      value
         .get("referenced_message")
         .filter(|reply| reply.kind() == Kind::Object)
         .map(|reply| author(&reply))
   } else {
      None
   };
   Some(Entry {
      id,
      author: author(value),
      time: if options.timestamps {
         text(value, "timestamp")
      } else {
         None
      },
      content: text(value, "content").unwrap_or_default(),
      attachments,
      reply,
   })
}

struct Busy;
impl Drop for Busy {
   fn drop(&mut self) {
      BUSY.set(false);
   }
}

async fn copy_nearby(message: &Message, direction: Direction) {
   let Some(user) = current_user() else {
      toast("No active account");
      return;
   };
   let (Some(channel), Some(id)) = (message.channel(), message.id()) else {
      toast("Message is not available");
      return;
   };
   if BUSY.replace(true) {
      toast("Another copy is in progress");
      return;
   }
   let _busy = Busy;
   let options = Options::load();
   let Some(anchor) = decode(&message.json(), channel, &options).filter(|entry| entry.id == id)
   else {
      toast("Message is not available");
      return;
   };
   let result = get_as(
      user,
      format!(
         "/channels/{channel}/messages?limit={}&{}={id}",
         LIMIT - 1,
         direction.query()
      ),
   )
   .await;
   // An in-flight read must not copy data after a switch to another account.
   if current_user() != Some(user) {
      return;
   }
   let Ok(response) = result else {
      toast("Could not read nearby messages");
      return;
   };
   if response.status != 200 || response.body.len() > MAX_TEXT_BYTES {
      toast("Could not read nearby messages");
      return;
   }
   let Some(body) = Value::parse(&response.body).filter(|body| body.kind() == Kind::Array) else {
      toast("Could not read nearby messages");
      return;
   };
   let Some(entries) = body
      .items()
      .iter()
      .map(|value| decode(value, channel, &options))
      .collect::<Option<Vec<_>>>()
   else {
      toast("Could not read nearby messages");
      return;
   };
   let messages = nearby(anchor, entries, direction);
   let Some(transcript) = render(
      &messages,
      options.timestamps,
      options.attachments,
      options.replies,
   ) else {
      toast("Conversation is too large to copy");
      return;
   };
   copy(&transcript);
   toast(&format!("Copied {} messages", messages.len()));
}

struct BetterChatCopy;

#[sunbird_sdk::plugin(
   grants: [discord_read],
   settings: Options,
   description: "Copies up to 100 nearby messages in chronological order from their message menu",
   version: "0.1.0",
   author: "marcmy (feature), Sunbird fork contributors",
   enabled: false,
)]
impl Plugin for BetterChatCopy {
   async fn init() -> Result<(), String> {
      let label = |label: &str| Choice {
         label: label.to_owned(),
         icon: None,
         danger: false,
      };
      ACTION.set(Some(
         add_message_action(
            0,
            &MessageAction {
               row: Choice {
                  icon: Some(Icon::Mana("Copy".to_owned())),
                  ..label("Copy nearby messages")
               },
               priority: 0,
               conditional: false,
               children: vec![
                  label("Copy up to 100 ending here"),
                  label("Copy up to 100 starting here"),
               ],
            },
         )
         .map_err(|err| err.name())?,
      ));
      Ok(())
   }

   async fn message_action(_tag: u32, child: Option<u32>, message: &Message) {
      match child {
         None | Some(0) => copy_nearby(message, Direction::Before).await,
         Some(1) => copy_nearby(message, Direction::After).await,
         _ => {},
      }
   }
}
