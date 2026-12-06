// Reporter text is a scheduling hint only, never evidence or a severity result.
pub(crate) const SQL_PATTERN: &str = r"(sparking|exposed live wire|smoke|fire alarm|ceiling collaps|wall collaps|blocked fire exit|blocked exit|flooding near electric|electric shock|gas leak|fallen power line|falling debris|collapsed stair|collapsed roof|unprotected drop)";
pub(crate) fn reporter_hint(metadata: &serde_json::Value) -> bool {
    use std::sync::LazyLock;
    static RE: LazyLock<regex::Regex> = LazyLock::new(|| regex::RegexBuilder::new(SQL_PATTERN).case_insensitive(true).build().unwrap());
    ["description","notes"].iter().any(|key| metadata[*key].as_str().is_some_and(|v| RE.is_match(v)))
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn reporter_hint_is_conservative_and_ignores_location() {
        assert!(reporter_hint(&json!({"description":"SPARKING outlet"})));
        assert!(reporter_hint(&json!({"notes":"blocked exit"})));
        assert!(!reporter_hint(&json!({"description":"paint chipped","building":"Smoke lab"})));
        assert!(!reporter_hint(&json!({})));
    }
}
