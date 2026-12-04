/*
 * MIT License
 *
 * Copyright (c) 2026 Roberto Leinardi
 *
 * Permission is hereby granted, free of charge, to any person obtaining a copy
 * of this software and associated documentation files (the "Software"), to deal
 * in the Software without restriction, including without limitation the rights
 * to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
 * copies of the Software, and to permit persons to whom the Software is
 * furnished to do so, subject to the following conditions:
 *
 * The above copyright notice and this permission notice shall be included in all
 * copies or substantial portions of the Software.
 *
 * THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
 * IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
 * FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
 * AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
 * LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
 * OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
 * SOFTWARE.
 */

//! The body parser and the extras, the Go tests first.

use serde_json::json;

use super::{DEFAULT_PRIORITY, ParseError, annotations, parse};

const JSON: Option<&str> = Some("application/json");
const FORM: Option<&str> = Some("application/x-www-form-urlencoded");

/// Go: `TestParseMessageRequestJSONDefaultsPriority`
#[test]
fn json_defaults_the_priority() {
    let message = parse(JSON, br#"{"message":"hello"}"#).expect("valid");
    assert_eq!(message.message, "hello");
    assert_eq!(message.priority, DEFAULT_PRIORITY);
    assert_eq!(message.title, "");
}

/// Go: `TestParseMessageRequestJSONMissingMessage`
#[test]
fn json_needs_a_message() {
    for body in [
        r#"{"title":"t"}"#,
        r#"{"message":"  "}"#,
        r#"{"message":null}"#,
    ] {
        assert!(
            matches!(
                parse(JSON, body.as_bytes()),
                Err(ParseError::MessageRequired)
            ),
            "{body}"
        );
    }
}

/// Go: `TestParseMessageRequestForm`
#[test]
fn a_form_is_read() {
    let message = parse(FORM, b"message=hello&title=test&priority=7").expect("valid");
    assert_eq!(message.message, "hello");
    assert_eq!(message.title, "test");
    assert_eq!(message.priority, 7);
}

/// Go: `TestParseMessageRequestUnsupportedContentType`
#[test]
fn other_content_types_are_refused() {
    for content_type in ["text/plain", "application/jsonx", "json"] {
        assert!(
            matches!(
                parse(Some(content_type), b"message=hello"),
                Err(ParseError::UnsupportedContentType)
            ),
            "{content_type}"
        );
    }
}

/// Go: `TestParseMessageRequestJSONNegativePriority`
#[test]
fn json_refuses_a_negative_priority() {
    assert!(matches!(
        parse(JSON, br#"{"message":"hello","priority":-1}"#),
        Err(ParseError::InvalidPriority)
    ));
}

/// Go: `TestParseMessageRequestFormNegativePriority`
#[test]
fn a_form_refuses_a_negative_priority() {
    for body in [
        "message=hello&priority=-1",
        "message=hello&priority=x",
        "message=hello&priority=1.5",
    ] {
        assert!(
            matches!(
                parse(FORM, body.as_bytes()),
                Err(ParseError::InvalidPriority)
            ),
            "{body}"
        );
    }
}

/// JSON and a form share one range, 0 to `i64::MAX`: what one refuses, the other does too.
#[test]
fn json_and_a_form_share_the_priority_range() {
    let largest = i64::MAX.to_string();
    let json = parse(
        JSON,
        format!(r#"{{"message":"x","priority":{largest}}}"#).as_bytes(),
    );
    let form = parse(FORM, format!("message=x&priority={largest}").as_bytes());
    assert_eq!(json.expect("valid JSON").priority, i64::MAX.unsigned_abs());
    assert_eq!(
        form.expect("a valid form").priority,
        i64::MAX.unsigned_abs()
    );

    let beyond = (i64::MAX.unsigned_abs() + 1).to_string();
    let json = parse(
        JSON,
        format!(r#"{{"message":"x","priority":{beyond}}}"#).as_bytes(),
    );
    assert!(matches!(json, Err(ParseError::Json(_))), "{json:?}");
    let form = parse(FORM, format!("message=x&priority={beyond}").as_bytes());
    assert!(matches!(form, Err(ParseError::InvalidPriority)), "{form:?}");
}

#[test]
fn a_body_without_content_type_is_a_form() {
    let message = parse(None, b"message=+hi+&priority=+2").expect("valid");
    assert_eq!(message.message, "hi");
    assert_eq!(message.priority, 2);
    let message = parse(Some(" "), b"message=hi&message=second").expect("valid");
    assert_eq!(message.message, "hi");
}

#[test]
fn media_type_parameters_and_case_are_ignored() {
    let message = parse(
        Some("Application/JSON; charset=utf-8"),
        br#"{"message":"x"}"#,
    )
    .expect("valid");
    assert_eq!(message.message, "x");
}

#[test]
fn json_is_strict_about_types_and_case() {
    for body in [
        r#"{"message":1}"#,
        r#"{"message":"x","priority":"5"}"#,
        r#"{"message":"x","priority":5.5}"#,
        r#"{"message":"x","extras":[]}"#,
        r#"{"message":"x""#,
    ] {
        assert!(
            matches!(parse(JSON, body.as_bytes()), Err(ParseError::Json(_))),
            "{body}"
        );
    }
    // A field name in another case is unknown, and unknown fields are ignored.
    assert!(matches!(
        parse(JSON, br#"{"Message":"x"}"#),
        Err(ParseError::MessageRequired)
    ));
    let message = parse(JSON, br#"{"message":" x ","title":" t ","unknown":1}"#).expect("valid");
    assert_eq!(
        (message.message.as_str(), message.title.as_str()),
        ("x", "t")
    );
}

/// Go: `TestExtrasAnnotationsExtractsWellKnownKeys`
#[test]
fn extras_map_the_well_known_keys() {
    let extras = json!({
        "client::display": {"contentType": " text/markdown "},
        "client::notification": {"click": {"url": "https://example.com/a"}, "bigImageUrl": "https://example.com/i.png"},
        "android::action": {"onReceive": {"intentUrl": "https://example.com/intent"}},
        "other::thing": {"x": "y"},
    });
    let annotations = annotations(extras.as_object().expect("an object"));
    assert_eq!(annotations.len(), 4);
    assert_eq!(annotations["gotify_content_type"], "text/markdown");
    assert_eq!(annotations["gotify_click_url"], "https://example.com/a");
    assert_eq!(
        annotations["gotify_big_image_url"],
        "https://example.com/i.png"
    );
    assert_eq!(
        annotations["gotify_on_receive_intent_url"],
        "https://example.com/intent"
    );
}

/// Go: `TestExtrasAnnotationsIgnoresNonStringValues`
#[test]
fn extras_ignore_values_that_are_not_text() {
    let extras = json!({
        "client::display": {"contentType": 1},
        "client::notification": {"click": "https://example.com", "bigImageUrl": "  "},
        "android::action": {"onReceive": {"intentUrl": {"x": "y"}}},
    });
    assert!(annotations(extras.as_object().expect("an object")).is_empty());
}

/// Go: `TestExtrasAnnotationsEmptyExtras`
#[test]
fn no_extras_no_annotations() {
    assert!(annotations(&serde_json::Map::new()).is_empty());
    let message = parse(
        JSON,
        br#"{"message":"x","extras":{"client::display":{"contentType":"text/plain"}}}"#,
    )
    .expect("valid");
    assert_eq!(
        annotations(&message.extras)["gotify_content_type"],
        "text/plain"
    );
}
