//! Message body extraction and message-type resolution.
//!
//! This layer is independent of protobuf types: callers map wire fields into
//! [`MessageKind`] and [`MessageParams`], then receive the routed text body.
//! Missing or empty string fields produce an empty body.
//!
//! Interactive responses carry a JSON object in `paramsJson`. Field precedence
//! is fixed: top-level `id`, nested `response_json.id`,
//! nested `response_json.selectedRowId`, top-level `selectedRowId`, then
//! top-level `selected_row_id`. Only non-empty string fields are considered;
//! malformed JSON is treated as absent.

use serde_json::Value;

/// Message kinds relevant to the router. `Other` yields an empty body.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum MessageKind {
    Conversation,
    ExtendedText,
    Image,
    Video,
    Document,
    ButtonsResponse,
    ListResponse,
    TemplateButtonReply,
    InteractiveResponse,
    PollCreation,
    PollCreationV2,
    PollCreationV3,
    /// Any kind outside the list above → body `""`.
    Other,
}

impl MessageKind {
    /// Map a protobuf field name to a [`MessageKind`].
    pub fn from_wire_type(wire: &str) -> Self {
        match wire {
            "conversation" => Self::Conversation,
            "extendedTextMessage" => Self::ExtendedText,
            "imageMessage" => Self::Image,
            "videoMessage" => Self::Video,
            "documentMessage" => Self::Document,
            "buttonsResponseMessage" => Self::ButtonsResponse,
            "listResponseMessage" => Self::ListResponse,
            "templateButtonReplyMessage" => Self::TemplateButtonReply,
            "interactiveResponseMessage" => Self::InteractiveResponse,
            "pollCreationMessage" => Self::PollCreation,
            "pollCreationMessageV2" => Self::PollCreationV2,
            "pollCreationMessageV3" => Self::PollCreationV3,
            _ => Self::Other,
        }
    }

    /// Protobuf field name for this kind.
    pub fn wire_type(self) -> &'static str {
        match self {
            Self::Conversation => "conversation",
            Self::ExtendedText => "extendedTextMessage",
            Self::Image => "imageMessage",
            Self::Video => "videoMessage",
            Self::Document => "documentMessage",
            Self::ButtonsResponse => "buttonsResponseMessage",
            Self::ListResponse => "listResponseMessage",
            Self::TemplateButtonReply => "templateButtonReplyMessage",
            Self::InteractiveResponse => "interactiveResponseMessage",
            Self::PollCreation => "pollCreationMessage",
            Self::PollCreationV2 => "pollCreationMessageV2",
            Self::PollCreationV3 => "pollCreationMessageV3",
            Self::Other => "",
        }
    }
}

/// Message fields needed to derive the routed text body.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageParams<'a> {
    /// `message.conversation`
    pub conversation: Option<&'a str>,
    /// `extendedTextMessage.text`
    pub text: Option<&'a str>,
    /// `imageMessage|videoMessage|documentMessage.caption`
    pub caption: Option<&'a str>,
    /// `buttonsResponseMessage.selectedButtonId`
    pub selected_button_id: Option<&'a str>,
    /// `listResponseMessage.singleSelectReply.selectedRowId`
    pub selected_row_id: Option<&'a str>,
    /// `templateButtonReplyMessage.selectedId`
    pub selected_id: Option<&'a str>,
    /// `interactiveResponseMessage.nativeFlowResponseMessage.paramsJson`
    pub params_json: Option<&'a str>,
    /// `pollCreationMessage*.name`
    pub name: Option<&'a str>,
}

fn or_empty(v: Option<&str>) -> String {
    v.unwrap_or_default().to_string()
}

/// Resolve the effective content type, promoting `messageContextInfo` to
/// `interactiveResponseMessage` when an interactive response payload exists.
pub fn resolve_message_type(
    content_type: Option<&str>,
    has_interactive_response: bool,
) -> Option<String> {
    let ct = content_type?;
    if ct == "messageContextInfo" && has_interactive_response {
        return Some("interactiveResponseMessage".to_string());
    }
    Some(ct.to_string())
}

