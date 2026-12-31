use phoenix_runtime::{
   Decoration,
   MenuSide,
};
use plugin_harness::{
   App,
   Channel,
   Event,
   Host,
   Message,
   Placement,
   Server,
   scenario,
};
use serde::Serialize;

const TRANSLATE: &str = "https://translation.googleapis.com/language/translate/v2";
const KAGI: &str = "https://translate.kagi.com/api/translate";
const TEST_CREDENTIAL: &str = "synthetic-translation-credential";

/// Google's documented Basic v2 answer to one translation.
#[derive(Serialize)]
struct Translated {
   data: TranslatedData,
}

#[derive(Serialize)]
struct TranslatedData {
   translations: [Translation; 1],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Translation {
   translated_text:          &'static str,
   detected_source_language: &'static str,
}

fn google(app: &App, translation: &'static str, source_language: &'static str) {
   app.setting("googleApiKey").text(TEST_CREDENTIAL);
   app.web(TRANSLATE, 200, &Translated {
      data: TranslatedData {
         translations: [Translation {
            translated_text:          translation,
            detected_source_language: source_language,
         }],
      },
   });
}

/// Kagi's answer to a translation.
#[derive(Serialize)]
struct KagiTranslated {
   translation:       &'static str,
   detected_language: Detected,
}

#[derive(Serialize)]
struct Detected {
   iso:   &'static str,
   label: &'static str,
}

fn kagi(app: &App, status: u16) {
   app.setting("service").pick("kagi");
   app.setting("kagiToken").text("synthetic-token");
   app.web(KAGI, status, &KagiTranslated {
      translation:       "hi there",
      detected_language: Detected {
         iso:   "es",
         label: "Español",
      },
   });
}

fn under(app: &App, message: u64) -> Vec<String> {
   app.decorations(Decoration::MessageContent, message)
      .iter()
      .map(|drawn| drawn.text())
      .collect()
}

scenario!(shows_only_on_a_message_with_text, |app| {
   let row = app.action();
   assert!(row.shown_on(&Message::new(900).saying("hola")));
   assert!(!row.shown_on(&Message::new(901)));
});

scenario!(puts_its_row_below_forward_where_the_client_can, |app| {
   let place = app.action().place();

   if !app.host().desktop() {
      assert_eq!(place, None);
   } else {
      assert_eq!(
         place,
         Some(Placement {
            side: MenuSide::After,
            row:  "forward".to_owned(),
         })
      );
   }
});

scenario!(draws_the_translation_under_the_message, |app| {
   google(app, "hello", "es");

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["hello (es)"]);
});

scenario!(translates_from_the_toolbar_while_the_setting_is_on, |app| {
   google(app, "hello", "es");
   assert!(app.message_buttons().is_empty());

   app.setting("hoverButton").switch(true);

   if matches!(app.host(), Host::Android | Host::Ios) {
      assert!(app.message_buttons().is_empty());
      app.action().press(&Message::new(900).saying("hola"));
   } else {
      let buttons = app.message_buttons();
      let [button] = &buttons[..] else {
         panic!("{} toolbar buttons", buttons.len());
      };
      assert!(!button.shown_on(&Message::new(901)));
      let message = Message::new(900).saying("hola");
      assert!(button.shown_on(&message));
      button.press(&message);
   }
   assert_eq!(under(app, 900), ["hello (es)"]);

   app.setting("hoverButton").switch(false);
   assert!(app.message_buttons().is_empty());
});

scenario!(says_when_the_message_is_in_the_target_language, |app| {
   google(app, "hello", "en");

   app.action().press(&Message::new(900).saying("hello"));

   assert_eq!(under(app, 900), ["Already in en"]);
});

scenario!(says_when_google_fails, |app| {
   app.setting("googleApiKey").text(TEST_CREDENTIAL);
   app.web(TRANSLATE, 500, &());

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Translation failed: Google Cloud answered 500"]);
});

scenario!(says_already_in_a_regional_variant_of_the_target, |app| {
   google(app, "¡hola!", "es-419");
   app.setting("target").text("es");

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Already in es-419"]);
});

/// Whether the client has menus on servers and channels; phones list them in
/// the settings instead.
fn has_menus(app: &App) -> bool {
   !matches!(app.host(), Host::Android | Host::Ios)
}

/// Presses `label` in the menu on `channel`, or on a phone edits the
/// Channels setting the way that row does.
fn on_channel(app: &App, label: &str, channel: Channel) {
   if !has_menus(app) {
      let list = if label == STOP { String::new() } else { channel.id().to_string() };
      app.setting("channels").text(&list);
      return;
   }
   let rows = app.channel_actions();
   let row = rows
      .iter()
      .find(|row| row.label() == label)
      .unwrap_or_else(|| panic!("no channel menu row {label}"));
   assert!(row.shown_on(channel), "{label} shows on the channel");
   row.press(channel);
}

