//! Exercise the WebKit signals and isolated upload world with a local-only page.
use super::*;
use crate::engine::{
    failed_requests::FailedRequests,
    page_context_menu::tests::{fixture_view, wait_for_load},
};
use crate::shared_tab::PointerStyle;
use glib::object::ObjectExt as _;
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
                    r#"<title>Loaded</title><input id=locked readonly><button disabled>Stop</button><input class=dup><input class=dup><script>console.error('early'); throw new Error('initial exception')</script><form><input type=file id=doc style=display:none onchange="document.title=this.files[0].name+':'+this.files[0].size"></form><img src='/missing?private=1'>"#,
                )
            };
            write!(socket,"HTTP/1.1 {status}\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    origin
}

async fn issue(view: &WebView, origin: &str, command: SharedCommand) -> Result<String, String> {
    let command = match command {
        SharedCommand::Click(target, style) => {
            let order = ("click", target.as_str(), style);
            let place = Default::default();
            let point = page_input::aim(view.clone(), origin, order, &place, None).await?;
            page_input::click(&view.downgrade(), point, style, None).await?;
            return Ok("clicked".into());
        }
        SharedCommand::Hover(target, style) => {
            let order = ("hover", target.as_str(), style);
            page_input::aim(view.clone(), origin, order, &Default::default(), None).await?;
            return Ok("ok".into());
        }
        SharedCommand::Press(key) => {
            page_input::press(view, &key, None).await?;
            return Ok("pressed".into());
        }
        command => command,
    };
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    execute(view, origin, command, None, tx);
    // Allow the full three-second actionability timeout plus the WebKit round trip.
    for _ in 0..150 {
        if let Ok(result) = rx.try_recv() {
            return result;
        }
        glib::timeout_future(Duration::from_millis(30)).await;
    }
    panic!("page operation timed out")
}

async fn check_readiness(view: &WebView, origin: &str) {
    use SharedCommand::*;
    assert_eq!(issue(view, origin, Title).await.unwrap(), "Loaded");
    for (kind, target, expected) in [
        ("attached", "#locked", "true"),
        ("ready", "button", "false"),
        ("load", "interactive", "true"),
        ("text", "Stop", "true"),
        ("visible", "#locked", "true"),
        ("url", origin, "true"),
    ] {
        let state = issue(view, origin, WaitState(target.into(), kind.into()))
            .await
            .unwrap();
        assert_eq!(state, expected, "{kind}");
    }
    for (op, reason) in [
        (
            Click("button".into(), PointerStyle::Hand),
            "click timed out: disabled",
        ),
        (Fill("#locked".into(), "x".into()), "not editable"),
        (Type(".dup".into(), "x".into()), "ambiguous target"),
    ] {
        assert_eq!(issue(view, origin, op).await.unwrap_err(), reason);
    }
}

fn snapshot_of(scope: &str, diff: bool) -> SharedCommand {
    SharedCommand::Snapshot {
        scope: scope.into(),
        diff,
        baseline: true,
    }
}

async fn check_snapshots(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let html = r#"<section><label>Name<input id=name value=secret></label><label>Country<select aria-labelledby=chosen><option id=chosen>Italy</option></select></label><ul><li>Item B<button id=edit>Edit</button><textarea>secret</textarea></li></ul><button title=Submit></button><input type=checkbox checked><div style='opacity:0'><button>Invisible</button></div></section>"#;
    let script = format!("document.body.insertAdjacentHTML('beforeend', `{html}`)");
    issue(view, origin, Eval(script)).await.unwrap();
    let snapshot = |diff| snapshot_of("section", diff);
    let raw = issue(view, origin, snapshot(false)).await.unwrap();
    assert!(!raw.contains("secret"), "{raw}");
    let rows: Value = serde_json::from_str(&raw).unwrap();
    assert_eq!(rows[0]["label"], "Name");
    assert_eq!(rows[1]["selected"], "Italy");
    assert_eq!(rows[1]["label"], "Country");
    assert_eq!(rows[4]["label"], "Submit");
    assert_eq!(rows[5]["checked"], true);
    assert_eq!(rows.as_array().unwrap().len(), 6);
    let edit = &rows[2];
    assert!(edit["context"].as_str().unwrap().contains("Item B"));
    let reference = edit["ref"].as_str().unwrap();
    assert!(reference.starts_with('@'));
    assert_eq!(issue(view, origin, snapshot(true)).await.unwrap(), "[]");
    assert_eq!(
        issue(view, origin, Count("role=button[name=Edit]".into()))
            .await
            .unwrap(),
        "1"
    );
    issue(
        view,
        origin,
        Eval("document.querySelector('#edit').textContent='Saved'".into()),
    )
    .await
    .unwrap();
    let changed = issue(view, origin, snapshot(true)).await.unwrap();
    let rows: Value = serde_json::from_str(&changed).unwrap();
    assert_eq!(rows[0]["ref"], reference);
    assert_eq!(rows[0]["label"], "Saved");
    issue(
        view,
        origin,
        Eval("document.querySelector('#edit').outerHTML='<button id=edit>Saved</button>'".into()),
    )
    .await
    .unwrap();
    assert_eq!(
        issue(view, origin, Click(reference.into(), PointerStyle::Direct))
            .await
            .unwrap_err(),
        "stale reference"
    );
}

