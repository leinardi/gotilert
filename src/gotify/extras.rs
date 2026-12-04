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

//! The well-known Gotify `extras` that become Alertmanager annotations. Unknown extras and values
//! that are not text are ignored.

use std::collections::BTreeMap;

use serde_json::{Map, Value};

/// Each annotation and the extras path it is read from.
const MAPPED: [(&str, &[&str]); 4] = [
    ("gotify_content_type", &["client::display", "contentType"]),
    (
        "gotify_click_url",
        &["client::notification", "click", "url"],
    ),
    (
        "gotify_big_image_url",
        &["client::notification", "bigImageUrl"],
    ),
    (
        "gotify_on_receive_intent_url",
        &["android::action", "onReceive", "intentUrl"],
    ),
];

/// The annotations of `extras`: each well-known path that holds text that is not blank, trimmed.
#[must_use]
pub fn annotations(extras: &Map<String, Value>) -> BTreeMap<String, String> {
    MAPPED
        .iter()
        .filter_map(|(annotation, path)| {
            text_at(extras, path).map(|text| ((*annotation).to_owned(), text))
        })
        .collect()
}

fn text_at(extras: &Map<String, Value>, path: &[&str]) -> Option<String> {
    let (last, parents) = path.split_last()?;
    let mut current = extras;
    for key in parents {
        current = current.get(*key)?.as_object()?;
    }
    let text = current.get(*last)?.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
