//! Downloads that a page starts. Agent tabs list them for browser-cli; ordinary tabs report them to the user.

use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    fs::{self, File},
    io::ErrorKind,
    path::{Path, PathBuf},
    rc::Rc,
    sync::atomic::{AtomicU64, Ordering},
};

use futures::channel::mpsc::UnboundedSender;
use glib::object::{Cast as _, ObjectExt as _};
use serde::Serialize;
use wpe_webkit::{
    Download, DownloadError, NetworkSession, PolicyDecision, PolicyDecisionExt as _,
    ResponsePolicyDecision, WebView, WebViewExt as _,
};

use super::{Event, TabId, failed_requests::public_url, send_event, send_page_identity};

const MAX_ROWS: usize = 32;
/// Leaves room for a number and for WebKit's suffix in a 255-byte file name.
const MAX_NAME_BYTES: usize = 200;
/// WebKit writes to this name beside the destination, then renames the file.
const PARTIAL_SUFFIX: &str = ".wkdownload";

/// IDs stay unique when a tab sleeps, moves or closes during a download.
static NEXT_REPORT: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    Running,
    Finished,
    Failed(&'static str),
}

/// Tells the user about the downloads of an ordinary tab.
#[derive(Clone)]
pub(super) struct Reporter {
    pub(super) tab: TabId,
    pub(super) events: UnboundedSender<Event>,
    /// Keeps file names out of the log.
    pub(super) private: bool,
}

impl Reporter {
    fn start(&self, view: &WebView, row: &Row) -> Report {
        let report = Report {
            reporter: self.clone(),
            id: NEXT_REPORT.fetch_add(1, Ordering::Relaxed),
        };
        report.send(row);
        let displayed = view
            .back_forward_list()
            .and_then(|list| list.current_item());
        match displayed.and_then(|item| item.uri()) {
            Some(uri) => self.restore_address(uri.into()),
            None => self.report_blank_tab(view),
        }
        report
    }

    /// A typed address replaced the one of the page that stays displayed.
    fn restore_address(&self, uri: String) {
        let event = Event::Uri { tab: self.tab, uri };
        send_page_identity(&self.events, event, self.private);
    }

    /// The first load of this tab became the download, so the tab has nothing to show.
    fn report_blank_tab(&self, view: &WebView) {
        let reporter = self.clone();
        // A script can write into a popup that never loaded a document.
        view.evaluate_javascript(
            "!document.body?.hasChildNodes()",
            None,
            None,
            gio::Cancellable::NONE,
            move |blank| match blank {
                Ok(blank) if blank.to_boolean() => {
                    send_event(&reporter.events, Event::BlankTabDownloaded(reporter.tab));
                }
                Ok(_) => {}
                Err(error) => log::warn!("inspect tab {} for a download: {error}", reporter.tab),
            },
        );
    }
}

struct Report {
    reporter: Reporter,
    id: u64,
}

impl Report {
    fn send(&self, row: &Row) {
        let progress = match row.state {
            State::InProgress => Progress::Running,
            State::Finished => Progress::Finished,
            State::Failed => Progress::Failed(row.error.unwrap_or("network")),
        };
        match progress {
            Progress::Failed(reason) => log::warn!("download {} failed: {reason}", self.id),
            _ => log::info!("download {}: {progress:?}", self.id),
        }
        let event = Event::Download {
            tab: self.reporter.tab,
            id: self.id,
            name: row.name(),
            progress,
        };
        send_page_identity(&self.reporter.events, event, self.reporter.private);
    }
}

#[derive(Clone, Copy, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
enum State {
    InProgress,
    Finished,
    Failed,
}

#[derive(Serialize)]
struct Row {
    id: String,
    url: String,
    path: String,
    state: State,
    bytes: u64,
    error: Option<&'static str>,
}

impl Row {
    /// The saved name, or the address until WebKit asks for a destination.
    fn name(&self) -> String {
        match Path::new(&self.path).file_name() {
            Some(name) => name.to_string_lossy().into_owned(),
            None => self.url.clone(),
        }
    }
}