async fn check_controls(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let html = r#"<select id=land><option value=x>it</option><option value=it>Italy</option></select><input id=news type=checkbox><button id=preview onpointerenter=\"this.textContent='Hover'\">Preview</button><div style='height:1800px'></div>"#;
    issue(
        view,
        origin,
        Eval(format!(
            "document.body.insertAdjacentHTML('beforeend',`{html}`)"
        )),
    )
    .await
    .unwrap();
    for op in [
        Select("#land".into(), "it".into()),
        Check("#news".into(), true),
        Check("#news".into(), true),
        Hover("#preview".into(), PointerStyle::Hand),
    ] {
        assert_eq!(issue(view, origin, op).await.unwrap(), "ok");
    }
    let read = || {
        Eval(
            "[document.querySelector('#land').value,document.querySelector('#news').checked]"
                .into(),
        )
    };
    assert_eq!(issue(view, origin, read()).await.unwrap(), r#"["it",true]"#);
    issue(view, origin, Check("#news".into(), false))
        .await
        .unwrap();
    assert_eq!(
        issue(view, origin, read()).await.unwrap(),
        r#"["it",false]"#
    );
    use wpe_platform::ViewExt as _;
    let surface = view.wpe_view().unwrap();
    surface.unmap();
    issue(view, origin, Eval("scrollTo(0,0); true".into()))
        .await
        .unwrap();
    issue(view, origin, Scroll(String::new(), 0, 80))
        .await
        .unwrap();
    glib::timeout_future(Duration::from_millis(500)).await;
    assert_eq!(
        issue(view, origin, Eval("scrollY".into())).await.unwrap(),
        "80"
    );
    surface.map();
}

async fn check_clicks(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let setup = r#"
        document.body.innerHTML = `<button id="open">Open</button>
            <div hidden style="transition:transform .3s;transform:translateY(40px)">
                <button id="ok">OK</button>
            </div>`;
        const dialog = document.querySelector('div');
        const events = [];
        document.querySelector('#open').onclick = () => {
            dialog.hidden = false;
            requestAnimationFrame(() => requestAnimationFrame(() => dialog.style.transform = 'none'));
        };
        document.querySelector('#ok').onclick = () => setTimeout(() => {
            const button = document.createElement('button');
            button.id = 'late';
            button.textContent = 'Late';
            const types = ['pointerover', 'mouseover', 'pointerenter', 'mouseenter',
                'pointerdown', 'mousedown', 'pointerup', 'mouseup', 'click'];
            for (const type of types) {
                button.addEventListener(type, e => {
                    events.push([e.type, e.buttons, e.isTrusted]);
                    document.body.dataset.events = JSON.stringify(events);
                });
            }
            document.body.append(button);
        }, 500);
        true
    "#;
    issue(view, origin, Eval(setup.into())).await.unwrap();
    for selector in ["#open", "#ok", "#late"] {
        issue(view, origin, Click(selector.into(), PointerStyle::Direct))
            .await
            .unwrap();
    }
    let events = issue(
        view,
        origin,
        Eval("JSON.parse(document.body.dataset.events)".into()),
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&events).unwrap(),
        json!([
            ["pointerover", 0, true],
            ["mouseover", 0, true],
            ["pointerenter", 0, true],
            ["mouseenter", 0, true],
            ["pointerdown", 1, true],
            ["mousedown", 1, true],
            ["pointerup", 0, true],
            ["mouseup", 0, true],
            ["click", 0, true]
        ])
    );
}

