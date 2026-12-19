//! Embedded OpenStage Web GUI assets.
//!
//! The GUI is handwritten HTML/CSS/JS under `ui/` and compiled into the binary
//! with `include_str!`. No external network resources are referenced; all
//! branding and the inline SVG logo are OpenStage-owned.

/// Raw `ui/index.html` template (`{{VERSION}}` is replaced at serve time).
pub const INDEX_HTML: &str = include_str!("../ui/index.html");
/// Raw `ui/app.js`.
pub const APP_JS: &str = include_str!("../ui/app.js");
/// Raw `ui/style.css`.
pub const STYLE_CSS: &str = include_str!("../ui/style.css");

pub const CONTENT_TYPE_HTML: &str = "text/html; charset=utf-8";
pub const CONTENT_TYPE_JS: &str = "text/javascript; charset=utf-8";
pub const CONTENT_TYPE_CSS: &str = "text/css; charset=utf-8";

/// Placeholder in `ui/index.html` replaced with the crate version.
pub const VERSION_PLACEHOLDER: &str = "{{VERSION}}";

/// An embedded asset ready to be written to an HTTP response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UiAsset {
    pub content_type: &'static str,
    pub body: String,
}

/// Render `index.html` with the crate version substituted.
pub fn index_html() -> String {
    INDEX_HTML.replace(VERSION_PLACEHOLDER, env!("CARGO_PKG_VERSION"))
}

/// Resolve a GET path (query string ignored) to an embedded Web GUI asset.
///
/// Routes: `/` and `/index.html` -> HTML, `/ui/app.js` -> JS,
/// `/ui/style.css` -> CSS. Everything else is `None` (handled as JSON/404).
pub fn asset(path: &str) -> Option<UiAsset> {
    let path = path.split('?').next().unwrap_or(path);
    match path {
        "/" | "/index.html" => Some(UiAsset { content_type: CONTENT_TYPE_HTML, body: index_html() }),
        "/ui/app.js" => Some(UiAsset { content_type: CONTENT_TYPE_JS, body: APP_JS.to_string() }),
        "/ui/style.css" => Some(UiAsset { content_type: CONTENT_TYPE_CSS, body: STYLE_CSS.to_string() }),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_assets_are_routed_with_content_types() {
        let index = asset("/").unwrap();
        assert_eq!(index.content_type, CONTENT_TYPE_HTML);
        assert!(index.body.contains("OpenStage"));
        assert!(!index.body.contains(VERSION_PLACEHOLDER));
        assert!(index.body.contains(env!("CARGO_PKG_VERSION")));
        assert_eq!(asset("/index.html").unwrap().body, index.body);
        assert_eq!(asset("/?x=1").unwrap().body, index.body);

        let js = asset("/ui/app.js").unwrap();
        assert_eq!(js.content_type, CONTENT_TYPE_JS);
        assert!(js.body.contains("fetch("));
        let css = asset("/ui/style.css").unwrap();
        assert_eq!(css.content_type, CONTENT_TYPE_CSS);
        assert!(css.body.contains("--"));
        assert!(asset("/ui/nope.js").is_none());
        assert!(asset("/api/v1/stats.json").is_none());
    }

    #[test]
    fn assets_reference_no_external_network_resources() {
        for (name, text) in [("index.html", INDEX_HTML), ("app.js", APP_JS), ("style.css", STYLE_CSS)] {
            let lower = text.to_ascii_lowercase();
            for needle in ["http://", "https://", "//cdn", "cdn.", "@import", "googleapis", "unpkg"] {
                assert!(!lower.contains(needle), "{name} must not reference external resource {needle:?}");
            }
            for vendor in ["wirecast", "telestream"] {
                assert!(!lower.contains(vendor), "{name} must not contain vendor name {vendor:?}");
            }
        }
    }
}