/// Presses `label` in the menu on `server`, or on a phone edits the Servers
/// setting the way that row does.
fn on_server(app: &App, label: &str, server: Server) {
   if !has_menus(app) {
      let list = if label == STOP { String::new() } else { server.id().to_string() };
      app.setting("servers").text(&list);
      return;
   }
   let rows = app.server_actions();
   let row = rows
      .iter()
      .find(|row| row.label() == label)
      .unwrap_or_else(|| panic!("no server menu row {label}"));
   assert!(row.shown_on(server), "{label} shows on the server");
   row.press(server);
}

const TRANSLATE_NEW: &str = "Translate new messages";
const STOP: &str = "Stop translating new messages";

scenario!(translates_new_messages_in_channels_picked_from_their_menu, |app| {
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);
   let server = app.server();
   let picked = server.channel();
   let other = server.channel();
   on_channel(app, TRANSLATE_NEW, picked);

   app.gateway(
      Event::MessageCreate,
      &Message::new(900)
         .in_server(server)
         .in_channel(picked.id())
         .saying("hola"),
   );
   app.gateway(
      Event::MessageCreate,
      &Message::new(901)
         .in_server(server)
         .in_channel(other.id())
         .saying("hola"),
   );

   assert_eq!(under(app, 900), ["hello (es)"]);
   assert_eq!(under(app, 901), Vec::<String>::new());
});

scenario!(translates_new_messages_in_servers_picked_from_their_menu, |app| {
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);
   let picked = app.server();
   let other = app.server();
   on_server(app, TRANSLATE_NEW, picked);

   app.gateway(
      Event::MessageCreate,
      &Message::new(902)
         .in_server(picked)
         .in_channel(picked.channel().id())
         .saying("hola"),
   );
   app.gateway(
      Event::MessageCreate,
      &Message::new(905)
         .in_server(other)
         .in_channel(other.channel().id())
         .saying("hola"),
   );

   assert_eq!(under(app, 902), ["hello (es)"]);
   assert_eq!(under(app, 905), Vec::<String>::new());
});

scenario!(stops_translating_a_server_taken_off_from_its_menu, |app| {
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);
   let server = app.server();
   on_server(app, TRANSLATE_NEW, server);
   assert!(
      app.server_actions()
         .iter()
         .all(|row| row.label() != TRANSLATE_NEW || !row.shown_on(server)),
      "a picked server offers only to stop"
   );

   on_server(app, STOP, server);
   app.gateway(
      Event::MessageCreate,
      &Message::new(906)
         .in_server(server)
         .in_channel(server.channel().id())
         .saying("hola"),
   );

   assert_eq!(under(app, 906), Vec::<String>::new());
});

scenario!(stays_quiet_when_a_picked_channel_fails, |app| {
   app.setting("googleApiKey").text(TEST_CREDENTIAL);
   app.setting("googleAutomatic").switch(true);
   app.web(TRANSLATE, 500, &());
   let server = app.server();
   let channel = server.channel();
   on_channel(app, TRANSLATE_NEW, channel);

   app.gateway(
      Event::MessageCreate,
      &Message::new(900)
         .in_server(server)
         .in_channel(channel.id())
         .saying("hola"),
   );

   assert_eq!(under(app, 900), Vec::<String>::new());
});

scenario!(translates_through_kagi_with_a_token, |app| {
   kagi(app, 200);

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["hi there (Español)"]);
});

scenario!(says_when_kagi_rejects_the_token, |app| {
   kagi(app, 401);

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), [
      "Translation failed: Kagi rejected the session token"
   ]);
});

scenario!(does_not_fall_back_once_kagi_runs_out_of_quota, |app| {
   kagi(app, 429);
   google(app, "hello", "es");

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Translation failed: Kagi quota exceeded"]);
   assert_eq!(app.fetched().len(), 1);
   assert!(app.fetched()[0].starts_with(KAGI));
});

scenario!(does_not_fall_back_for_kagi_without_a_token, |app| {
   app.setting("service").pick("kagi");
   google(app, "hello", "es");

   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Translation failed: Kagi is selected without a session token"]);
   assert!(app.fetched().is_empty());
});

scenario!(google_requires_explicit_credential, |app| {
   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Translation failed: Google Cloud is selected without an API key"]);
   assert!(app.fetched().is_empty());
});

scenario!(google_rejects_credential_with_invalid_header_characters, |app| {
   app.setting("googleApiKey").text("synthetic\r\nheader");
   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(under(app, 900), ["Translation failed: Google Cloud API key has invalid characters"]);
   assert!(app.fetched().is_empty());
});