/// `#aim` moves away or gets a cover when the pointer starts to move.
async fn check_hand(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let setup = r#"
        document.body.innerHTML = `<div style="height:300px"></div>
            <button id=aim style="position:relative;width:120px;height:40px">Aim</button>
            <div id=cover hidden style="position:fixed;inset:0"></div>`;
        const aim = document.querySelector('#aim');
        const seen = document.body.dataset;
        const actions = {
            shift: () => aim.style.left = '200px',
            cover: () => document.querySelector('#cover').hidden = false,
        };
        let pressed = 0;
        addEventListener('mousemove', () => {
            seen.moves++;
            actions[seen.action]?.();
        });
        aim.addEventListener('mousedown', () => pressed = performance.now());
        aim.addEventListener('click', e => {
            seen.click = JSON.stringify([e.offsetX, e.offsetY, performance.now() - pressed]);
        });
        true
    "#;
    issue(view, origin, Eval(setup.into())).await.unwrap();
    for action in ["none", "shift", "cover"] {
        let start = format!(
            "Object.assign(document.body.dataset, {{moves: 0, click: '[]', action: '{action}'}}); true"
        );
        issue(view, origin, Eval(start)).await.unwrap();
        let result = issue(view, origin, Click("#aim".into(), PointerStyle::Hand)).await;
        let moves: usize = body_data(view, origin, "moves").await.parse().unwrap();
        let click: Vec<f64> =
            serde_json::from_str(&body_data(view, origin, "click").await).unwrap();
        assert!(moves > 5, "{action}: {moves}");
        if action == "cover" {
            assert_eq!(result.unwrap_err(), "click timed out: obstructed");
            assert!(click.is_empty(), "{click:?}");
            continue;
        }
        result.unwrap();
        let [x, y, held] = click[..] else {
            panic!("{action}: {click:?}")
        };
        assert!(
            (0.0..120.0).contains(&x) && (0.0..40.0).contains(&y),
            "{click:?}"
        );
        assert!(held > 40.0, "{click:?}");
    }
}

/// Reads one value that the page keeps in the `data-` attributes of its body.
async fn body_data(view: &WebView, origin: &str, name: &str) -> String {
    let script = format!("document.body.dataset.{name}");
    let json = issue(view, origin, SharedCommand::Eval(script)).await;
    serde_json::from_str(&json.unwrap()).unwrap()
}

async fn check_fields(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let setup = r#"
        document.body.innerHTML = `<input id=name value=initial data-empty>
            <input id=secret type=password value=synthetic>
            <div id=form><noscript><b>x</b></noscript><input type=password value=synthetic>
                <input id=otp type=tel autocomplete="section-login ONE-TIME-CODE" value=synthetic>
                <template><input type=password value=synthetic></template></div>
            <input id=range type=range min=0 max=1 step=0.1 value=0.4>`;
        document.querySelector('#name').value = 'live';
        const seen = document.body.dataset, range = document.querySelector('#range');
        seen.events = '';
        for (const type of ['input', 'change'])
            range.addEventListener(type, () => seen.events += type + range.value + ' ');
        true
    "#;
    issue(view, origin, Eval(setup.into())).await.unwrap();
    let target = |selector: &str| selector.to_owned();
    let attr = |selector: &str, name: &str| Attr(selector.into(), name.into());
    let range = |value: &str| Fill("#range".into(), value.into());
    for (command, expected) in [
        (FieldValue(target("#name")), Ok("live")),
        (attr("#name", "value"), Ok("\"initial\"")),
        (attr("#name", "data-empty"), Ok("\"\"")),
        (attr("#name", "missing"), Ok("null")),
        (FieldValue(target("#form")), Err("invalid argument")),
        (FieldValue(target("#none")), Err("target not found")),
        (Html(target("input")), Err("ambiguous target")),
        (FieldValue(target("#secret")), Err("denied")),
        (attr("#secret", "VALUE"), Err("denied")),
        (FieldValue(target("#otp")), Err("denied")),
        (attr("#otp", "value"), Err("denied")),
        (range("0.35"), Err("invalid argument")),
        (range("2"), Err("invalid argument")),
        (range("high"), Err("invalid argument")),
        (range(""), Err("invalid argument")),
        (range("0x1"), Err("invalid argument")),
        (Eval("document.body.dataset.events".into()), Ok("\"\"")),
        (range("0.3"), Ok("✓ Filled")),
        (FieldValue(target("#range")), Ok("0.3")),
        (
            Eval("document.body.dataset.events".into()),
            Ok("\"input0.3 change0.3 \""),
        ),
    ] {
        let label = format!("{command:?}, expected {expected:?}");
        let result = issue(view, origin, command).await;
        assert_eq!(
            result.as_deref().map_err(String::as_str),
            expected,
            "{label}"
        );
    }
    let html = issue(view, origin, Html("#form".into())).await.unwrap();
    assert!(html.contains("type=\"password\""), "{html}");
    assert!(!html.contains("synthetic"), "{html}");
}

