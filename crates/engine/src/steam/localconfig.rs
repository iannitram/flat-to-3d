//! Byte-preserving Steam `localconfig.vdf` launch-option reading, wrapper insertion, and
//! recorded-wrapper removal (`#436`, `#437`, `#390`).
//!
//! # Architectural Role
//! Steam stores per-user application launch options inside
//! `userdata/<steam3_id>/config/localconfig.vdf` under `"apps" -> "<appid>" -> "LaunchOptions"`.
//! Re-serializing `localconfig.vdf` from an AST would strip comments, normalize indentation, and
//! risk altering unrelated VDF escape sequences across megabytes of user settings. Every mutation
//! in this module uses `super::vdf::tokenize_spanned` to splice *only* the target byte span in
//! place while validating full-document VDF structure first via `super::vdf::parse`.

use super::vdf::{
    block_end, decode_vdf_value, encode_vdf_value, parse, tokenize_spanned, SpanToken,
};
use crate::launch_options::{self, LaunchRecord, LAUNCH_RECORD_VERSION};
use std::ops::Range;

/// Reads `<appid>`'s decoded `"LaunchOptions"` string from a `localconfig.vdf` document, returning
/// `Ok(None)` when the app or its `"LaunchOptions"` key is absent and `Err` on malformed VDF.
pub fn launch_options_in_localconfig(text: &str, appid: u32) -> Result<Option<String>, String> {
    Ok(launch_options_span(text, appid)?.map(|(decoded, _)| decoded))
}

/// Inserts or updates `wrapper_abs` (`flat3d-run`) inside `appid`'s `"LaunchOptions"` entry in
/// `localconfig.vdf`, preserving all surrounding bytes verbatim.
///
/// Returns `(updated_vdf, LaunchRecord)` where `updated_vdf` is `None` when the target line already
/// carries `wrapper_abs` (`applied == before`). Handles all three valid `localconfig.vdf` states:
/// 1. `"LaunchOptions"` already exists on `<appid>`: splices only its interior value span.
/// 2. `<appid>` block exists under `"apps"` without `"LaunchOptions"`: inserts `"LaunchOptions"`
///    immediately before `<appid>`'s closing `}`.
/// 3. `"apps"` block exists without `<appid>`: inserts `"<appid>" { "LaunchOptions" "..." }`
///    immediately before `"apps"`'s closing `}`.
pub fn add_wrapper_to_localconfig(
    text: &str,
    appid: u32,
    wrapper_abs: &str,
) -> Result<(Option<String>, LaunchRecord), String> {
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    match locate_app_in_localconfig(text, appid)? {
        Some(AppLocation::Options(before, span)) => {
            let applied = launch_options::add_wrapper_at(&before, wrapper_abs);
            let raw = &text[span.clone()];
            let encoded = encode_vdf_value(&applied, raw.contains("\\\\"));
            let record = LaunchRecord {
                version: LAUNCH_RECORD_VERSION,
                before,
                applied,
            };
            if encoded == raw {
                return Ok((None, record));
            }
            let mut out = String::with_capacity(text.len() + encoded.len());
            out.push_str(&text[..span.start]);
            out.push_str(&encoded);
            out.push_str(&text[span.end..]);
            Ok((Some(out), record))
        }
        Some(AppLocation::AppClose(close_at)) => {
            let applied = launch_options::add_wrapper_at("", wrapper_abs);
            let encoded = encode_vdf_value(&applied, false);
            let insert = format!("\t\"LaunchOptions\"\t\t\"{encoded}\"{eol}");
            let mut out = String::with_capacity(text.len() + insert.len());
            out.push_str(&text[..close_at]);
            out.push_str(&insert);
            out.push_str(&text[close_at..]);
            Ok((
                Some(out),
                LaunchRecord {
                    version: LAUNCH_RECORD_VERSION,
                    before: String::new(),
                    applied,
                },
            ))
        }
        Some(AppLocation::AppsClose(close_at)) => {
            let applied = launch_options::add_wrapper_at("", wrapper_abs);
            let encoded = encode_vdf_value(&applied, false);
            let insert = format!(
                "\t\"{appid}\"{eol}\t{{{eol}\t\t\"LaunchOptions\"\t\t\"{encoded}\"{eol}\t}}{eol}"
            );
            let mut out = String::with_capacity(text.len() + insert.len());
            out.push_str(&text[..close_at]);
            out.push_str(&insert);
            out.push_str(&text[close_at..]);
            Ok((
                Some(out),
                LaunchRecord {
                    version: LAUNCH_RECORD_VERSION,
                    before: String::new(),
                    applied,
                },
            ))
        }
        None => Err("localconfig.vdf has no apps block".to_string()),
    }
}

