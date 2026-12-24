//! Prints a page: the desktop portal asks for printer and paper, WebKit draws a PDF for that paper,
//! and the portal sends the PDF to the printer.

use std::{
    ffi::{CStr, c_void},
    io::{Seek as _, Write as _},
    ptr,
};

use futures::channel::{mpsc, oneshot};
use futures::{FutureExt as _, StreamExt as _};
use gio::{DBusCallFlags, DBusConnection, DBusSignalFlags, SignalSubscription, UnixFDList};
use glib::object::ObjectType as _;
use glib::translate::{FromGlibPtrFull as _, from_glib_full};
use glib::variant::{Handle, ToVariant as _};
use glib::{Variant, VariantDict, VariantTy};
use wpe_webkit::{WebView, WebViewExt as _};

const PORTAL: &str = "org.freedesktop.portal.Desktop";
const PORTAL_PATH: &str = "/org/freedesktop/portal/desktop";
const REQUEST: &str = "org.freedesktop.portal.Request";
const POINTS_PER_MM: f64 = 72.0 / 25.4;
/// Printers report the edge that they cannot reach, which is too narrow for text.
const MIN_MARGIN_MM: f64 = 10.0;

/// Paper as the reader holds it, in points.
#[derive(Debug, PartialEq)]
struct Paper {
    width: f64,
    height: f64,
    /// Top, right, bottom, left.
    margins: [f64; 4],
}

impl Paper {
    /// The portal gives size and margins of the upright paper, in mm.
    fn from_setup(setup: &VariantDict) -> Option<Self> {
        let points = |key| Some(setup.lookup::<f64>(key).ok()?? * POINTS_PER_MM);
        let margin = |key| {
            points(key)
                .unwrap_or_default()
                .max(MIN_MARGIN_MM * POINTS_PER_MM)
        };
        let (width, height) = (points("Width")?, points("Height")?);
        let [top, right, bottom, left] =
            ["MarginTop", "MarginRight", "MarginBottom", "MarginLeft"].map(margin);
        let orientation = setup.lookup::<String>("Orientation").ok()?;
        Some(
            if orientation.is_some_and(|name| name.ends_with("landscape")) {
                Self {
                    width: height,
                    height: width,
                    margins: [left, top, right, bottom],
                }
            } else {
                Self {
                    width,
                    height,
                    margins: [top, right, bottom, left],
                }
            },
        )
    }
}

/// Asks, draws and prints. Returns without an error when the user cancels.
pub(super) async fn print_page(view: WebView) -> Result<(), String> {
    let title = view.title().map(String::from).unwrap_or_default();
    let bus = gio::bus_get_future(gio::BusType::Session)
        .await
        .map_err(|error| error.to_string())?;
    let no_choices = || VariantDict::new(None);
    let ask = |options| ("", &title, no_choices(), no_choices(), options).to_variant();
    let Some(answer) = request(&bus, "PreparePrint", ask, None).await? else {
        return Ok(());
    };
    let setup = answer.lookup::<VariantDict>("page-setup").ok().flatten();
    let paper = setup
        .and_then(|setup| Paper::from_setup(&setup))
        .ok_or("the print dialog returned no paper size")?;
    let token = answer.lookup::<u32>("token").ok().flatten();

    let pdf = draw_pdf(&view, &paper).await?;
    let document = UnixFDList::from_array([spool(&pdf).map_err(|error| error.to_string())?]);
    let send = |options: VariantDict| {
        if let Some(token) = token {
            options.insert("token", token);
        }
        ("", &title, Handle(0), options).to_variant()
    };
    request(&bus, "Print", send, Some(&document)).await?;
    Ok(())
}

/// Calls a method of the print portal and waits for the user. `None` means canceled.
async fn request(
    bus: &DBusConnection,
    method: &str,
    parameters: impl FnOnce(VariantDict) -> Variant,
    files: Option<&UnixFDList>,
) -> Result<Option<VariantDict>, String> {
    let token = format!("browser_{}", glib::random_int());
    let sender = bus.unique_name().unwrap_or_default();
    let sender = sender.trim_start_matches(':').replace('.', "_");
    let path = format!("{PORTAL_PATH}/request/{sender}/{token}");
    // Before the call, because the answer can arrive before the reply.
    let (_response, mut answer) = responses(bus, &path);
    let (_owner, mut portal_stopped) = portal_stops(bus);
    let options = VariantDict::new(None);
    options.insert("handle_token", &token);
    bus.call_with_unix_fd_list_future(
        Some(PORTAL),
        PORTAL_PATH,
        "org.freedesktop.portal.Print",
        method,
        Some(&parameters(options)),
        Some(VariantTy::new("(o)").expect("valid type")),
        DBusCallFlags::NONE,
        -1,
        files,
    )
    .await
    .map_err(|error| error.to_string())?;
    let answer = futures::select! {
        answer = answer.next().fuse() => answer,
        _ = portal_stopped.next().fuse() => None,
    };
    match answer.and_then(|answer| answer.get::<(u32, VariantDict)>()) {
        Some((0, results)) => Ok(Some(results)),
        Some((1, _)) => Ok(None),
        Some(_) if method == "Print" => Err("the printer did not accept the page".into()),
        Some(_) => Err("no printer is available".into()),
        None => Err("the print dialog stopped".into()),
    }
}

/// The answers to one request, while the subscription lives.
fn responses(
    bus: &DBusConnection,
    path: &str,
) -> (SignalSubscription, mpsc::UnboundedReceiver<Variant>) {
    let (answered, answers) = mpsc::unbounded();
    let subscription = bus.subscribe_to_signal(
        Some(PORTAL),
        Some(REQUEST),
        Some("Response"),
        Some(path),
        None,
        DBusSignalFlags::NONE,
        move |signal| drop(answered.unbounded_send(signal.parameters.clone())),
    );
    (subscription, answers)
}

