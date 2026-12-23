//! Native file picker for page file inputs. WPE has no built-in chooser UI, so
//! an unhandled `run-file-chooser` request does nothing.
use std::ffi::OsStr;

use wpe_webkit::{WebView, WebViewExt as _};

pub(super) const ZENITY: &str = "/usr/bin/zenity";

/// Answers every page file chooser request with `picker` (a zenity-compatible program).
pub(super) fn connect_file_chooser(web_view: &WebView, picker: &'static str) {
    web_view.connect_run_file_chooser(move |_, request| {
        let request = request.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            match pick_files(picker, request.selects_multiple()).await {
                Ok(files) if !files.is_empty() => {
                    let files: Vec<&str> = files.iter().map(String::as_str).collect();
                    request.select_files(&files);
                }
                Ok(_) => request.cancel(),
                Err(error) => {
                    log::warn!("page file picker: {error}");
                    request.cancel();
                }
            }
        });
        true
    });
}

/// Runs the picker and returns the chosen paths; an empty list means cancelled.
async fn pick_files(picker: &str, multiple: bool) -> Result<Vec<String>, glib::Error> {
    let home = format!("--filename={}/", glib::home_dir().display());
    let mut args = vec![picker, "--file-selection", "--title=Choose a file", &home];
    if multiple {
        args.extend(["--multiple", "--separator=\n"]);
    }
    let argv: Vec<&OsStr> = args.iter().map(OsStr::new).collect();
    let process = gio::Subprocess::newv(&argv, gio::SubprocessFlags::STDOUT_PIPE)?;
    let (stdout, _) = process.communicate_utf8_future(None).await?;
    if !process.is_successful() {
        // zenity exits 1 when the user cancels.
        if process.exit_status() == 1 {
            return Ok(Vec::new());
        }
        return Err(glib::Error::new(
            gio::IOErrorEnum::Failed,
            &format!("{picker} exited with status {}", process.exit_status()),
        ));
    }
    Ok(selected_paths(stdout.as_deref().unwrap_or_default()))
}

fn selected_paths(stdout: &str) -> Vec<String> {
    stdout
        .lines()
        .filter(|line| !line.is_empty())
        .map(String::from)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::super::page_context_menu::tests::{fixture_view_with, wait_for_load};
    use super::*;
    use std::time::Duration;

    const PAGE: &str = r#"<!doctype html><title>ready</title>
<input type=file id=one onchange="document.title='one:'+this.files.length+':'+this.files[0].name"
  oncancel="document.title='cancel'">"#;

    async fn chosen_title(picker: &'static str) -> String {
        let view = fixture_view_with(&wpe_webkit::UserContentManager::new());
        connect_file_chooser(&view, picker);
        wait_for_load(&view, || view.load_html(PAGE, Some("http://localhost/"))).await;
        view.evaluate_javascript(
            "document.getElementById('one').click()",
            None,
            None,
            gio::Cancellable::NONE,
            |_| {},
        );
        for _ in 0..200 {
            if let Some(title) = view.title().filter(|title| title != "ready") {
                return title.to_string();
            }
            glib::timeout_future(Duration::from_millis(25)).await;
        }
        panic!("the page saw no file chooser result");
    }

    #[test]
    #[ignore = "run with scripts/wpe_test.py; requires WPE headless graphics"]
    fn page_file_input_receives_the_picked_file_and_cancel_selects_none() {
        glib::MainContext::default().block_on(async {
            let dir = tempfile::tempdir_in(concat!(env!("CARGO_MANIFEST_DIR"), "/target")).unwrap();
            let picker = dir.path().join("picker");
            let manifest = concat!(env!("CARGO_MANIFEST_DIR"), "/Cargo.toml");
            std::fs::write(&picker, format!("#!/bin/sh\necho '{manifest}'\n")).unwrap();
            std::fs::set_permissions(&picker, std::os::unix::fs::PermissionsExt::from_mode(0o755))
                .unwrap();
            let picker: &'static str = picker.to_str().unwrap().to_owned().leak();
            assert_eq!(chosen_title(picker).await, "one:1:Cargo.toml");
            assert_eq!(chosen_title("/usr/bin/false").await, "cancel");
        });
    }
}
