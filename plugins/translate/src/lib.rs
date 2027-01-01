use std::cell::{
   Cell,
   RefCell,
};

use sunbird::plugin::{
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
      fetch,
      fetch_with_redirects,
   },
   log::{
      Level,
      write,
   },
   settings,
   types::Icon,
   ui::{
      Action,
      Choice as UiChoice,
      Decorator,
      MenuAction,
      MenuSide,
      MenuTarget,
      MessageAction,
      Piece,
      Rendered,
      UiError,
      add_menu_action,
      add_message_action,
      add_message_button,
      decorate,
      toast,
   },
};
use sunbird_sdk::{
   Decoration,
   Event,
   MenuRow,
};

#[derive(Clone, Copy, sunbird_sdk::Choice)]
enum Service {
   #[choice(value = "google", label = "Google Cloud Translation (own API key)")]
   Google,
   #[choice(value = "kagi", label = "Kagi, standard quality")]
   Kagi,
   #[choice(
      value = "kagi-best",
      label = "Kagi, best quality (about 10x the usage)"
   )]
   KagiBest,
}

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "channels",
      title = "Channels",
      description = "Channel IDs whose new messages are translated, separated by commas. On \
                     desktop, Translate new messages in a channel's menu adds it here",
      default = ""
   )]
   channels:     String,
   #[setting(
      key = "servers",
      title = "Servers",
      description = "Server IDs whose new messages are translated in every channel, separated by \
                     commas. On desktop, Translate new messages in a server's menu adds it here. \
                     A few are translated at a time, and the rest of a busy server's are skipped",
      default = ""
   )]
   servers:      String,
   #[setting(
      key = "target",
      title = "Target language",
      description = "Language code to translate into, like en or de",
      default = "en"
   )]
   target:       String,
   #[setting(
      key = "service",
      title = "Service",
      description = "Messages are sent only to the selected service. Google Cloud requires your own \
                     API key and may bill your Google Cloud project",
      default = Service::Google
   )]
   service:      Service,
   #[setting(
      key = "googleApiKey",
      title = "Google Cloud API key",
      description = "Your own key restricted to Cloud Translation API (Basic v2). Requests may be billed. \
                     Google is unavailable where redirects cannot be refused safely, including iOS",
      default = "",
      secret
   )]
   google_api_key: String,
   #[setting(
      key = "googleAutomatic",
      title = "Allow automatic Google Cloud translation",
      description = "Opt in to potentially billed requests for new messages in listed channels and servers",
      default = false
   )]
   google_automatic: bool,
   #[setting(
      key = "kagiToken",
      title = "Kagi session token",
      description = "The token from the Session Link in kagi.com/settings/user_details",
      default = "",
      secret
   )]
   kagi_token:   String,
   #[setting(
      key = "hoverButton",
      title = "Hover button",
      description = "Also show Translate in the toolbar over a hovered message (Desktop)",
      default = false
   )]
   hover_button: bool,
}

const MAX_NOTES: usize = 512;
/// New messages from listed servers outside the listed channels translated at
/// once. The rest are skipped, so a busy server never holds the callbacks
/// listed channels need.
const MAX_UNLISTED: usize = 4;

#[derive(sunbird_sdk::ToJson)]
struct GoogleBody {
   q: Vec<String>,
   target: String,
   format: String,
}

#[derive(sunbird_sdk::FromJson)]
struct GoogleResponse {
   data: GoogleData,
}

#[derive(sunbird_sdk::FromJson)]
struct GoogleData {
   translations: Vec<GoogleTranslation>,
}

#[derive(sunbird_sdk::FromJson)]
struct GoogleTranslation {
   #[json(rename = "translatedText")]
   translated_text: String,
   #[json(rename = "detectedSourceLanguage")]
   source_language: String,
}

#[derive(sunbird_sdk::FromJson)]
struct KagiResponse {
   translation:       String,
   #[json(rename = "detected_language")]
   detected_language: Option<KagiLanguage>,
}

#[derive(sunbird_sdk::FromJson)]
struct KagiLanguage {
   iso:   String,
   label: String,
}

#[derive(sunbird_sdk::ToJson)]
struct KagiBody {
   text:            String,
   #[json(rename = "source_lang")]
   source_lang:     String,
   #[json(rename = "target_lang")]
   target_lang:     String,
   #[json(rename = "skip_definition")]
   skip_definition: bool,
   model:           String,
}

struct Translation {
   text:  String,
   from:  String,
   label: String,
}

