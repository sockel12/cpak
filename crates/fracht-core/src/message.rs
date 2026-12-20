//! The lines of `--message-format json`: one JSON object per line, told
//! apart by `reason`.

use serde::Serialize;

use crate::diagnostic::{Diagnostic, Note, Place, Severity};

#[derive(Debug, Serialize)]
#[serde(tag = "reason", rename_all = "kebab-case")]
pub enum Message<'a> {
    CompilerMessage(CompilerMessage<'a>),
    ToolOutput(ToolOutput<'a>),
    FrachtMessage(FrachtMessage<'a>),
    BuildFinished { success: bool },
}

#[derive(Debug, Serialize)]
pub struct CompilerMessage<'a> {
    pub package: &'a str,
    pub severity: Severity,
    pub message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub option: Option<&'a str>,
    #[serde(flatten)]
    pub place: &'a Place,
    pub notes: Vec<NoteLine<'a>>,
    pub rendered: &'a str,
}

#[derive(Debug, Serialize)]
pub struct NoteLine<'a> {
    pub message: &'a str,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub place: Option<&'a Place>,
}

#[derive(Debug, Serialize)]
pub struct ToolOutput<'a> {
    pub package: &'a str,
    /// The step as the progress line names it, such as `Linking app`.
    pub step: &'a str,
    pub text: &'a str,
}

#[derive(Debug, Serialize)]
pub struct FrachtMessage<'a> {
    pub severity: Severity,
    pub message: &'a str,
    #[serde(flatten, skip_serializing_if = "Option::is_none")]
    pub place: Option<&'a Place>,
}

impl<'a> CompilerMessage<'a> {
    pub fn of(package: &'a str, diagnostic: &'a Diagnostic) -> Self {
        let note = |note: &'a Note| NoteLine { message: &note.message, place: note.place.as_ref() };
        Self {
            package,
            severity: diagnostic.severity,
            message: &diagnostic.message,
            option: diagnostic.option.as_deref(),
            place: &diagnostic.place,
            notes: diagnostic.notes.iter().map(note).collect(),
            rendered: &diagnostic.rendered,
        }
    }
}

impl Message<'_> {
    /// The object on one line, with the newline.
    pub fn line(&self) -> String {
        // Strings, numbers and booleans always serialize.
        let mut line = serde_json::to_string(self).unwrap_or_default();
        line.push('\n');
        line
    }
}

/// The 1-based line and column, counted in characters, of a byte offset in `text`.
pub fn position(text: &str, offset: usize) -> (u32, u32) {
    let before = text.get(..offset).unwrap_or(text);
    let line_start = before.rfind('\n').map_or(0, |at| at + 1);
    let line = before.matches('\n').count() + 1;
    let column = before[line_start..].chars().count() + 1;
    (u32::try_from(line).unwrap_or(u32::MAX), u32::try_from(column).unwrap_or(u32::MAX))
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::*;
    use crate::diagnostic::{self, Item};

    #[test]
    fn a_compiler_message_has_its_place_and_notes_and_leaves_out_what_is_unknown() {
        let text = "a b.cpp: In function 'int main()':\na b.cpp:3: warning: unused 'x'\n\
                    a b.cpp:1:5: note: declared here\n";
        let [Item::Diagnostic(diagnostic)] = &diagnostic::read(text, Path::new("/p"))[..] else {
            panic!()
        };
        let line = Message::CompilerMessage(CompilerMessage::of("app", diagnostic)).line();
        assert_eq!(
            line,
            r#"{"reason":"compiler-message","package":"app","severity":"warning","message":"unused 'x'","file":"/p/a b.cpp","line":3,"notes":[{"message":"declared here","file":"/p/a b.cpp","line":1,"column":5}],"rendered":"a b.cpp: In function 'int main()':\na b.cpp:3: warning: unused 'x'\na b.cpp:1:5: note: declared here\n"}"#.to_owned() + "\n"
        );
    }

    #[test]
    fn the_other_reasons() {
        let output = ToolOutput { package: "app", step: "Linking app", text: "ld: x\n" };
        assert_eq!(
            Message::ToolOutput(output).line(),
            "{\"reason\":\"tool-output\",\"package\":\"app\",\"step\":\"Linking app\",\"text\":\"ld: x\\n\"}\n"
        );
        let place = Place { file: "/p/Fracht.toml".into(), line: 2, column: Some(10) };
        let message =
            FrachtMessage { severity: Severity::Error, message: "bad", place: Some(&place) };
        assert_eq!(
            Message::FrachtMessage(message).line(),
            "{\"reason\":\"fracht-message\",\"severity\":\"error\",\"message\":\"bad\",\"file\":\"/p/Fracht.toml\",\"line\":2,\"column\":10}\n"
        );
        let unplaced = FrachtMessage { severity: Severity::Note, message: "n", place: None };
        assert_eq!(
            Message::FrachtMessage(unplaced).line(),
            "{\"reason\":\"fracht-message\",\"severity\":\"note\",\"message\":\"n\"}\n"
        );
        assert_eq!(
            Message::BuildFinished { success: false }.line(),
            "{\"reason\":\"build-finished\",\"success\":false}\n"
        );
    }

    #[test]
    fn positions_count_lines_and_characters_from_one() {
        assert_eq!(position("ab\ncä d", 0), (1, 1));
        assert_eq!(position("ab\ncä d", 3), (2, 1));
        assert_eq!(position("ab\ncä d", 7), (2, 4));
    }
}
