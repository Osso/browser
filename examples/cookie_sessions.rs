//! Do two ephemeral `NetworkSession`s share cookies? Loads one local page in
//! three headless web views: A1 and A2 on session A, B on session B. A1 sets
//! a cookie; prints what A2 and B then see.

use std::io::{Read as _, Write as _};
use std::net::TcpListener;

use glib::object::ObjectExt as _;
use glib::translate::from_glib_full;
use wpe_platform::DisplayExt;
use wpe_webkit::{LoadEvent, NetworkSession, WebView, WebViewExt as _};

unsafe extern "C" {
    fn wpe_display_headless_new() -> *mut wpe_platform::ffi::WPEDisplay;
}

/// Answers every request with an empty HTML page.
fn serve_page() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("port").port();
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let mut request = [0; 4096];
            let _ = stream.read(&mut request);
            let body = "<html><body>cookie probe</body></html>";
            let response = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(response.as_bytes());
        }
    });
    port
}

async fn load(web_view: &WebView, url: &str) {
    let (done, finished) = futures::channel::oneshot::channel();
    let done = std::cell::Cell::new(Some(done));
    let handler = web_view.connect_load_changed(move |_, event| {
        if event == LoadEvent::Finished
            && let Some(sender) = done.take()
        {
            let _ = sender.send(());
        }
    });
    web_view.load_uri(url);
    finished.await.expect("load finished");
    web_view.disconnect(handler);
}

async fn run_script(web_view: &WebView, script: &str) -> String {
    match web_view
        .evaluate_javascript_future(script, None, None)
        .await
    {
        Ok(value) => value.to_str().to_string(),
        Err(error) => format!("error: {error}"),
    }
}

fn main() {
    let display: wpe_platform::Display = unsafe { from_glib_full(wpe_display_headless_new()) };
    DisplayExt::connect(&display).expect("headless display connects");
    let url = format!("http://127.0.0.1:{}/", serve_page());
    let session_a = NetworkSession::new_ephemeral();
    let session_b = NetworkSession::new_ephemeral();
    let view = |session: &NetworkSession| {
        WebView::builder()
            .display(&display)
            .network_session(session)
            .build()
    };
    let (a1, a2, b) = (view(&session_a), view(&session_a), view(&session_b));
    let main_loop = glib::MainLoop::new(None, false);
    let quit = main_loop.clone();
    glib::MainContext::default().spawn_local(async move {
        load(&a1, &url).await;
        let set = run_script(&a1, "document.cookie = 'who=a; path=/'; document.cookie").await;
        println!("A1 after set: {set:?}");
        load(&a2, &url).await;
        println!(
            "A2 (same session): {:?}",
            run_script(&a2, "document.cookie").await
        );
        load(&b, &url).await;
        println!(
            "B (other session): {:?}",
            run_script(&b, "document.cookie").await
        );
        quit.quit();
    });
    main_loop.run();
}