/// Extract the routed text body for a message kind.
pub fn get_message_body(kind: MessageKind, params: &MessageParams<'_>) -> String {
    match kind {
        MessageKind::Conversation => or_empty(params.conversation),
        MessageKind::ExtendedText => or_empty(params.text),
        MessageKind::Image | MessageKind::Video | MessageKind::Document => or_empty(params.caption),
        MessageKind::ButtonsResponse => or_empty(params.selected_button_id),
        MessageKind::ListResponse => or_empty(params.selected_row_id),
        MessageKind::TemplateButtonReply => or_empty(params.selected_id),
        MessageKind::InteractiveResponse => interactive_body(params),
        MessageKind::PollCreation | MessageKind::PollCreationV2 | MessageKind::PollCreationV3 => {
            or_empty(params.name)
        }
        MessageKind::Other => String::new(),
    }
}

fn text_field<'a>(object: &'a Value, key: &str) -> Option<&'a str> {
    object
        .as_object()?
        .get(key)?
        .as_str()
        .filter(|value| !value.is_empty())
}

fn interactive_body(params: &MessageParams<'_>) -> String {
    let raw = params.params_json.filter(|s| !s.is_empty()).unwrap_or("{}");
    let Ok(parsed) = serde_json::from_str::<Value>(raw) else {
        return String::new();
    };

    if let Some(id) = text_field(&parsed, "id") {
        return id.to_string();
    }

    if let Some(nested_raw) = text_field(&parsed, "response_json")
        && let Ok(nested) = serde_json::from_str::<Value>(nested_raw)
    {
        if let Some(id) = text_field(&nested, "id") {
            return id.to_string();
        }
        if let Some(row) = text_field(&nested, "selectedRowId") {
            return row.to_string();
        }
    }

    for key in ["selectedRowId", "selected_row_id"] {
        if let Some(row) = text_field(&parsed, key) {
            return row.to_string();
        }
    }
    String::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: params dengan `params_json` saja.
    fn interactive(json: &str) -> MessageParams<'_> {
        MessageParams {
            params_json: Some(json),
            ..Default::default()
        }
    }

    // ---- MessageKind mapping ------------------------------------------

    #[test]
    fn wire_type_roundtrips_for_every_kind() {
        for kind in [
            MessageKind::Conversation,
            MessageKind::ExtendedText,
            MessageKind::Image,
            MessageKind::Video,
            MessageKind::Document,
            MessageKind::ButtonsResponse,
            MessageKind::ListResponse,
            MessageKind::TemplateButtonReply,
            MessageKind::InteractiveResponse,
            MessageKind::PollCreation,
            MessageKind::PollCreationV2,
            MessageKind::PollCreationV3,
        ] {
            assert_eq!(MessageKind::from_wire_type(kind.wire_type()), kind);
        }
    }

    #[test]
    fn unknown_wire_type_is_other() {
        assert_eq!(
            MessageKind::from_wire_type("reactionMessage"),
            MessageKind::Other
        );
        assert_eq!(MessageKind::from_wire_type(""), MessageKind::Other);
        assert_eq!(MessageKind::Other.wire_type(), "");
    }

    // ---- getMessageType ------------------------------------------------

    #[test]
    fn context_info_with_interactive_is_promoted_to_interactive() {
        assert_eq!(
            resolve_message_type(Some("messageContextInfo"), true).as_deref(),
            Some("interactiveResponseMessage")
        );
    }

    #[test]
    fn context_info_without_interactive_stays_context_info() {
        assert_eq!(
            resolve_message_type(Some("messageContextInfo"), false).as_deref(),
            Some("messageContextInfo")
        );
    }

    #[test]
    fn other_content_types_pass_through() {
        assert_eq!(
            resolve_message_type(Some("conversation"), true).as_deref(),
            Some("conversation")
        );
        assert_eq!(resolve_message_type(None, true), None);
    }

    // ---- conversation / extendedText -----------------------------------

    #[test]
    fn conversation_returns_conversation() {
        let p = MessageParams {
            conversation: Some("halo"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::Conversation, &p), "halo");
    }

    #[test]
    fn conversation_missing_is_empty() {
        assert_eq!(
            get_message_body(MessageKind::Conversation, &MessageParams::default()),
            ""
        );
    }

    #[test]
    fn extended_text_returns_text() {
        let p = MessageParams {
            text: Some("buka"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::ExtendedText, &p), "buka");
        assert_eq!(
            get_message_body(MessageKind::ExtendedText, &MessageParams::default()),
            ""
        );
    }

    // ---- caption: image / video / document -----------------------------

    #[test]
    fn media_kinds_return_caption() {
        let p = MessageParams {
            caption: Some("foto"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::Image, &p), "foto");
        assert_eq!(get_message_body(MessageKind::Video, &p), "foto");
        assert_eq!(get_message_body(MessageKind::Document, &p), "foto");
    }

    #[test]
    fn media_kinds_without_caption_are_empty() {
        for kind in [
            MessageKind::Image,
            MessageKind::Video,
            MessageKind::Document,
        ] {
            assert_eq!(get_message_body(kind, &MessageParams::default()), "");
        }
    }

    // ---- button responses ----------------------------------------------

    #[test]
    fn buttons_response_returns_selected_button_id() {
        let p = MessageParams {
            selected_button_id: Some("btn-1"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::ButtonsResponse, &p), "btn-1");
        assert_eq!(
            get_message_body(MessageKind::ButtonsResponse, &MessageParams::default()),
            ""
        );
    }

    #[test]
    fn list_response_returns_selected_row_id() {
        let p = MessageParams {
            selected_row_id: Some("row-3"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::ListResponse, &p), "row-3");
        assert_eq!(
            get_message_body(MessageKind::ListResponse, &MessageParams::default()),
            ""
        );
    }

    #[test]
    fn template_button_reply_returns_selected_id() {
        let p = MessageParams {
            selected_id: Some("tpl-9"),
            ..Default::default()
        };
        assert_eq!(
            get_message_body(MessageKind::TemplateButtonReply, &p),
            "tpl-9"
        );
        assert_eq!(
            get_message_body(MessageKind::TemplateButtonReply, &MessageParams::default()),
            ""
        );
    }

    // ---- poll ----------------------------------------------------------

    #[test]
    fn all_poll_versions_return_name() {
        let p = MessageParams {
            name: Some("Makan siang?"),
            ..Default::default()
        };
        for kind in [
            MessageKind::PollCreation,
            MessageKind::PollCreationV2,
            MessageKind::PollCreationV3,
        ] {
            assert_eq!(get_message_body(kind, &p), "Makan siang?");
            assert_eq!(get_message_body(kind, &MessageParams::default()), "");
        }
    }

    // ---- unknown -------------------------------------------------------

    #[test]
    fn other_kind_is_always_empty_even_with_fields_present() {
        let p = MessageParams {
            conversation: Some("x"),
            text: Some("y"),
            caption: Some("z"),
            ..Default::default()
        };
        assert_eq!(get_message_body(MessageKind::Other, &p), "");
    }

    // ---- interactive: happy paths --------------------------------------

    #[test]
    fn interactive_top_level_id_wins() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":"top"}"#)
            ),
            "top"
        );
    }

    #[test]
    fn interactive_nested_id_used_when_no_top_level_id() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"response_json":"{\"id\":\"nested\"}"}"#)
            ),
            "nested"
        );
    }

    #[test]
    fn interactive_nested_selected_row_id_used_when_nested_has_no_id() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"response_json":"{\"selectedRowId\":\"nrow\"}"}"#)
            ),
            "nrow"
        );
    }

    #[test]
    fn interactive_top_level_selected_row_id_used_when_no_nested_match() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"response_json":"{\"other\":1}","selectedRowId":"row"}"#)
            ),
            "row"
        );
    }

    #[test]
    fn interactive_snake_case_selected_row_id_is_last_resort() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"selected_row_id":"snake"}"#)
            ),
            "snake"
        );
    }

    // ---- interactive: PRECEDENCE — the load-bearing part ---------------

    #[test]
    fn precedence_top_id_beats_everything() {
        let json = r#"{
            "id":"top",
            "response_json":"{\"id\":\"nested\",\"selectedRowId\":\"nrow\"}",
            "selectedRowId":"row",
            "selected_row_id":"snake"
        }"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "top"
        );
    }

    #[test]
    fn precedence_nested_id_beats_nested_row_and_outer_fields() {
        let json = r#"{
            "response_json":"{\"id\":\"nested\",\"selectedRowId\":\"nrow\"}",
            "selectedRowId":"row",
            "selected_row_id":"snake"
        }"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "nested"
        );
    }

    #[test]
    fn precedence_nested_row_beats_outer_row_fields() {
        let json = r#"{
            "response_json":"{\"selectedRowId\":\"nrow\"}",
            "selectedRowId":"row",
            "selected_row_id":"snake"
        }"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "nrow"
        );
    }

    #[test]
    fn precedence_outer_row_beats_snake_case() {
        let json = r#"{"response_json":"{}","selectedRowId":"row","selected_row_id":"snake"}"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "row"
        );
    }

    #[test]
    fn empty_top_level_id_falls_through() {
        let json = r#"{"id":"","selectedRowId":"row"}"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "row"
        );
    }

    #[test]
    fn empty_nested_id_falls_through_to_nested_row() {
        let json = r#"{"response_json":"{\"id\":\"\",\"selectedRowId\":\"nrow\"}"}"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "nrow"
        );
    }

    #[test]
    fn empty_response_json_falls_through_to_outer_row() {
        let json = r#"{"response_json":"","selectedRowId":"row"}"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "row"
        );
    }

    #[test]
    fn null_zero_and_non_string_values_are_ignored() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":null,"selectedRowId":"row"}"#)
            ),
            "row"
        );
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":0,"selected_row_id":"snake"}"#)
            ),
            "snake"
        );
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"response_json":null,"selectedRowId":"row"}"#)
            ),
            "row"
        );
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":true,"selectedRowId":"row"}"#)
            ),
            "row"
        );
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":["x"],"selected_row_id":"snake"}"#)
            ),
            "snake"
        );
    }

    // ---- interactive: parse-failure paths ------------------------------

    #[test]
    fn parse_failure_top_level_returns_empty() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive("{bukan json")
            ),
            ""
        );
    }

    #[test]
    fn parse_failure_nested_falls_back_to_outer_fields() {
        let json = r#"{"response_json":"{rusak","selectedRowId":"row","selected_row_id":"snake"}"#;
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive(json)),
            "row"
        );
    }

    #[test]
    fn missing_params_json_behaves_as_empty_object() {
        let p = MessageParams::default();
        assert_eq!(get_message_body(MessageKind::InteractiveResponse, &p), "");
    }

    #[test]
    fn empty_params_json_behaves_as_empty_object() {
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive("")),
            ""
        );
    }

    #[test]
    fn params_json_without_any_known_key_returns_empty() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"unrelated":"x","response_json":"{\"a\":1}"}"#)
            ),
            ""
        );
    }

    #[test]
    fn non_object_params_json_returns_empty() {
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive("123")),
            ""
        );
        assert_eq!(
            get_message_body(MessageKind::InteractiveResponse, &interactive("null")),
            ""
        );
    }

    // ---- text_field unit ------------------------------------------------

    #[test]
    fn text_field_accepts_only_non_empty_strings() {
        let value = serde_json::json!({
            "null": null,
            "false": false,
            "true": true,
            "zero": 0,
            "seven": 7,
            "empty": "",
            "text": "x",
            "array": [],
            "object": {}
        });
        assert_eq!(text_field(&value, "null"), None);
        assert_eq!(text_field(&value, "false"), None);
        assert_eq!(text_field(&value, "true"), None);
        assert_eq!(text_field(&value, "zero"), None);
        assert_eq!(text_field(&value, "seven"), None);
        assert_eq!(text_field(&value, "empty"), None);
        assert_eq!(text_field(&value, "text"), Some("x"));
        assert_eq!(text_field(&value, "array"), None);
        assert_eq!(text_field(&value, "object"), None);
        assert_eq!(text_field(&value, "missing"), None);
        assert_eq!(text_field(&Value::Null, "text"), None);
    }

    #[test]
    fn numeric_id_is_ignored_without_panicking() {
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":42}"#)
            ),
            ""
        );
        assert_eq!(
            get_message_body(
                MessageKind::InteractiveResponse,
                &interactive(r#"{"id":42,"selectedRowId":"row"}"#)
            ),
            "row"
        );
    }
}