async fn check_keys(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let setup = r#"
        document.body.innerHTML = '<input id=first><input id=second value=old>';
        const keys = [];
        document.addEventListener('keydown', e => {
            keys.push([e.key, e.ctrlKey, e.shiftKey, e.altKey, e.metaKey].join());
            document.body.dataset.keys = JSON.stringify(keys);
        });
        document.querySelector('#second').focus();
        true
    "#;
    issue(view, origin, Eval(setup.into())).await.unwrap();
    for key in ["Control+a", "x", "Shift+a", "Alt+Meta+k", "shift+tab"] {
        issue(view, origin, Press(key.into())).await.unwrap();
    }
    for key in ["Control+v", "Shift+Insert", "Hyper+a"] {
        let error = issue(view, origin, Press(key.into())).await.unwrap_err();
        assert_eq!(error, "unsupported key");
    }
    let read = "[document.querySelector('#second').value, document.activeElement.id, ...JSON.parse(document.body.dataset.keys)]";
    let expected = json!([
        "xA",
        "first",
        "a,true,false,false,false",
        "x,false,false,false,false",
        "A,false,true,false,false",
        "k,false,false,true,true",
        "Tab,false,true,false,false"
    ]);
    let text = issue(view, origin, Eval(read.into())).await.unwrap();
    let seen: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(seen, expected);
}

/// A click returns after WebKit asked for the tabs it opens, and a busy page cannot hold it.
async fn check_click_wait(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let setup = r#"
        document.body.innerHTML = `<a id=link target=_blank href="/link">link</a>
            <button id=script onclick="window.open('/one'); window.open('/two')">script</button>
            <button id=busy onclick="for (const end = Date.now() + 2500; Date.now() < end;);">busy</button>`;
        true
    "#;
    issue(view, origin, Eval(setup.into())).await.unwrap();
    let asked = std::rc::Rc::new(std::cell::Cell::new(0));
    let count = asked.clone();
    let create = view.connect_create(move |source, _| {
        count.set(count.get() + 1);
        WebView::builder().related_view(source).build()
    });
    for (target, opened) in [("#link", 1), ("#script", 2)] {
        asked.set(0);
        issue(view, origin, Click(target.into(), PointerStyle::Direct))
            .await
            .unwrap();
        assert_eq!(asked.get(), opened, "{target}");
    }
    view.disconnect(create);
    let started = std::time::Instant::now();
    issue(view, origin, Click("#busy".into(), PointerStyle::Direct))
        .await
        .unwrap();
    assert!(started.elapsed() < Duration::from_secs(2));
}

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
fn full_screenshot_at_fractional_display_scale() {
    use wpe_platform::ToplevelExt as _;
    glib::MainContext::default().block_on(async {
        let view = fixture_view();
        let platform = view.wpe_view().unwrap();
        let toplevel = platform.toplevel().unwrap();
        toplevel.scale_changed(1.15);
        toplevel.resize(832, 565);
        view.set_zoom_level(1.35);
        let origin = "http://localhost";
        wait_for_load(&view, || {
            view.load_html("<!doctype html><body style='margin:0'><div style='height:4743px;background:linear-gradient(white,red)'></div>", Some(origin));
        }).await;
        let state = || SharedCommand::Eval("[innerWidth,innerHeight,devicePixelRatio,document.documentElement.scrollWidth,document.documentElement.scrollHeight,scrollY]".into());
        issue(&view, origin, SharedCommand::Eval("scrollTo(0,80); true".into())).await.unwrap();
        let before = issue(&view, origin, state()).await.unwrap();
        let image = view.snapshot_future(SnapshotRegion::FullDocument, SnapshotOptions::NONE).await.unwrap();
        let encoded = issue(&view, origin, SharedCommand::ScreenshotFull).await.unwrap_or_else(|error| panic!("{error}: {before}, snapshot {}x{}",image.width(),image.height()));
        let png = base64::engine::general_purpose::STANDARD.decode(encoded).unwrap();
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert!(info.height >= 7362, "{before}: {info:?}");
        let bottom = (info.height as usize - 3) * info.line_size + info.line_size / 2;
        assert!(pixels[bottom] > 245 && pixels[bottom+1] < 10 && pixels[bottom+2] < 10);
        assert_eq!(issue(&view, origin, state()).await.unwrap(), before);
    });
}

