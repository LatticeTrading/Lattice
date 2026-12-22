//! What build of the app a web page runs, as the page itself says it.
//!
//! `nsh package --target web` writes into `index.html` which files the app
//! is made of, as JSON in a `<script id="nsh-app">`, and names each by its
//! content: two pages that say the same run the same app.

use serde_json::Value;

/// The id of the script that says it.
pub(super) const SCRIPT: &str = "nsh-app";

/// The build `script`, the script's own text, names.
pub(super) fn build(script: &str) -> Option<Value> {
    serde_json::from_str(script)
        .ok()
        .filter(|build: &Value| build.get("wasm").is_some())
}

/// The build the page `html` runs; `None` for a page that is not the app's
/// (a proxy's, an error's).
pub(super) fn build_of(html: &str) -> Option<Value> {
    let (_, after) = html.split_once(&format!("id=\"{SCRIPT}\">"))?;
    build(after.split_once("</script>")?.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn page(script: &str) -> String {
        format!(
            "<!doctype html><script type=\"application/json\" id=\"nsh-fetch\">[\"a\"]</script>\
             <script type=\"application/json\" id=\"nsh-app\">{script}</script><p>more</p>"
        )
    }

    #[test]
    fn a_page_is_another_build_once_a_file_of_the_app_is() {
        let running = build(r#"{"wasm":"nsh.1.wasm","assets":{"a":"a.1","b":"b.1"}}"#);
        assert!(running.is_some());
        let same = page(r#"{"assets":{"b":"b.1","a":"a.1"},"wasm":"nsh.1.wasm"}"#);
        assert_eq!(build_of(&same), running);
        for other in [
            r#"{"wasm":"nsh.2.wasm","assets":{"a":"a.1","b":"b.1"}}"#,
            r#"{"wasm":"nsh.1.wasm","assets":{"a":"a.2","b":"b.1"}}"#,
        ] {
            assert_ne!(build_of(&page(other)), running);
            assert!(build_of(&page(other)).is_some());
        }
    }

    #[test]
    fn a_page_that_is_not_the_apps_names_no_build() {
        for html in [
            "",
            "<h1>502 Bad Gateway</h1>",
            &page("{}"),
            &page("not json"),
        ] {
            assert_eq!(build_of(html), None, "{html}");
        }
    }
}
