//! Page-only commands for opted-in, non-private shared tabs.

use std::sync::mpsc::SyncSender;

use url::Url;
use wpe_webkit::{WebView, WebViewExt as _};

use crate::shared_tab::SharedCommand;

const WORLD: &str = "browser-shared-view";

// This code runs only in our named isolated world. Command strings are passed
// as data through GVariant and never interpolated into JavaScript source.
const PAGE_OPERATION: &str = r#"
if (self.origin !== allowed) throw new Error('document origin changed');

const visible = element => {
    if (!(element instanceof Element) || !element.isConnected) return false;
    const style = getComputedStyle(element);
    const rect = element.getBoundingClientRect();
    return style.display !== 'none' && style.visibility !== 'hidden'
        && Number(style.opacity) !== 0 && rect.width > 0 && rect.height > 0;
};
const label = element => (element.getAttribute('aria-label') || element.innerText
    || element.getAttribute('title') || '').trim().replace(/\s+/g, ' ').slice(0, 500);
const interactive = element => element.matches(
    'a[href], button, input[type=button], input[type=submit], [role=button], [role=link]'
);
const disabled = element => Boolean(
    element.disabled || element.getAttribute('aria-disabled') === 'true'
);
const cssSelector = element => {
    if (element.id) {
        const idSelector = `#${CSS.escape(element.id)}`;
        if (document.querySelectorAll(idSelector).length === 1) return idSelector;
    }
    const parts = [];
    for (let current = element; current && current.nodeType === Node.ELEMENT_NODE;
         current = current.parentElement) {
        if (current === document.documentElement) {
            parts.unshift('html');
            break;
        }
        const tag = current.localName;
        const siblings = [...(current.parentElement?.children || [])]
            .filter(sibling => sibling.localName === tag);
        parts.unshift(`${tag}:nth-of-type(${siblings.indexOf(current) + 1})`);
    }
    return parts.join(' > ');
};
const controls = [...document.querySelectorAll(
    'a[href], button, input[type=button], input[type=submit], [role=button], [role=link]'
)].filter(element => visible(element) && label(element));

switch (operation) {
case 'url': return location.origin + location.pathname;
case 'title': return document.title;
case 'text': {
    if (!target.trim()) return (document.body?.innerText || '').slice(0, 100000);
    let matches;
    try { matches = [...document.querySelectorAll(target)]; }
    catch (_) { throw new Error('invalid text target selector'); }
    if (matches.length !== 1 || !visible(matches[0]))
        throw new Error('text target is not one visible element');
    return (matches[0].innerText || '').slice(0, 100000);
}
case 'snapshot': return JSON.stringify(controls.map(element => ({
    label: label(element),
    role: element.getAttribute('role') || (element.matches('a[href]') ? 'link' : 'button'),
    selector: cssSelector(element),
    disabled: disabled(element),
})));
case 'click': {
    let matches;
    try { matches = [...document.querySelectorAll(target)]; }
    catch (_) { throw new Error('invalid target selector'); }
    if (matches.length !== 1 || !visible(matches[0]) || !interactive(matches[0]))
        throw new Error('target is not one visible interactive control');
    if (disabled(matches[0])) throw new Error('target is disabled');
    matches[0].click();
    return 'clicked';
}
case 'email': {
    const inputs = [...document.querySelectorAll('input[type="email"]')]
        .filter(element => visible(element) && !element.disabled && !element.readOnly);
    if (inputs.length !== 1) throw new Error('page must have exactly one visible writable email input');
    const input = inputs[0];
    input.focus();
    input.value = target;
    input.dispatchEvent(new Event('input', {bubbles: true}));
    input.dispatchEvent(new Event('change', {bubbles: true}));
    if (input.value !== target) throw new Error('email field rejected the value');
    return 'success';
}
case 'press': {
    const element = document.activeElement;
    if (!visible(element) || !interactive(element))
        throw new Error('focused target is not a visible interactive control');
    if (disabled(element)) throw new Error('focused target is disabled');
    if (target !== 'Enter' && target !== ' ')
        throw new Error('only Enter and Space are supported');
    element.click();
    return 'activated';
}
default: throw new Error('unsupported operation');
}
"#;