async fn check_full_screenshot(view: &WebView, origin: &str) {
    use SharedCommand::*;
    let page = |height: u32| {
        Eval(format!(
            "document.body.innerHTML='<div style=\"width:1500px;height:{height}px\"></div>';
             document.body.style.margin='0'; scrollTo(0,80); true"
        ))
    };
    let state = || Eval("[scrollX,scrollY,innerWidth,innerHeight]".into());
    issue(view, origin, page(2500)).await.unwrap();
    let before = issue(view, origin, state()).await.unwrap();
    for zoom in [1.0, 1.5] {
        view.set_zoom_level(zoom);
        let encoded = issue(view, origin, ScreenshotFull).await.unwrap();
        let png = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .unwrap();
        let side = |at: usize| u32::from_be_bytes(png[at..at + 4].try_into().unwrap());
        let expected = [1500., 2500.].map(|side: f64| (side * zoom) as u32);
        assert_eq!([side(16), side(20)], expected);
    }
    view.set_zoom_level(1.0);
    assert_eq!(issue(view, origin, state()).await.unwrap(), before);
    issue(view, origin, page(50_000)).await.unwrap();
    assert_eq!(
        issue(view, origin, ScreenshotFull).await.unwrap_err(),
        "page is too large for a full screenshot"
    );
}

async fn check_screenshots(view: &WebView, origin: &str) {
    use SharedCommand::*;
    issue(view,origin,Eval("document.body.innerHTML='<button style=\"position:fixed;left:24px;top:40px;width:144px;height:48px;border:0;background:green\" id=clip>Capture</button>'".into())).await.unwrap();
    let raw = issue(view, origin, snapshot_of("", false)).await.unwrap();
    let rows: Value = serde_json::from_str(&raw).unwrap();
    let target = rows[0]["ref"].as_str().unwrap();
    let encoded = issue(view, origin, ScreenshotElement(target.to_owned()))
        .await
        .unwrap();
    let png = base64::engine::general_purpose::STANDARD
        .decode(encoded)
        .unwrap();
    assert_eq!(&png[16..24], &[0, 0, 0, 144, 0, 0, 0, 48]);
    let plain = issue(view, origin, Screenshot).await.unwrap();
    let marked = issue(view, origin, ScreenshotAnnotated).await.unwrap();
    assert_ne!(plain, marked);
    assert_eq!(plain, issue(view, origin, Screenshot).await.unwrap());
    assert_eq!(
        issue(view, origin, snapshot_of("", true)).await.unwrap(),
        "[]"
    );
}

fn dummy_upload(target: &str) -> SharedCommand {
    SharedCommand::Attach(crate::shared_tab::upload::Upload {
        target: target.into(),
        files: vec![json!({"name":"dummy.txt","type":"text/plain","data":"YWJj"})],
    })
}

async fn attach_dummy(view: &WebView, origin: &str) {
    let other = "http://localhost:1";
    assert_eq!(
        issue(view, other, dummy_upload("#doc")).await.unwrap_err(),
        "current page origin does not match the allowed origin"
    );
    assert_eq!(
        issue(view, origin, dummy_upload(".dup")).await.unwrap_err(),
        "target not found"
    );
    assert_eq!(
        issue(view, origin, dummy_upload("#doc")).await.unwrap(),
        "ok"
    );
    assert_eq!(view.title().as_deref(), Some("dummy.txt:3"));
}

fn serve_reloaded_form() -> (String, std::thread::JoinHandle<()>) {
    let server = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!(
        "http://localhost:{}/form",
        server.local_addr().unwrap().port()
    );
    let worker = std::thread::spawn(move || {
        for body in [
            "<title>old</title>",
            "<input type=file id=doc multiple onchange=\"document.title='new:'+this.files.length\">",
        ] {
            let (mut socket, _) = server.accept().unwrap();
            let mut buf = [0; 4096];
            let n = socket.read(&mut buf).unwrap();
            assert!(buf[..n].starts_with(b"GET /form "));
            write!(socket,"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",body.len()).unwrap();
        }
    });
    (url, worker)
}