#[derive(Default)]
struct Rows {
    started: Cell<u64>,
    newest: RefCell<VecDeque<Rc<RefCell<Row>>>>,
}

impl Rows {
    fn add(&self, url: String) -> Rc<RefCell<Row>> {
        let id = self.started.get() + 1;
        self.started.set(id);
        let row = Rc::new(RefCell::new(Row {
            id: id.to_string(),
            url,
            path: String::new(),
            state: State::InProgress,
            bytes: 0,
            error: None,
        }));
        let mut newest = self.newest.borrow_mut();
        if newest.len() == MAX_ROWS {
            newest.pop_front();
        }
        newest.push_back(row.clone());
        row
    }
}

pub(super) struct Downloads {
    rows: Rc<Rows>,
    session: NetworkSession,
    started: Option<glib::SignalHandlerId>,
    listed: bool,
}

impl Downloads {
    /// Saves to `directory`; without one, each download fails. Without a
    /// `reporter`, browser-cli can list the downloads.
    pub(super) fn connect(
        view: &WebView,
        directory: Option<PathBuf>,
        reporter: Option<Reporter>,
    ) -> Option<Self> {
        let session = view.network_session()?;
        let rows = Rc::new(Rows::default());
        let tab_rows = rows.clone();
        let tab_view = view.downgrade();
        let listed = reporter.is_none();
        let started = session.connect_download_started(move |_, download| {
            let Some(source) = download.web_view() else {
                return;
            };
            if Some(&source) == tab_view.upgrade().as_ref() {
                let url = download.request().and_then(|request| request.uri());
                let row = tab_rows.add(url.as_deref().map(listed_url).unwrap_or_default());
                let report = reporter
                    .as_ref()
                    .map(|reporter| reporter.start(&source, &row.borrow()));
                track(download, row, directory.clone(), report);
            }
        });
        view.connect_decide_policy(|_, decision, _| download_undisplayable(decision));
        Some(Self {
            rows,
            session,
            started: Some(started),
            listed,
        })
    }

    /// The downloads of an ordinary tab belong to the user, not to browser-cli.
    pub(super) fn is_listed(&self) -> bool {
        self.listed
    }

    pub(super) fn to_json(&self) -> String {
        let newest = self.rows.newest.borrow();
        let rows = newest.iter().map(|row| row.borrow()).collect::<Vec<_>>();
        let rows = rows.iter().map(|row| &**row).collect::<Vec<_>>();
        serde_json::to_string(&rows).expect("download rows contain only strings and numbers")
    }
}

impl Drop for Downloads {
    fn drop(&mut self) {
        if let Some(started) = self.started.take() {
            self.session.disconnect(started);
        }
    }
}

/// WebKit drops a response that it cannot display, unless the server marks it as an attachment.
fn download_undisplayable(decision: &PolicyDecision) -> bool {
    let undisplayable = decision
        .downcast_ref::<ResponsePolicyDecision>()
        .is_some_and(|response| !response.is_mime_type_supported());
    if undisplayable {
        decision.download();
    }
    undisplayable
}

