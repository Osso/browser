//! Exercise the WebKit signals and isolated upload world with a local-only page.
use super::*;
use crate::engine::{
    failed_requests::FailedRequests,
    page_context_menu::tests::{fixture_view, wait_for_load},
};
use serde_json::{Value, json};
use std::{
    io::{Read, Write},
    net::TcpListener,
    time::Duration,
};

fn serve() -> String {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let origin = format!("http://{}", server.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut socket in server.incoming().take(2).map(Result::unwrap) {
            socket
                .set_read_timeout(Some(Duration::from_secs(5)))
                .unwrap();
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).unwrap();
            let (status, body) = if buf[..n].starts_with(b"GET /missing?") {
                ("404 Not Found", "missing")
            } else {
                (
                    "200 OK",
                    r#"<form><input type=file id=doc onchange="document.title=this.files[0].name+':'+this.files[0].size"></form><img src='/missing?private=1'>"#,
                )
            };
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    origin
}

#[cfg(feature = "panels")]
async fn attach_dummy(view: &WebView, origin: &str) {
    use crate::shared_tab::upload::Operation;
    async fn issue(view: &WebView, origin: &str, op: Operation) -> Result<String, String> {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        execute(view, origin, SharedCommand::Upload(op), tx);
        for _ in 0..100 {
            if let Ok(result) = rx.try_recv() {
                return result;
            }
            glib::timeout_future(Duration::from_millis(30)).await;
        }
        panic!("upload timed out")
    }
    let prep = Operation::Prepare {
        target: "#doc".into(),
        nonce: "dummy".into(),
    };
    let ready = issue(view, origin, prep).await.unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&ready).unwrap(),
        json!({"origin":origin,"multiple":false})
    );
    let attach = || Operation::Attach {
        target: "#doc".into(),
        nonce: "dummy".into(),
        origin: origin.into(),
        files: vec![json!({"name":"dummy.txt","type":"text/plain","data":"YWJj"})],
    };
    assert_eq!(issue(view, origin, attach()).await.unwrap(), "ok");
    assert!(issue(view, origin, attach()).await.is_err());
    assert_eq!(view.title().as_deref(), Some("dummy.txt:3"));
}

#[test]
#[ignore = "requires WPE headless graphics and local networking"]
fn shared_document_fixture() {
    glib::MainContext::default().block_on(async {
        let origin = serve();
        let view = fixture_view();
        #[cfg(feature = "panels")]
        super::upload::install(&view.user_content_manager().unwrap());
        let failed = FailedRequests::connect(&view);
        wait_for_load(&view, || view.load_uri(&origin)).await;
        let rows: Value = serde_json::from_str(&failed.snapshot_json()).unwrap();
        assert_eq!(
            rows,
            json!([{"url":format!("{origin}/missing"),"status":404,"method":"GET","error":null}])
        );
        #[cfg(feature = "panels")]
        attach_dummy(&view, &origin).await;
        wait_for_load(&view, || view.load_html("<title>next</title>", None)).await;
        assert_eq!(failed.snapshot_json(), "[]");
    });
}
