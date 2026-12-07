use regex::Regex;
use serde::de::DeserializeOwned;
use serde_json::Value;
use std::sync::LazyLock;

static MISSING_COMMA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r#"("|\]|\}|true|false|null|-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)([ \t]*\r?\n[ \t]*"(?:[^"\\]|\\.)+"[ \t]*:)"#,
).unwrap()
});
static TRAILING_COMMA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r",\s*([}\]])").unwrap());

pub fn parse<T: DeserializeOwned>(text: &str) -> Option<T> {
    let text = text.trim();
    let cleaned = if text.starts_with("```") {
        let (_, contents) = text.split_once('\n')?;
        contents
            .trim()
            .strip_suffix("```")
            .unwrap_or(contents)
            .trim()
    } else {
        text
    };
    let start = cleaned.find('{')?;
    let end = cleaned
        .rfind('}')
        .filter(|end| *end > start)
        .map_or(cleaned.len(), |end| end + 1);
    let candidate = &cleaned[start..end];

    // Validate the first syntactically valid object. Schema failures must not
    // silently accept different content extracted from that valid object.
    let value = serde_json::from_str::<Value>(cleaned)
        .ok()
        .or_else(|| serde_json::from_str(candidate).ok())
        .or_else(|| {
            let punctuated = MISSING_COMMA.replace_all(candidate, "${1},${2}");
            let repaired = TRAILING_COMMA.replace_all(&punctuated, "${1}");
            serde_json::from_str(&close_open_containers(&repaired)).ok()
        })?;
    if !value.is_object() {
        return None;
    }
    serde_json::from_value(value).ok()
}

fn close_open_containers(text: &str) -> String {
    let mut pending = Vec::new();
    let mut in_string = false;
    let mut escaped = false;
    for character in text.chars() {
        if in_string {
            if escaped {
                escaped = false;
            } else if character == '\\' {
                escaped = true;
            } else if character == '"' {
                in_string = false;
            }
            continue;
        }
        match character {
            '"' => in_string = true,
            '{' => pending.push('}'),
            '[' => pending.push(']'),
            '}' | ']' if pending.last() == Some(&character) => {
                pending.pop();
            }
            _ => {}
        }
    }
    let mut output = text.to_owned();
    if !in_string {
        output.extend(pending.into_iter().rev());
    }
    output
}


// Text cleanup is deliberately conservative: it cannot infer new visual facts.
// Do not treat a period appended by a model as proof of a completed clause.
pub(crate) fn dangling_end(text: &str) -> bool {
    let text = text.trim().trim_end_matches(['.', ',', ';', ':', '!', '?', '"', '”']).trim_end();
    let lower = text.to_ascii_lowercase();
    matches!(lower.split_whitespace().next_back().unwrap_or(""),
        "a" | "an" | "the" | "and" | "or" | "of" | "with" | "to" | "in" |
        "on" | "for" | "is" | "are" | "be" | "that" | "which" | "from" |
        "showing" | "including" | "revealing" | "indicating" | "exposing" |
        "suggesting" | "such" | "as")
        || ["and the exposed", "and the visible", "and the damaged", "with a visible", "with an exposed", "with a damaged"]
            .iter().any(|tail| lower.ends_with(tail))
}

// Salvage only a known empty trailing connector; never discard a named
// component or a concrete hazard to make an observation look complete.
pub(crate) fn trim_empty_clause(text: &str) -> &str {
    let text = text.trim().trim_end_matches(['.', ',', ';', ':', '!', '?']).trim_end();
    let lower = text.to_ascii_lowercase();
    for tail in [", showing", ", including", ", revealing", ", indicating",
                 ", exposing", ", suggesting"] {
        if lower.ends_with(tail) {
            return text[..text.len()-tail.len()].trim_end();
        }
    }
    text
}

// Use complete sentence boundaries, respecting decimal points and common
// abbreviations. Return whether any text had to be omitted.
pub(crate) fn complete_prefix(text: &str, max: usize) -> (String, bool) {
    let text = text.trim();
    let mut end = 0;
    let mut start = 0;
    for (index, mark) in text.match_indices(['.', '!', '?']) {
        let tail = &text[index + mark.len()..];
        if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
            continue;
        }
        let sentence = text[start..index].trim();
        let word = sentence.split_whitespace().next_back().unwrap_or_default();
        if mark == "." && (word.ends_with('.') ||
            (word.len()==1 && word.as_bytes()[0].is_ascii_alphabetic()) ||
            ["e.g","i.e","etc","no","dr","mr","ms","mrs","st","vs"]
                .iter().any(|a| word.eq_ignore_ascii_case(a))) {
            continue;
        }
        let next = index + mark.len();
        if sentence.is_empty() || dangling_end(sentence) || text[..next].chars().count() > max {
            break;
        }
        end = next;
        start = next;
    }
    (text[..end].trim().to_owned(), !text[end..].trim().is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn recovers_fences_and_bounded_json_syntax() {
        assert_eq!(
            parse::<Value>("```json\n{\"answer\":\"one\",}\n```"),
            Some(json!({"answer":"one"}))
        );
        assert_eq!(
            parse::<Value>("{\"answer\":\"one\"\n \"ids\":[\"id\""),
            Some(json!({"answer":"one","ids":["id"]}))
        );
        assert_eq!(parse::<Value>("{\"answer\":\"unfinished"), None);
        assert_eq!(parse::<Value>("[{\"answer\":\"one\"}]"), None);
    }
}