/// Splices our recorded `flat3d-run` wrapper out of `appid`'s `"LaunchOptions"` entry inside a
/// Steam `localconfig.vdf` document without reformatting or re-serializing the rest of the file.
///
/// - When the decoded `options` string still matches `record.applied`, tries cutting out just our
///   wrapper tokens from the raw bytes so existing escape sequences stay untouched; if spacing
///   normalization made the spliced string differ from `record.before`, encodes `record.before` in
///   the line's own backslash style (`raw.contains("\\\\")`).
/// - When the user edited `"LaunchOptions"` after `flat3d-run` was added, removes only our
///   `flat3d-run` wrapper words (and synthetic `%command%` when `record.before` had none), keeping
///   every user edit intact.
/// - Returns `Ok(None)` when `appid` has no `"LaunchOptions"` or when no byte change is needed.
pub fn remove_recorded_wrapper(
    text: &str,
    appid: u32,
    record: &LaunchRecord,
) -> Result<Option<String>, String> {
    let Some((options, span)) = launch_options_span(text, appid)? else {
        return Ok(None);
    };
    let raw = &text[span.clone()];
    let spliced = splice_out_wrapper(raw, record);
    let value = if options == record.applied {
        match spliced {
            Some(value) if decode_vdf_value(&value) == record.before => value,
            _ => encode_vdf_value(&record.before, raw.contains("\\\\")),
        }
    } else {
        match spliced {
            Some(value) => value,
            None => return Ok(None),
        }
    };
    if value == raw {
        return Ok(None);
    }
    let mut output = String::with_capacity(text.len());
    output.push_str(&text[..span.start]);
    output.push_str(&value);
    output.push_str(&text[span.end..]);
    Ok(Some(output))
}

/// Excises all `flat3d-run` wrapper spans (plus one adjacent space/tab delimiter per removed word,
/// and any synthetic leading `%command%` added when `record.before` lacked one) from `raw`.
fn splice_out_wrapper(raw: &str, record: &LaunchRecord) -> Option<String> {
    let removals = raw_wrapper_spans(raw);
    if removals.is_empty() {
        return None;
    }
    let mut value = String::with_capacity(raw.len());
    let mut cursor = 0;
    for removal in removals {
        value.push_str(&raw[cursor..removal.start]);
        cursor = removal.end;
        let rest = &raw[cursor..];
        let gap = rest.len() - rest.trim_start_matches([' ', '\t']).len();
        if gap > 0 {
            cursor += 1;
        } else if value.ends_with([' ', '\t']) {
            value.pop();
        }
    }
    value.push_str(&raw[cursor..]);
    let had_command = record
        .before
        .split_whitespace()
        .any(|word| word == "%command%");
    if !had_command {
        if let Some(after) = value.strip_prefix("%command%") {
            if after.is_empty() || after.starts_with([' ', '\t']) {
                value = after.strip_prefix([' ', '\t']).unwrap_or(after).to_string();
            }
        }
    }
    Some(value)
}

/// Locates byte ranges of all `flat3d-run` (or `.../flat3d-run`) tokens appearing before
/// `%command%` inside a raw VDF launch-options slice.
fn raw_wrapper_spans(value: &str) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut start = None;
    let mut words = Vec::new();
    for (at, c) in value.char_indices() {
        if c.is_whitespace() {
            if let Some(from) = start.take() {
                words.push((from..at, &value[from..at]));
            }
        } else if start.is_none() {
            start = Some(at);
        }
    }
    if let Some(from) = start {
        words.push((from..value.len(), &value[from..]));
    }
    for (span, word) in words {
        if word == "%command%" {
            break;
        }
        if word.rsplit('/').next() == Some(launch_options::WRAPPER) {
            spans.push(span);
        }
    }
    spans
}