/// `open` returns before the replacement commits; `attach` must wait for it.
async fn attach_during_same_url_reload() {
    use crate::engine::{cli_page, connect_enpass, unbounded};
    let (url, worker) = serve_reloaded_form();
    let view = fixture_view();
    super::upload::install(&view.user_content_manager().unwrap());
    let (events, _rx) = unbounded();
    let state = connect_enpass(1, &view, &Default::default(), &events, false);
    wait_for_load(&view, || view.load_uri(&url)).await;
    let old = state.borrow().document_id.clone().unwrap();
    view.load_uri(&url);
    assert!(view.is_loading());
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    let failures = FailedRequests::default();
    let document = cli_page::TabDocument {
        view: &view,
        state: &state,
        failures: &failures,
        dialogs: None,
    };
    cli_page::dispatch_when_ready(document, dummy_upload("#doc"), tx);
    for _ in 0..120 {
        if let Ok(result) = rx.try_recv() {
            assert_eq!(result.unwrap(), "ok");
            assert_ne!(state.borrow().document_id.as_ref(), Some(&old));
            assert_eq!(view.title().as_deref(), Some("new:1"));
            worker.join().unwrap();
            return;
        }
        glib::timeout_future(Duration::from_millis(30)).await;
    }
    panic!("attach timed out after same-URL navigation");
}