thread_local! {
   static NOTES: RefCell<Vec<(u64, String)>> = const { RefCell::new(Vec::new()) };
   static DECORATOR: RefCell<Option<Decorator>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Option<Subscription>> = const { RefCell::new(None) };
   static ACTION: RefCell<Option<Action>> = const { RefCell::new(None) };
   static BUTTON: RefCell<Option<Action>> = const { RefCell::new(None) };
   static UNLISTED: Cell<usize> = const { Cell::new(0) };
   static MENUS: RefCell<Vec<Action>> = const { RefCell::new(Vec::new()) };
}

/// The settings listing the servers and channels whose new messages are
/// translated. Their menus edit the same lists.
const SERVERS: &str = "servers";
const CHANNELS: &str = "channels";

/// The menu rows that add or take off the server or channel they are on.
const ADD_SERVER: u32 = 10;
const DROP_SERVER: u32 = 11;
const ADD_CHANNEL: u32 = 12;
const DROP_CHANNEL: u32 = 13;

/// The IDs listed in setting `key`.
fn chosen(key: &str) -> Vec<u64> {
   let options = Options::load();
   ids(if key == SERVERS {
      &options.servers
   } else {
      &options.channels
   })
}

fn ids(list: &str) -> Vec<u64> {
   list
      .split(',')
      .filter_map(|part| part.trim().parse::<u64>().ok())
      .collect()
}

fn keep_chosen(key: &str, ids: &[u64]) {
   let list = ids.iter().map(u64::to_string).collect::<Vec<_>>().join(",");
   settings::set(key, &settings::Value::Text(list));
}

/// Adds `id` to setting `key`'s list, or takes it off.
fn pick(key: &str, id: u64, on: bool) {
   let mut list = chosen(key);
   list.retain(|known| *known != id);
   if on {
      list.push(id);
   }
   keep_chosen(key, &list);
}

fn menu_row(tag: u32, target: MenuTarget, label: &str) -> Option<Action> {
   let action = MenuAction {
      row:         UiChoice {
         label:  label.to_owned(),
         icon:   None,
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![],
   };
   match add_menu_action(tag, target, &action) {
      Ok(row) => Some(row),
      // Phones have no server or channel menu.
      Err(UiError::NotOnThisPlatform) => None,
      Err(err) => {
         write(Level::Warn, &format!("no {label} row: {}", err.name()));
         None
      },
   }
}

/// A translation of a new message from a listed server outside the listed
/// channels, counted while it runs.
struct Unlisted;

impl Unlisted {
   fn start() -> Option<Self> {
      UNLISTED.with(|running| {
         (running.get() < MAX_UNLISTED).then(|| {
            running.set(running.get() + 1);
            Self
         })
      })
   }
}

impl Drop for Unlisted {
   fn drop(&mut self) {
      UNLISTED.with(|running| running.set(running.get().saturating_sub(1)));
   }
}

fn base_language(code: &str) -> String {
   code.split('-').next().unwrap_or(code).to_ascii_lowercase()
}

/// Cloud Translation Basic v2: POST plain text and keep the API key out
/// of the URL. The host must refuse all redirects; a platform that cannot
/// guarantee this refuses the request instead of exposing the key.
async fn google(key: &str, text: &str, target: &str) -> Result<Translation, String> {
   if key.is_empty() {
      return Err("Google Cloud is selected without an API key".to_owned());
   }
   // HTTP header values must not contain controls or whitespace.
   if !key.bytes().all(|byte| byte.is_ascii_graphic()) {
      return Err("Google Cloud API key has invalid characters".to_owned());
   }
   let body = GoogleBody {
      q: vec![text.to_owned()],
      target: target.to_owned(),
      format: "text".to_owned(),
   }
   .to_json();
   let response = fetch_with_redirects(
      HttpRequest {
         method: HttpMethod::Post,
         url: "https://translation.googleapis.com/language/translate/v2".to_owned(),
         headers: vec![
            ("Content-Type".to_owned(), "application/json".to_owned()),
            ("x-goog-api-key".to_owned(), key.to_owned()),
         ],
         body: Some(body.into_bytes()),
      },
      vec![],
   )
   .await
   .map_err(|_| "Google Cloud request failed (redirects are not allowed)".to_owned())?;
   if response.status != 200 {
      return Err(format!("Google Cloud answered {}", response.status));
   }
   let body = String::from_utf8_lossy(&response.body);
   let Some(parsed) = GoogleResponse::parse(&body) else {
      return Err("Google Cloud answered something that is not a translation".to_owned());
   };
   let [entry]: [GoogleTranslation; 1] = parsed
      .data
      .translations
      .try_into()
      .map_err(|_| "Google Cloud answered with the wrong number of translations".to_owned())?;
   // No second, potentially billed language-name request.
   Ok(Translation {
      text: entry.translated_text,
      label: entry.source_language.clone(),
      from: entry.source_language,
   })
}

/// Translates through the selected Kagi model, with no service fallback.
async fn kagi(token: &str, best: bool, text: &str, target: &str) -> Result<Translation, String> {
   let body = KagiBody {
      text: text.to_owned(),
      source_lang: "auto".to_owned(),
      target_lang: target.to_owned(),
      skip_definition: true,
      model: if best {
         "best".to_owned()
      } else {
         "standard".to_owned()
      },
   }
   .to_json();
   let response = fetch(HttpRequest {
      method: HttpMethod::Post,
      url: format!(
         "https://translate.kagi.com/api/translate?token={}",
         url_encode(token)
      ),
      headers: vec![("Content-Type".to_owned(), "application/json".to_owned())],
      body: Some(body.into_bytes()),
   })
   .await
   .map_err(|_| "Kagi request failed".to_owned())?;
   match response.status {
      200 => {},
      429 => return Err("Kagi quota exceeded".to_owned()),
      401 | 403 => return Err("Kagi rejected the session token".to_owned()),
      status => return Err(format!("Kagi answered {status}")),
   }
   let body = String::from_utf8_lossy(&response.body);
   let Some(parsed) = KagiResponse::parse(&body) else {
      return Err("Kagi answered something that is not JSON".to_owned());
   };
   let detected = parsed.detected_language;
   Ok(Translation {
      text: parsed.translation,
      from: detected
         .as_ref()
         .map(|lang| lang.iso.clone())
         .unwrap_or_default(),
      label: detected.map(|lang| lang.label).unwrap_or_default(),
   })
}

/// Translates through the selected service only. Automatic Google requests
/// require an additional explicit opt-in because previously configured channels
/// can otherwise silently generate charges when a new API key is supplied.
async fn translate(
   text: &str,
   target: &str,
   options: &Options,
   automatic: bool,
) -> Result<Translation, String> {
   let best = match options.service {
      Service::Google => {
         if automatic && !options.google_automatic {
            return Err("Automatic Google Cloud translation is not enabled".to_owned());
         }
         return google(options.google_api_key.trim(), text, target).await;
      },
      Service::Kagi => false,
      Service::KagiBest => true,
   };
   let token = options.kagi_token.trim();
   if token.is_empty() {
      return Err("Kagi is selected without a session token".to_owned());
   }
   kagi(token, best, text, target).await
}

fn url_encode(value: &str) -> String {
   let mut out = String::with_capacity(value.len());
   for byte in value.as_bytes() {
      match *byte {
         b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
            out.push(*byte as char)
         },
         _ => out.push_str(&format!("%{byte:02X}")),
      }
   }
   out
}