/// Execute one page-scoped operation against the supplied WebView only.
pub(super) fn execute(
    web_view: &WebView,
    allowed: &str,
    command: SharedCommand,
    reply: SyncSender<Result<String, String>>,
) {
    let committed = match committed_origin(web_view) {
        Ok(origin) if origin == allowed => origin,
        Ok(_) => {
            return answer(
                &reply,
                Err("current page origin does not match the allowed origin".into()),
            );
        }
        Err(error) => return answer(&reply, Err(error)),
    };

    let (operation, target) = match command {
        SharedCommand::List => {
            return answer(
                &reply,
                Err("tab discovery belongs to the browser window model".into()),
            );
        }
        SharedCommand::Url => ("url", String::new()),
        SharedCommand::Title => ("title", String::new()),
        SharedCommand::Text(selector) => ("text", selector),
        SharedCommand::Snapshot => ("snapshot", String::new()),
        SharedCommand::Click(selector) => ("click", selector),
        SharedCommand::Press(key) => ("press", key),
        SharedCommand::Email(email) => ("email", email),
        SharedCommand::Open(uri) => {
            let url = match safe_same_origin_url(&uri, &committed) {
                Ok(url) => url,
                Err(error) => return answer(&reply, Err(error)),
            };
            web_view.load_uri(url.as_str());
            let mut safe_result = url;
            safe_result.set_query(None);
            safe_result.set_fragment(None);
            return answer(&reply, Ok(safe_result.to_string()));
        }
    };

    if operation == "press" && target != "Enter" && target != " " {
        return answer(&reply, Err("only Enter and Space are supported".into()));
    }

    let args = glib::VariantDict::new(None);
    args.insert("allowed", &committed);
    args.insert("operation", operation);
    args.insert("target", target.as_str());
    let pending = web_view.call_async_javascript_function_future(
        PAGE_OPERATION,
        Some(&args.end()),
        Some(WORLD),
        None,
    );
    glib::MainContext::ref_thread_default().spawn_local(async move {
        let result = match pending.await {
            Ok(value) => value
                .to_json(0)
                .ok_or_else(|| "shared page returned no result".to_owned())
                .and_then(|json| {
                    serde_json::from_str::<String>(json.as_str())
                        .map_err(|_| "shared page returned a non-string result".to_owned())
                }),
            Err(_) => Err("shared page operation failed".to_owned()),
        };
        answer(&reply, result);
    });
}

fn answer(reply: &SyncSender<Result<String, String>>, result: Result<String, String>) {
    let _ = reply.send(result);
}

fn committed_origin(web_view: &WebView) -> Result<String, String> {
    if web_view.is_loading() {
        return Err("page is loading; committed origin is not available".into());
    }
    let uri = web_view
        .uri()
        .ok_or_else(|| "page has no committed URI".to_owned())?;
    origin(&uri).ok_or_else(|| "page must use HTTPS or HTTP on localhost".into())
}

fn origin(uri: &str) -> Option<String> {
    let url = Url::parse(uri).ok()?;
    match (url.scheme(), url.host_str()?) {
        ("https", _) | ("http", "localhost") => Some(url.origin().ascii_serialization()),
        _ => None,
    }
}

fn safe_same_origin_url(uri: &str, allowed: &str) -> Result<Url, String> {
    let url = Url::parse(uri).map_err(|error| format!("invalid URL: {error}"))?;
    if !url.username().is_empty() || url.password().is_some() {
        return Err("URL credentials are not allowed".into());
    }
    let target_origin =
        origin(uri).ok_or_else(|| "URL must use HTTPS or HTTP on localhost".to_owned())?;
    if target_origin != allowed {
        return Err("URL origin does not match the allowed origin".into());
    }
    Ok(url)
}

#[cfg(test)]
mod tests {
    use super::{origin, safe_same_origin_url};

    #[test]
    fn origin_allows_https_and_only_localhost_http() {
        assert_eq!(
            origin("https://example.test/a"),
            Some("https://example.test".into())
        );
        assert_eq!(
            origin("http://localhost:8080/a"),
            Some("http://localhost:8080".into())
        );
        assert_eq!(origin("http://127.0.0.1/a"), None);
        assert_eq!(origin("file:///tmp/page"), None);
    }

    #[test]
    fn open_requires_credential_free_exact_origin_urls() {
        let allowed = "https://example.test";
        assert_eq!(
            safe_same_origin_url("https://example.test/next?q=1#section", allowed)
                .unwrap()
                .as_str(),
            "https://example.test/next?q=1#section"
        );
        assert!(safe_same_origin_url("https://other.test/", allowed).is_err());
        assert!(safe_same_origin_url("https://user:secret@example.test/", allowed).is_err());
        assert!(safe_same_origin_url("javascript:alert(1)", allowed).is_err());
    }
}