/// Tells when the portal leaves the bus, because its open requests get no answer then.
fn portal_stops(bus: &DBusConnection) -> (SignalSubscription, mpsc::UnboundedReceiver<()>) {
    let (stopped, stops) = mpsc::unbounded();
    let subscription = bus.subscribe_to_signal(
        Some("org.freedesktop.DBus"),
        Some("org.freedesktop.DBus"),
        Some("NameOwnerChanged"),
        None,
        Some(PORTAL),
        DBusSignalFlags::NONE,
        move |signal| {
            let owner = signal.parameters.get::<(String, String, String)>();
            if owner.is_some_and(|(_, old, _)| !old.is_empty()) {
                drop(stopped.unbounded_send(()));
            }
        },
    );
    (subscription, stops)
}

/// An unnamed file, so that no copy of the page stays on the disk.
fn spool(pdf: &[u8]) -> std::io::Result<std::fs::File> {
    let mut file = tempfile::tempfile()?;
    file.write_all(pdf)?;
    file.rewind()?;
    Ok(file)
}

type Callback = unsafe extern "C" fn(
    *mut glib::gobject_ffi::GObject,
    *mut gio::ffi::GAsyncResult,
    glib::ffi::gpointer,
);
type PrintToPdf = unsafe extern "C" fn(
    *mut c_void,
    f64,
    f64,
    f64,
    f64,
    f64,
    f64,
    *mut gio::ffi::GCancellable,
    Option<Callback>,
    glib::ffi::gpointer,
);
type PrintToPdfFinish = unsafe extern "C" fn(
    *mut c_void,
    *mut gio::ffi::GAsyncResult,
    *mut *mut glib::ffi::GError,
) -> *mut glib::ffi::GBytes;

/// Browser links to the system's WPE WebKit, which cannot print. Its own copy can
/// (`prototypes/wpe-webgpu/print.patch`).
fn engine_function(name: &CStr) -> Result<*mut c_void, String> {
    // SAFETY: `name` is a C string, and the lookup has no other requirements.
    let function = unsafe { libc::dlsym(libc::RTLD_DEFAULT, name.as_ptr()) };
    if function.is_null() {
        return Err("this WebKit build cannot print".into());
    }
    Ok(function)
}

struct Drawing {
    finish: PrintToPdfFinish,
    done: oneshot::Sender<Result<glib::Bytes, glib::Error>>,
}

async fn draw_pdf(view: &WebView, paper: &Paper) -> Result<glib::Bytes, String> {
    let start = engine_function(c"webkit_web_view_print_to_pdf")?;
    let finish = engine_function(c"webkit_web_view_print_to_pdf_finish")?;
    let (done, pdf) = oneshot::channel();
    let [top, right, bottom, left] = paper.margins;
    // SAFETY: both symbols come from `print.patch` with these signatures. `view` is alive, and
    // the callback, which runs once, takes back the boxed `Drawing`.
    unsafe {
        let start = std::mem::transmute::<*mut c_void, PrintToPdf>(start);
        let finish = std::mem::transmute::<*mut c_void, PrintToPdfFinish>(finish);
        start(
            view.as_ptr().cast(),
            paper.width,
            paper.height,
            top,
            right,
            bottom,
            left,
            ptr::null_mut(),
            Some(drawn),
            Box::into_raw(Box::new(Drawing { finish, done })).cast(),
        );
    }
    pdf.await
        .map_err(|_| "the page closed".to_owned())?
        .map_err(|error| error.to_string())
}

unsafe extern "C" fn drawn(
    view: *mut glib::gobject_ffi::GObject,
    result: *mut gio::ffi::GAsyncResult,
    drawing: glib::ffi::gpointer,
) {
    // SAFETY: `draw_pdf` boxed `drawing`; WebKit passes the view and result of that call.
    let (drawing, pdf) = unsafe {
        let drawing = Box::from_raw(drawing.cast::<Drawing>());
        let mut error = ptr::null_mut();
        let bytes = (drawing.finish)(view.cast(), result, &mut error);
        let pdf = if error.is_null() {
            Ok(glib::Bytes::from_glib_full(bytes))
        } else {
            Err(from_glib_full(error))
        };
        (drawing, pdf)
    };
    drop(drawing.done.send(pdf));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn letter(orientation: &str, margins: [f64; 4]) -> Paper {
        let setup = VariantDict::new(None);
        setup.insert("Width", 215.9);
        setup.insert("Height", 279.4);
        setup.insert("Orientation", orientation);
        let sides = ["MarginTop", "MarginRight", "MarginBottom", "MarginLeft"];
        for (side, margin) in sides.into_iter().zip(margins) {
            setup.insert(side, margin);
        }
        Paper::from_setup(&setup).unwrap()
    }

    #[test]
    fn landscape_turns_the_paper_with_its_margins() {
        let margins = [25.4, 50.8, 76.2, 101.6];
        let upright = letter("portrait", margins);
        assert_eq!(
            (upright.width.round(), upright.height.round()),
            (612., 792.)
        );
        assert_eq!(upright.margins.map(f64::round), [72., 144., 216., 288.]);
        let turned = letter("landscape", margins);
        assert_eq!((turned.width.round(), turned.height.round()), (792., 612.));
        assert_eq!(turned.margins.map(f64::round), [288., 72., 144., 216.]);
    }

    #[test]
    fn narrow_printer_margins_grow() {
        assert_eq!(
            letter("portrait", [5.; 4]).margins.map(f64::round),
            [28.; 4]
        );
    }

    #[test]
    fn a_setup_without_a_size_is_refused() {
        assert_eq!(Paper::from_setup(&VariantDict::new(None)), None);
    }
}
