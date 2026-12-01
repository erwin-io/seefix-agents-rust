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