fn show_under(id: u64, text: String) {
   NOTES.with_borrow_mut(|notes| {
      notes.retain(|(key, _)| *key != id);
      notes.push((id, text));
      if notes.len() > MAX_NOTES {
         notes.remove(0);
      }
   });
   DECORATOR.with_borrow(|slot| {
      if let Some(decorator) = slot.as_ref() {
         decorator.invalidate(Some(id));
      }
   });
}

/// Translates message `id` and draws the result under it. An `automatic`
/// translation of a new message stays with the selected service and only logs
/// what went wrong.
async fn translate_message(id: u64, content: &str, automatic: bool) {
   if content.trim().is_empty() {
      return;
   }
   let options = Options::load();
   let target = options.target.trim();
   let target = if target.is_empty() { "en" } else { target };
   let translation = match translate(content.trim(), target, &options, automatic).await {
      Ok(translation) => translation,
      Err(err) => {
         if !automatic {
            show_under(id, format!("Translation failed: {err}"));
         } else {
            write(Level::Warn, &format!("translating {id}: {err}"));
         }
         return;
      },
   };
   if base_language(&translation.from) == base_language(target)
      || translation.text.trim() == content.trim()
   {
      if !automatic {
         let name = if base_language(&translation.from) == base_language(target)
            && !translation.label.is_empty()
         {
            translation.label.as_str()
         } else {
            target
         };
         show_under(id, format!("Already in {name}"));
      }
      return;
   }
   show_under(id, format!("{} ({})", translation.text, translation.label));
}

/// The Translate row, also the hover button with its tooltip and icon.
fn translate_action() -> MessageAction {
   MessageAction {
      row:         UiChoice {
         label:  "Translate".to_owned(),
         icon:   Some(Icon::Mana("Language".to_owned())),
         danger: false,
      },
      priority:    0,
      conditional: true,
      children:    vec![],
   }
}