/// The signal handlers own the row, so a download can finish after its tab closed.
fn track(
    download: &Download,
    row: Rc<RefCell<Row>>,
    directory: Option<PathBuf>,
    report: Option<Report>,
) {
    let report = Rc::new(report);
    let target = row.clone();
    let named = report.clone();
    download.connect_decide_destination(move |download, suggested| {
        let reserved = directory
            .as_deref()
            .ok_or("no download directory is configured")
            .and_then(|directory| {
                reserve_file(directory, suggested).map_err(|error| {
                    log::warn!("reserve a download file: {error}");
                    "cannot create a file in the download directory"
                })
            });
        match reserved {
            Ok(path) => {
                // The only file that WebKit can replace is the empty one reserved here.
                download.set_allow_overwrite(true);
                download.set_destination(&path);
                target.borrow_mut().path = path;
                if let Some(report) = &*named {
                    report.send(&target.borrow());
                }
            }
            Err(error) => {
                target.borrow_mut().error = Some(error);
                download.cancel();
            }
        }
        true
    });
    let received = row.clone();
    download.connect_received_data(move |download, _| {
        received.borrow_mut().bytes = download.received_data_length();
    });
    let failed = row.clone();
    download.connect_failed(move |_, error| {
        let mut row = failed.borrow_mut();
        row.state = State::Failed;
        row.error.get_or_insert(failure(error));
        remove_incomplete(&row.path);
    });
    // WebKit also emits `finished` after `failed`.
    download.connect_finished(move |download| {
        let mut row = row.borrow_mut();
        if row.state == State::InProgress {
            settle(download, &mut row);
        }
        if let Some(report) = &*report {
            report.send(&row);
        }
    });
}

fn settle(download: &Download, row: &mut Row) {
    match complete_size(download, &row.path) {
        Ok(bytes) => {
            row.state = State::Finished;
            row.bytes = bytes;
        }
        Err(error) => {
            row.state = State::Failed;
            row.error = Some(error);
            remove_incomplete(&row.path);
        }
    }
}

/// WebKit reports success when the server closes the connection too early, so
/// compare the file with the announced length. That length is of no use for a
/// compressed response, because WebKit saves the decoded data.
fn complete_size(download: &Download, path: &str) -> Result<u64, &'static str> {
    let bytes = fs::metadata(path)
        .map_err(|error| {
            log::warn!("finished download has no file: {error}");
            "the file is missing"
        })?
        .len();
    let announced = download
        .response()
        .filter(|response| {
            response
                .http_headers()
                .is_none_or(|headers| headers.one("Content-Encoding").is_none())
        })
        .map_or(0, |response| response.content_length());
    if bytes < announced {
        return Err("network");
    }
    Ok(bytes)
}

/// `data:` and `blob:` URLs hold page data, so only their scheme is listed.
fn listed_url(url: &str) -> String {
    public_url(url).unwrap_or_else(|| {
        let scheme = url.split_once(':').map_or("", |(scheme, _)| scheme);
        format!("{scheme}:")
    })
}

fn failure(error: &glib::Error) -> &'static str {
    match error.kind::<DownloadError>() {
        Some(DownloadError::Destination) => "cannot write the file",
        Some(DownloadError::CancelledByUser) => "cancelled",
        _ => "network",
    }
}

fn remove_incomplete(path: &str) {
    if path.is_empty() {
        return;
    }
    for path in [path.to_owned(), format!("{path}{PARTIAL_SUFFIX}")] {
        if let Err(error) = fs::remove_file(path)
            && error.kind() != ErrorKind::NotFound
        {
            log::warn!("remove an incomplete download: {error}");
        }
    }
}

/// Creates an empty file under the first free name, so that no other download can take it.
fn reserve_file(directory: &Path, suggested: &str) -> std::io::Result<String> {
    fs::create_dir_all(directory)?;
    let name = file_name(suggested);
    let (stem, extension) = match name.rfind('.') {
        Some(dot) if dot > 0 => name.split_at(dot),
        _ => (name.as_str(), ""),
    };
    let mut number = 0;
    loop {
        let candidate = match number {
            0 => name.clone(),
            _ => format!("{stem} ({number}){extension}"),
        };
        number += 1;
        let path = directory.join(candidate).into_os_string();
        let path = path.into_string().map_err(|_| ErrorKind::InvalidFilename)?;
        if Path::new(&format!("{path}{PARTIAL_SUFFIX}")).exists() {
            continue;
        }
        match File::create_new(&path) {
            Ok(_) => return Ok(path),
            Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
            Err(error) => return Err(error),
        }
    }
}