/// A load that ends without a commit gives the displayed document back to page
/// commands, Enpass and dialogs, under its own origin.
async fn keep_document_after_uncommitted_load() {
    use crate::engine::{cli_page, connect_enpass, downloads, script_dialog::Dialogs, unbounded};
    use crate::shared_tab::DialogAction;
    let plain = downloads::tests::serve();
    // Enpass accepts HTTP only on localhost.
    let login = plain.replace("127.0.0.1", "localhost");
    let view = fixture_view();
    let (events, _rx) = unbounded();
    let router = crate::engine::PasskeyRouter::default();
    let state = connect_enpass(1, &view, &router, &events, false);
    let dialogs = Dialogs::connect(1, &view, &events, true, false).unwrap();
    let failures = FailedRequests::connect(&view);
    // Without a displayed document there is nothing to bind.
    wait_for_load(&view, || view.load_uri(&format!("{plain}/no-content"))).await;
    assert!(state.borrow().document_id.is_none());
    for (origin, elsewhere, login_origin, target) in [
        (&plain, &login, None, "/attachment"),
        (&login, &plain, Some(&login), "/attachment"),
        (&login, &plain, Some(&login), "/no-content"),
        (&login, &plain, Some(&login), "/slow"),
    ] {
        wait_for_load(&view, || view.load_uri(&format!("{origin}/file"))).await;
        let old = state.borrow().document_id.clone().unwrap();
        wait_for_load(&view, || {
            view.load_uri(&format!("{elsewhere}{target}"));
            if target == "/slow" {
                let view = view.clone();
                glib::timeout_add_local_once(Duration::from_millis(200), move || {
                    view.stop_loading();
                });
            }
        })
        .await;
        {
            let state = state.borrow();
            let bound = state.document_id.as_ref().unwrap();
            assert_ne!(bound, &old, "{target}");
            assert_eq!(state.committed_origin.as_ref(), login_origin, "{target}");
            assert!(router.borrow().keys().eq([bound]), "{target}");
        }
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        let read = SharedCommand::Eval("document.body.innerText".into());
        let document = cli_page::TabDocument {
            view: &view,
            state: &state,
            failures: &failures,
            dialogs: None,
        };
        cli_page::dispatch_when_ready(document, read, tx);
        glib::timeout_future(Duration::from_millis(300)).await;
        assert_eq!(rx.try_recv().unwrap().unwrap(), r#""data""#, "{target}");
        view.evaluate_javascript_future("setTimeout(() => alert('kept')); 0", None, None)
            .await
            .unwrap();
        glib::timeout_future(Duration::from_millis(300)).await;
        let shown = dialogs.agent_dialog(DialogAction::Inspect).unwrap();
        let shown: Value = serde_json::from_str(&shown).unwrap();
        assert_eq!(shown["origin"], origin.as_str(), "{target}");
        dialogs.cancel();
    }
    // While a load can still commit, no command may reach the old document.
    view.load_uri(&format!("{login}/slow"));
    glib::timeout_future(Duration::from_millis(200)).await;
    assert!(state.borrow().document_id.is_none());
}

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics and local networking"]
fn shared_document_fixture() {
    glib::MainContext::default().block_on(async {
        let origin = serve();
        let view = fixture_view();
        super::upload::install(&view.user_content_manager().unwrap());
        install_controls(&view);
        install_runtime(&view);
        let failed = FailedRequests::connect(&view);
        wait_for_load(&view, || view.load_uri(&origin)).await;
        check_readiness(&view, &origin).await;
        check_snapshots(&view, &origin).await;
        let rows: Value = serde_json::from_str(&failed.snapshot_json()).unwrap();
        assert_eq!(
            rows,
            json!([{"url":format!("{origin}/missing"),"status":404,"method":"GET","error":null}])
        );
        let console = issue(&view, &origin, SharedCommand::RuntimeConsole)
            .await
            .unwrap();
        let errors = issue(&view, &origin, SharedCommand::RuntimeExceptions)
            .await
            .unwrap();
        assert!(console.contains("early"), "{console}");
        assert!(errors.contains("initial exception"), "{errors}");
        let other = fixture_view();
        wait_for_load(&other, || {
            other.load_html("<title>ordinary</title>", Some(&origin))
        })
        .await;
        for command in [
            SharedCommand::RuntimeConsole,
            SharedCommand::RuntimeExceptions,
        ] {
            assert_eq!(
                issue(&other, &origin, command).await.unwrap_err(),
                "unavailable"
            );
        }
        attach_dummy(&view, &origin).await;
        check_controls(&view, &origin).await;
        check_clicks(&view, &origin).await;
        check_hand(&view, &origin).await;
        check_screenshots(&view, &origin).await;
        check_fields(&view, &origin).await;
        check_keys(&view, &origin).await;
        check_click_wait(&view, &origin).await;
        crate::engine::downloads::tests::check_downloads().await;
        check_full_screenshot(&view, &origin).await;
        wait_for_load(&view, || {
            view.load_html("<title>next</title>", Some(&origin))
        })
        .await;
        for command in [
            SharedCommand::RuntimeConsole,
            SharedCommand::RuntimeExceptions,
        ] {
            assert_eq!(issue(&view, &origin, command).await.unwrap(), "[]");
        }
        assert_eq!(failed.snapshot_json(), "[]");
        attach_during_same_url_reload().await;
        keep_document_after_uncommitted_load().await;
    });
}

#[test]
#[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics and local networking"]
fn a_failed_load_reports_its_failure() {
    use crate::engine::{cli_page, connect_enpass, unbounded};
    glib::MainContext::default().block_on(async {
        let site = serve();
        let port = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let closed = format!("http://{}/", port.local_addr().unwrap());
        drop(port);
        let view = fixture_view();
        let (events, _rx) = unbounded();
        let state = connect_enpass(1, &view, &Default::default(), &events, false);
        let failures = FailedRequests::connect(&view);
        let ask = async |command| {
            let document = cli_page::TabDocument {
                view: &view,
                state: &state,
                failures: &failures,
                dialogs: None,
            };
            let (tx, rx) = std::sync::mpsc::sync_channel(1);
            cli_page::dispatch_when_ready(document, command, tx);
            for _ in 0..100 {
                if let Ok(answer) = rx.try_recv() {
                    return answer;
                }
                glib::timeout_future(Duration::from_millis(40)).await;
            }
            panic!("no answer")
        };
        for _ in 0..2 {
            view.load_uri(&closed);
            let error = ask(SharedCommand::Title).await.unwrap_err();
            assert!(error.starts_with("page did not load: "), "{error}");
            let rows: Value = serde_json::from_str(&failures.snapshot_json()).unwrap();
            assert_eq!(
                rows,
                json!([{"url":closed,"status":null,"method":"GET","error":"network"}])
            );
            assert!(ask(SharedCommand::Screenshot).await.is_ok());
        }
        wait_for_load(&view, || view.load_uri(&site)).await;
        assert_eq!(failures.page_error(), None);
        assert!(!failures.snapshot_json().contains(&closed));
        assert!(ask(SharedCommand::Title).await.is_ok());
    });
}