/// Adds or removes the hover button. Phones have none, so a refusal only logs.
fn show_button(on: bool) {
   if !on {
      BUTTON.set(None);
      return;
   }
   if BUTTON.with_borrow(Option::is_some) {
      return;
   }
   match add_message_button(0, &translate_action()) {
      Ok(button) => BUTTON.set(Some(button)),
      Err(err) => write(Level::Warn, &format!("no hover button: {err:?}")),
   }
}

struct Translate;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [gateway, http],
   description: "Translates messages from the message menu, or every message in selected servers and channels, using Kagi or Google",
   version: "0.4.2",
   author: "amaanq",
   // The first loader with ui.add_message_button, newer than settings.set, which
   // the menus write through.
   min_sunbird: "2026.12.20.1653",
)]
impl Plugin for Translate {
   async fn init() -> Result<(), String> {
      let subscription = subscribe(0, Event::MessageCreate.name(), Filter {
         channel: None,
         guild:   None,
         author:  None,
      })?;
      let decorator = decorate(0, Decoration::MessageContent.name(), 0)?;
      let action = add_message_action(0, &translate_action())?;
      // Phones have only the top of the menu to offer. Loaders without the name
      // refuse it, and the row stays at the end, where a message without Forward
      // has it too.
      if action.place(MenuSide::After, MenuRow::Forward.name()) == Err(UiError::NotOnThisPlatform) {
         let _ = action.place(MenuSide::Before, MenuRow::First.name());
      }
      DECORATOR.set(Some(decorator));
      HOOKS.set(Some(subscription));
      ACTION.set(Some(action));
      MENUS.set(
         [
            (ADD_SERVER, MenuTarget::Guild, "Translate new messages"),
            (
               DROP_SERVER,
               MenuTarget::Guild,
               "Stop translating new messages",
            ),
            (ADD_CHANNEL, MenuTarget::Channel, "Translate new messages"),
            (
               DROP_CHANNEL,
               MenuTarget::Channel,
               "Stop translating new messages",
            ),
         ]
         .into_iter()
         .filter_map(|(tag, target, label)| menu_row(tag, target, label))
         .collect(),
      );
      show_button(Options::load().hover_button);
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      show_button(options.hover_button);
   }

   fn menu_action_visible(tag: u32, _target: MenuTarget, id: u64) -> bool {
      match tag {
         ADD_SERVER => !chosen(SERVERS).contains(&id),
         DROP_SERVER => chosen(SERVERS).contains(&id),
         ADD_CHANNEL => !chosen(CHANNELS).contains(&id),
         DROP_CHANNEL => chosen(CHANNELS).contains(&id),
         _ => false,
      }
   }

   async fn menu_action(tag: u32, _child: Option<u32>, _target: MenuTarget, id: u64) {
      let (key, on, done) = match tag {
         ADD_SERVER => (SERVERS, true, "New messages in this server are translated"),
         DROP_SERVER => (SERVERS, false, "Stopped translating this server"),
         ADD_CHANNEL => {
            (
               CHANNELS,
               true,
               "New messages in this channel are translated",
            )
         },
         DROP_CHANNEL => (CHANNELS, false, "Stopped translating this channel"),
         _ => return,
      };
      pick(key, id, on);
      toast(done);
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let Some(message) = payload.message() else {
         return;
      };
      let Some(id) = message.id() else {
         return;
      };
      let Some(channel) = message.channel() else {
         return;
      };
      let listed = chosen(CHANNELS).contains(&channel);
      if !listed
         && !message
            .guild()
            .is_some_and(|guild| chosen(SERVERS).contains(&guild))
      {
         return;
      }
      let running = if listed {
         None
      } else {
         let Some(running) = Unlisted::start() else {
            write(
               Level::Warn,
               &format!("skipped {id}: {MAX_UNLISTED} server messages are already translating"),
            );
            return;
         };
         Some(running)
      };
      let content = message.content().unwrap_or_default();
      translate_message(id, &content, true).await;
      drop(running);
   }

   fn action_visible(_tag: u32, message: &sunbird::plugin::entities::Message) -> bool {
      message
         .content()
         .is_some_and(|content| !content.trim().is_empty())
   }

   async fn message_action(
      _tag: u32,
      _child: Option<u32>,
      message: &sunbird::plugin::entities::Message,
   ) {
      let Some(id) = message.id() else {
         return;
      };
      let content = message.content().unwrap_or_default();
      translate_message(id, &content, false).await;
   }

   fn render(_tag: u32, id: u64) -> Option<Rendered> {
      NOTES.with_borrow(|notes| {
         notes.iter().find(|(key, _)| *key == id).map(|(_, text)| {
            Rendered {
               pieces: vec![Piece {
                  text:  text.clone(),
                  color: None,
                  icons: vec![],
               }],
               tint:   None,
            }
         })
      })
   }
}
