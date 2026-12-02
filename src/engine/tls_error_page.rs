//! Render the browser's local page for a rejected main-document TLS load.

pub(super) fn render(hostname: &str, reason: &str) -> String {
    let hostname = escape_html(hostname);
    let reason = escape_html(reason);
    format!(
        "<!doctype html>\
         <html lang=\"en\">\
         <head>\
           <meta charset=\"utf-8\">\
           <meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\
           <meta http-equiv=\"Content-Security-Policy\" content=\"default-src 'none'; style-src 'unsafe-inline'\">\
           <title>Connection not private</title>\
           <style>\
             :root {{ color-scheme: light dark; font: 16px/1.6 system-ui, sans-serif; }}\
             body {{ --ink: #202632; --muted: #526071; --panel: #fff7ed; --edge: #c2410c; --surface: #ffffff; box-sizing: border-box; margin: 0; padding: 12vh 1.5rem; color: var(--ink); background: var(--surface); }}\
             @media (prefers-color-scheme: dark) {{ body {{ --ink: #f0f3f7; --muted: #c1cbd8; --panel: #30241d; --edge: #fb923c; --surface: #171b22; }} }}\
             main {{ max-width: 42rem; margin: 0 auto; }}\
             .mark {{ display: flex; align-items: center; gap: .8rem; color: var(--edge); }}\
             .mark svg {{ width: 2.2rem; height: 2.5rem; flex: none; }}\
             h1 {{ margin: 0; font-size: 1.8rem; line-height: 1.2; }}\
             .host {{ margin: 1rem 0; overflow-wrap: anywhere; font-size: 1.2rem; font-weight: 650; }}\
             .reason, .guidance {{ margin-top: 1.25rem; padding: 1rem 1.15rem; border-radius: .45rem; }}\
             .reason {{ border-left: .25rem solid var(--edge); background: var(--panel); }}\
             .guidance {{ border: 1px solid color-mix(in srgb, var(--muted) 35%, transparent); color: var(--muted); }}\
             .label {{ margin: 0 0 .25rem; font-size: .8rem; font-weight: 700; letter-spacing: .04em; text-transform: uppercase; }}\
             p {{ margin-bottom: 0; }}\
           </style>\
         </head>\
         <body><main>\
           <div class=\"mark\" aria-hidden=\"true\">\
             <svg viewBox=\"0 0 40 46\" fill=\"none\" xmlns=\"http://www.w3.org/2000/svg\"><path d=\"M20 2 36 8v12c0 10-6.8 18.2-16 24C10.8 38.2 4 30 4 20V8l16-6Z\" stroke=\"currentColor\" stroke-width=\"3\"/><path d=\"M20 13v11m0 6v.2\" stroke=\"currentColor\" stroke-width=\"3.5\" stroke-linecap=\"round\"/></svg>\
             <h1>This connection is not private</h1>\
           </div>\
           <p class=\"host\">{hostname}</p>\
           <section class=\"reason\" aria-labelledby=\"reason-title\">\
             <p class=\"label\" id=\"reason-title\">Why the browser stopped</p>\
             <p>{reason}</p>\
           </section>\
           <section class=\"guidance\" aria-labelledby=\"guidance-title\">\
             <p class=\"label\" id=\"guidance-title\">What you can do</p>\
             <p>To review the certificate and decide what to do, open Site information from the icon at the left of the address bar.</p>\
           </section>\
         </main></body></html>"
    )
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_the_error_and_guidance_without_active_content() {
        let page = render(
            "<img src=x onerror=alert('x')>&\"site",
            "Certificate expired.",
        );

        assert!(page.contains("<h1>This connection is not private</h1>"));
        assert!(page.contains("&lt;img src=x onerror=alert(&#39;x&#39;)&gt;&amp;&quot;site"));
        assert!(page.contains("<p>Certificate expired.</p>"));
        assert!(page.contains("the icon at the left of the address bar"));
        assert!(page.contains("default-src 'none'; style-src 'unsafe-inline'"));
        assert!(page.contains("prefers-color-scheme: dark"));
        assert!(page.contains("<svg "));
        assert!(!page.contains("<script"));
        assert!(!page.contains("<button"));
        assert!(!page.contains("<a "));
    }
}