/// The last component of the server's name, never hidden and never a path.
fn file_name(suggested: &str) -> String {
    let last = suggested.rsplit(['/', '\\']).next().unwrap_or_default();
    let clean = last.replace(char::is_control, "_");
    let name = clean.trim().trim_start_matches('.');
    if name.is_empty() {
        return "download".into();
    }
    let extension = name
        .rfind('.')
        .map(|dot| &name[dot..])
        .filter(|extension| extension.len() <= 20)
        .unwrap_or_default();
    let stem = &name[..name.len() - extension.len()];
    let end = stem.floor_char_boundary(MAX_NAME_BYTES - extension.len());
    format!("{}{extension}", &stem[..end])
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::engine::page_context_menu::tests::{fixture_view, wait_for_load};
    use serde_json::{Value, json};
    use std::{
        io::{Read as _, Write as _},
        net::{TcpListener, TcpStream},
        time::Duration,
    };

    fn empty_directory(name: &str) -> PathBuf {
        let directory = std::env::current_dir().unwrap().join("target").join(name);
        let _ = fs::remove_dir_all(&directory);
        directory
    }

    fn names(directory: &Path) -> Vec<String> {
        let mut names = fs::read_dir(directory)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect::<Vec<_>>();
        names.sort();
        names
    }

    #[test]
    fn server_names_cannot_leave_the_directory_or_hide_a_file() {
        for (suggested, name) in [
            ("report.pdf", "report.pdf"),
            ("../../late.bin", "late.bin"),
            ("..\\..\\late.bin", "late.bin"),
            (".bashrc", "bashrc"),
            ("..", "download"),
            ("", "download"),
            ("a\0b\n.txt", "a_b_.txt"),
        ] {
            assert_eq!(file_name(suggested), name, "{suggested:?}");
        }
        let long = file_name(&format!("{}.pdf", "漫".repeat(200)));
        assert!(
            long.len() <= MAX_NAME_BYTES && long.ends_with("漫.pdf"),
            "{long}"
        );
    }

    #[test]
    fn a_taken_name_gets_a_number_and_its_file_stays() {
        let directory = empty_directory("downloads-reserve");
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join("a.txt"), "kept").unwrap();
        fs::write(directory.join("a (1).txt.wkdownload"), "kept").unwrap();
        for expected in ["a (2).txt", "a (3).txt"] {
            let path = reserve_file(&directory, "a.txt").unwrap();
            assert_eq!(Path::new(&path), directory.join(expected));
        }
        assert_eq!(fs::read_to_string(directory.join("a.txt")).unwrap(), "kept");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn rows_keep_the_newest_downloads_and_never_reuse_an_id() {
        let rows = Rows::default();
        for _ in 0..MAX_ROWS + 2 {
            rows.add("https://example.test/file".into());
        }
        let newest = rows.newest.borrow();
        let ids = newest.iter().map(|row| row.borrow().id.clone());
        let expected = (3..=MAX_ROWS + 2).map(|id| id.to_string());
        assert!(ids.eq(expected));
    }

    #[test]
    fn listed_urls_omit_private_parts_and_page_data() {
        for (url, listed) in [
            (
                "https://me:pw@example.test/a?token=1#b",
                "https://example.test/a",
            ),
            ("data:text/plain,private", "data:"),
            ("blob:https://example.test/1234", "blob:"),
        ] {
            assert_eq!(listed_url(url), listed);
        }
    }

    pub(in crate::engine) fn serve() -> String {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for socket in server.incoming().map(Result::unwrap) {
                // WebKit also opens connections that it does not use yet.
                std::thread::spawn(move || answer(socket));
            }
        });
        origin
    }

    fn answer(mut socket: TcpStream) {
        let mut request = [0; 4096];
        let length = socket.read(&mut request).unwrap_or_default();
        let request = String::from_utf8_lossy(&request[..length]).into_owned();
        let path = request.split([' ', '?']).nth(1).unwrap_or_default();
        let (status, headers, length, body) = match path {
            "/attachment" => (
                "200 OK",
                "Content-Disposition: attachment; filename=\"../../late.bin\"\r\n",
                4,
                "late",
            ),
            "/archive.zip" => ("200 OK", "Content-Type: application/zip\r\n", 3, "zip"),
            "/cut.bin" => ("200 OK", "", 4000, "part"),
            "/no-content" => ("204 No Content", "", 0, ""),
            "/slow" => {
                std::thread::sleep(Duration::from_millis(600));
                ("200 OK", "Content-Type: text/plain\r\n", 4, "slow")
            }
            "/missing.bin" => ("404 Not Found", "", 4, "none"),
            _ => ("200 OK", "Content-Type: text/plain\r\n", 4, "data"),
        };
        let _ = write!(
            socket,
            "HTTP/1.1 {status}\r\n{headers}Content-Length: {length}\r\nConnection: close\r\n\r\n{body}"
        );
    }

    async fn settled_rows(downloads: &Downloads, count: usize) -> Vec<Value> {
        for _ in 0..200 {
            let rows: Vec<Value> = serde_json::from_str(&downloads.to_json()).unwrap();
            if rows.len() == count && rows.iter().all(|row| row["state"] != "in_progress") {
                return rows;
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        panic!("downloads did not settle: {}", downloads.to_json());
    }

    /// Runs inside the WebKit fixture of `shared_view`, which owns the main context.
    pub(in crate::engine) async fn check_downloads() {
        let directory = empty_directory("downloads-fixture");
        let origin = serve();
        let view = fixture_view();
        let downloads = Downloads::connect(&view, Some(directory.clone()), None).unwrap();
        wait_for_load(&view, || {
            view.load_html("<title>Downloads</title>", Some(&origin))
        })
        .await;
        let follow = |path: &str, attribute: &str| {
            let script = format!(
                "const a = document.createElement('a'); a.href = '{path}'; {attribute}
                 document.body.append(a); a.click(); return true;"
            );
            let view = view.clone();
            async move {
                view.call_async_javascript_function_future(&script, None, None, None)
                    .await
                    .unwrap();
            }
        };
        let saved = |name: &str| directory.join(name).to_str().unwrap().to_owned();
        for (index, (path, attribute, name, bytes)) in [
            (
                "/file?private=1",
                "a.download = 'report.txt';",
                "report.txt",
                4,
            ),
            (
                "/file?private=2",
                "a.download = 'report.txt';",
                "report (1).txt",
                4,
            ),
            ("/attachment", "", "late.bin", 4),
            ("/archive.zip", "", "archive.zip", 3),
        ]
        .into_iter()
        .enumerate()
        {
            follow(path, attribute).await;
            let rows = settled_rows(&downloads, index + 1).await;
            let url = path.split('?').next().unwrap();
            assert_eq!(
                rows[index],
                json!({
                    "id": (index + 1).to_string(), "url": format!("{origin}{url}"),
                    "path": saved(name), "state": "finished", "bytes": bytes, "error": null,
                })
            );
            assert_eq!(fs::metadata(saved(name)).unwrap().len(), bytes);
        }
        let complete = names(&directory);
        for (index, path) in ["/cut.bin", "/missing.bin"].into_iter().enumerate() {
            follow(path, "a.download = '';").await;
            let row = settled_rows(&downloads, index + 5).await.pop().unwrap();
            assert_eq!(
                (&row["state"], &row["error"]),
                (&json!("failed"), &json!("network")),
                "{path}"
            );
            assert_eq!(names(&directory), complete, "{path}");
        }
        fs::remove_dir_all(&directory).unwrap();

        let unconfigured = fixture_view();
        let downloads = Downloads::connect(&unconfigured, None, None).unwrap();
        wait_for_load(&unconfigured, || {
            unconfigured.load_uri(&format!("{origin}/file"))
        })
        .await;
        unconfigured.download_uri(&format!("{origin}/file"));
        let rows = settled_rows(&downloads, 1).await;
        assert_eq!(rows[0]["error"], "no download directory is configured");
        assert_eq!(rows[0]["path"], "");
    }
}