/// Structural position of `<appid>` inside `"apps"` in a validated `localconfig.vdf` buffer.
#[derive(Debug)]
enum AppLocation {
    /// `<appid>` already carries `"LaunchOptions"` with `(decoded_text, interior_byte_span)`.
    Options(String, Range<usize>),
    /// `<appid>` block exists without `"LaunchOptions"`; carries the byte offset of its closing `}`.
    AppClose(usize),
    /// `"apps"` block exists without `<appid>`; carries the byte offset of `"apps"`'s closing `}`.
    AppsClose(usize),
}

/// Validates `localconfig.vdf` and returns `(decoded_value, interior_byte_range)` for `appid`'s
/// existing `"LaunchOptions"` field, or `Ok(None)` if `appid` has no `"LaunchOptions"`.
fn launch_options_span(text: &str, appid: u32) -> Result<Option<(String, Range<usize>)>, String> {
    Ok(match locate_app_in_localconfig(text, appid)? {
        Some(AppLocation::Options(decoded, span)) => Some((decoded, span)),
        _ => None,
    })
}

/// Validates `text` and locates `<appid>`'s `"LaunchOptions"` span (or fallback insertion offset
/// inside `<appid>` or `"apps"`).
fn locate_app_in_localconfig(text: &str, appid: u32) -> Result<Option<AppLocation>, String> {
    /// Inspects direct children of an `"apps"` block (`tokens[start..close]`) for `appid`.
    fn inspect_apps(
        tokens: &[SpanToken],
        start: usize,
        close: usize,
        appid: &str,
    ) -> Option<AppLocation> {
        let SpanToken::Close(apps_close_at) = tokens.get(close)? else {
            return None;
        };
        let mut pos = start;
        while pos < close {
            let SpanToken::Text(key, _) = tokens.get(pos)? else {
                return None;
            };
            pos += 1;
            match tokens.get(pos)? {
                SpanToken::Text(_, _) => pos += 1,
                SpanToken::Open(_) => {
                    let app_close = block_end(tokens, pos)?;
                    if key == appid {
                        let SpanToken::Close(app_close_at) = tokens.get(app_close)? else {
                            return None;
                        };
                        let mut field = pos + 1;
                        while field < app_close {
                            let SpanToken::Text(name, _) = tokens.get(field)? else {
                                return None;
                            };
                            field += 1;
                            match tokens.get(field)? {
                                SpanToken::Text(value, span)
                                    if name.eq_ignore_ascii_case("LaunchOptions") =>
                                {
                                    return Some(AppLocation::Options(value.clone(), span.clone()));
                                }
                                SpanToken::Text(_, _) => field += 1,
                                SpanToken::Open(_) => field = block_end(tokens, field)? + 1,
                                SpanToken::Close(_) => return None,
                            }
                        }
                        return Some(AppLocation::AppClose(*app_close_at));
                    }
                    pos = app_close + 1;
                }
                SpanToken::Close(_) => return None,
            }
        }
        Some(AppLocation::AppsClose(*apps_close_at))
    }

    /// Walks VDF blocks depth-first, preferring an `"apps"` block that already contains
    /// `"LaunchOptions"` (or `<appid>`), else falling back to the first `"apps"` block found.
    fn walk_blocks(
        tokens: &[SpanToken],
        start: usize,
        end: usize,
        appid: &str,
        fallback: &mut Option<AppLocation>,
    ) -> Option<AppLocation> {
        let mut pos = start;
        while pos < end {
            let SpanToken::Text(key, _) = tokens.get(pos)? else {
                return None;
            };
            pos += 1;
            match tokens.get(pos)? {
                SpanToken::Text(_, _) => pos += 1,
                SpanToken::Open(_) => {
                    let close = block_end(tokens, pos)?;
                    if key.eq_ignore_ascii_case("apps") {
                        match inspect_apps(tokens, pos + 1, close, appid) {
                            Some(found @ AppLocation::Options(_, _)) => return Some(found),
                            Some(found @ AppLocation::AppClose(_))
                                if !matches!(fallback, Some(AppLocation::AppClose(_))) =>
                            {
                                *fallback = Some(found);
                            }
                            Some(found @ AppLocation::AppsClose(_)) if fallback.is_none() => {
                                *fallback = Some(found);
                            }
                            _ => {}
                        }
                    }
                    if let Some(found) = walk_blocks(tokens, pos + 1, close, appid, fallback) {
                        return Some(found);
                    }
                    pos = close + 1;
                }
                SpanToken::Close(_) => return None,
            }
        }
        None
    }

    if parse(text).is_none() {
        return Err("malformed localconfig.vdf".to_string());
    }
    let tokens = tokenize_spanned(text).ok_or_else(|| "malformed localconfig.vdf".to_string())?;
    let mut fallback = None;
    if let Some(exact) = walk_blocks(&tokens, 0, tokens.len(), &appid.to_string(), &mut fallback) {
        return Ok(Some(exact));
    }
    Ok(fallback)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_vdf(apps_body: &str) -> String {
        format!(
            "// keep comment\n\"UserLocalConfigStore\"\n{{\n\t\"Software\"\n\t{{\n\t\t\"Valve\"\n\t\t{{\n\t\t\t\"Steam\"\n\t\t\t{{\n\t\t\t\t\"apps\"\n\t\t\t\t{{\n{apps_body}\t\t\t\t}}\n\t\t\t}}\n\t\t}}\n\t}}\n}}\n"
        )
    }

    #[test]
    fn add_and_remove_wrapper_round_trip_existing_launch_options() {
        let original = sample_vdf(
            "\t\t\t\t\t\"100\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LaunchOptions\"\t\t\"MANGOHUD=1 %command% -dx12\"\n\t\t\t\t\t}\n",
        );
        let (updated, record) =
            add_wrapper_to_localconfig(&original, 100, "/opt/bin/flat3d-run").unwrap();
        let updated = updated.unwrap();
        assert_eq!(
            launch_options_in_localconfig(&updated, 100).unwrap(),
            Some("MANGOHUD=1 /opt/bin/flat3d-run %command% -dx12".into())
        );
        // Repeat add is a no-op (`None`).
        let (again, _) = add_wrapper_to_localconfig(&updated, 100, "/opt/bin/flat3d-run").unwrap();
        assert!(again.is_none());

        let restored = remove_recorded_wrapper(&updated, 100, &record)
            .unwrap()
            .unwrap();
        assert_eq!(restored, original);
    }

    #[test]
    fn add_wrapper_inserts_into_existing_app_block_or_missing_app_block() {
        let without_field = sample_vdf(
            "\t\t\t\t\t\"200\"\n\t\t\t\t\t{\n\t\t\t\t\t\t\"LastPlayed\"\t\t\"123\"\n\t\t\t\t\t}\n",
        );
        let (with_field, rec) =
            add_wrapper_to_localconfig(&without_field, 200, "flat3d-run").unwrap();
        let with_field = with_field.unwrap();
        assert_eq!(
            launch_options_in_localconfig(&with_field, 200).unwrap(),
            Some("flat3d-run %command%".into())
        );
        let cleared = remove_recorded_wrapper(&with_field, 200, &rec)
            .unwrap()
            .unwrap();
        assert_eq!(
            launch_options_in_localconfig(&cleared, 200).unwrap(),
            Some(String::new())
        );

        let empty_apps = sample_vdf("");
        let (inserted_app, _) = add_wrapper_to_localconfig(&empty_apps, 300, "flat3d-run").unwrap();
        assert_eq!(
            launch_options_in_localconfig(&inserted_app.unwrap(), 300).unwrap(),
            Some("flat3d-run %command%".into())
        );
    }
}