scenario!(google_posts_plain_text_with_credential_only_in_header, |app| {
   google(app, "hello", "es");
   app.action().press(&Message::new(900).saying("hola & <amigo>"));

   let requests = app.raw_requests();
   let google_requests: Vec<_> = requests.iter()
      .filter(|r| r.url.starts_with("https://")).collect();
   let [request] = &google_requests[..] else { panic!("expected one request"); };
   assert_eq!(request.url, TRANSLATE);
   assert_eq!(request.method, "POST");
   assert!(request.headers.iter().any(|(k,v)| k.eq_ignore_ascii_case("x-goog-api-key") && v == TEST_CREDENTIAL));
   let body: serde_json::Value = serde_json::from_slice(&request.body).unwrap();
   assert_eq!(body, serde_json::json!({"q":["hola & <amigo>"],"target":"en","format":"text"}));
   assert!(!String::from_utf8_lossy(&request.body).contains(TEST_CREDENTIAL));
   assert_eq!(under(app, 900), ["hello (es)"]);
});

scenario!(google_refuses_redirects, |app| {
   google(app, "hello", "es");
   app.redirect(TRANSLATE, "https://unrelated.invalid/forward");
   app.action().press(&Message::new(900).saying("hola"));

   assert_eq!(app.fetched(), [TRANSLATE]);
   assert_eq!(under(app, 900), ["Translation failed: Google Cloud request failed (redirects are not allowed)"]);
});

scenario!(google_automatic_is_off_until_explicitly_enabled, |app| {
   google(app, "hello", "es");
   let server = app.server();
   let channel = server.channel();
   on_channel(app, TRANSLATE_NEW, channel);
   let message = |id| Message::new(id).in_server(server).in_channel(channel.id()).saying("hola");

   app.gateway(Event::MessageCreate, &message(900));
   assert!(app.fetched().is_empty());
   assert!(under(app, 900).is_empty());

   app.setting("googleAutomatic").switch(true);
   app.gateway(Event::MessageCreate, &message(901));
   assert_eq!(app.fetched(), [TRANSLATE]);
   assert_eq!(under(app, 901), ["hello (es)"]);
});

scenario!(kagi_same_language_does_not_call_google, |app| {
   kagi(app, 200);
   google(app, "hello", "es");
   app.setting("target").text("es");
   app.action().press(&Message::new(900).saying("hola"));
   assert_eq!(under(app, 900), ["Already in Español"]);
   assert_eq!(app.fetched().len(), 1);
   assert!(app.fetched()[0].starts_with(KAGI));
});

scenario!(leaves_new_messages_when_kagi_has_no_token, |app| {
   app.setting("service").pick("kagi");
   let server = app.server();
   on_server(app, TRANSLATE_NEW, server);
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);

   app.gateway(
      Event::MessageCreate,
      &Message::new(903)
         .in_server(server)
         .in_channel(server.channel().id())
         .saying("hola"),
   );

   assert_eq!(under(app, 903), Vec::<String>::new());
   assert!(app.fetched().is_empty());
});

scenario!(leaves_new_messages_once_kagi_runs_out_of_quota, |app| {
   kagi(app, 429);
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);
   let server = app.server();
   let channel = server.channel();
   on_channel(app, TRANSLATE_NEW, channel);

   app.gateway(
      Event::MessageCreate,
      &Message::new(904)
         .in_server(server)
         .in_channel(channel.id())
         .saying("hola"),
   );

   assert_eq!(under(app, 904), Vec::<String>::new());
   assert_eq!(app.fetched().len(), 1);
   assert!(app.fetched()[0].starts_with(KAGI));
});

// The menus and the Channels setting edit one list: a channel picked from its
// menu stops when the setting is cleared, and a typed one shows Stop.
scenario!(menus_and_the_setting_edit_the_same_list, |app| {
   google(app, "hello", "es");
   app.setting("googleAutomatic").switch(true);
   let server = app.server();
   let menu = server.channel();
   let typed = server.channel();
   on_channel(app, TRANSLATE_NEW, menu);
   app.setting("channels").text(&typed.id().to_string());
   if has_menus(app) {
      assert!(
         app.channel_actions()
            .iter()
            .any(|row| row.label() == STOP && row.shown_on(typed)),
         "a typed channel offers to stop"
      );
   }

   for (id, channel) in [(907, menu), (908, typed)] {
      app.gateway(
         Event::MessageCreate,
         &Message::new(id)
            .in_server(server)
            .in_channel(channel.id())
            .saying("hola"),
      );
   }

   assert_eq!(under(app, 907), Vec::<String>::new(), "the setting replaced the list");
   assert_eq!(under(app, 908), ["hello (es)"]);
});
