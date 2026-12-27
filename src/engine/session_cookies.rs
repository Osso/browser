//! Cookies without an end date. WebKit keeps them only in memory, so this file keeps them on disk:
//! a site must have the same sign-in after a restart or a crash.

use std::cell::{Cell, RefCell};
use std::fs;
use std::io::{ErrorKind, Write as _};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use anyhow::{Context as _, Result};
use glib::translate::{FromGlib as _, IntoGlib as _};
use serde::{Deserialize, Serialize};
use wpe_webkit::{CookieManager, NetworkSession};

/// Joins the cookie changes of a page load into one write.
const SAVE_DELAY: Duration = Duration::from_millis(500);

/// A session cookie of a host that cannot exist, so no site receives it. The network process keeps
/// it only in memory: without it, that process is new and has no session cookies. This occurs at
/// each stop, because systemd stops the network process at the same time as Browser.
const MARKER_HOST: &str = "session-cookies.invalid";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
struct SavedCookie {
    /// Starts with a dot if the cookie also belongs to subdomains.
    domain: String,
    path: String,
    name: String,
    value: String,
    secure: bool,
    http_only: bool,
    /// The number of a `SoupSameSitePolicy`.
    same_site: i32,
}

impl SavedCookie {
    /// Returns nothing for a cookie with an end date, which WebKit saves.
    fn from_session_cookie(mut cookie: soup::Cookie) -> Option<Self> {
        if cookie.expires().is_some() {
            return None;
        }
        Some(Self {
            domain: cookie.domain()?.into(),
            path: cookie.path()?.into(),
            name: cookie.name()?.into(),
            value: cookie.value()?.into(),
            secure: cookie.is_secure(),
            http_only: cookie.is_http_only(),
            same_site: cookie.same_site_policy().into_glib(),
        })
    }

    fn to_cookie(&self) -> soup::Cookie {
        let mut cookie = soup::Cookie::new(&self.name, &self.value, &self.domain, &self.path, -1);
        cookie.set_secure(self.secure);
        cookie.set_http_only(self.http_only);
        // SAFETY: The function accepts each number; unknown ones become `__Unknown`.
        cookie.set_same_site_policy(unsafe { soup::SameSitePolicy::from_glib(self.same_site) });
        cookie
    }
}

/// Keeps the session cookies of one network session in a file.
pub(super) struct SessionCookies {
    /// Owns the cookie manager, which crashes if it is dropped after its session.
    network: NetworkSession,
    path: PathBuf,
    saved: RefCell<Vec<SavedCookie>>,
    is_scheduled: Cell<bool>,
}

impl SessionCookies {
    /// Restores the saved cookies, then saves each later change.
    pub async fn open(network: &NetworkSession, path: PathBuf) -> Result<Rc<Self>> {
        let saved = read(&path)?;
        let manager = cookie_manager(network)?;
        for cookie in &saved {
            let restored = manager.add_cookie_future(&cookie.to_cookie()).await;
            restored.with_context(|| format!("restore a cookie of {}", cookie.domain))?;
        }
        let marker = soup::Cookie::new("marker", "1", MARKER_HOST, "/", -1);
        manager.add_cookie_future(&marker).await?;
        let cookies = Rc::new(Self {
            network: network.clone(),
            path,
            saved: RefCell::new(saved),
            is_scheduled: Cell::new(false),
        });
        let weak = Rc::downgrade(&cookies);
        manager.connect_changed(move |_| {
            if let Some(cookies) = weak.upgrade() {
                cookies.schedule_save();
            }
        });
        Ok(cookies)
    }

    fn schedule_save(self: &Rc<Self>) {
        if self.is_scheduled.replace(true) {
            return;
        }
        let cookies = self.clone();
        glib::MainContext::ref_thread_default().spawn_local(async move {
            glib::timeout_future(SAVE_DELAY).await;
            cookies.is_scheduled.set(false);
            cookies.save().await;
        });
    }

    pub async fn save(&self) {
        if let Err(error) = self.write_changes().await {
            log::error!("save session cookies: {error:#}");
        }
    }

    async fn write_changes(&self) -> Result<()> {
        let cookies = cookie_manager(&self.network)?.all_cookies_future().await?;
        let (marker, mut cookies): (Vec<_>, Vec<_>) = cookies
            .into_iter()
            .filter_map(SavedCookie::from_session_cookie)
            .partition(|cookie| cookie.domain == MARKER_HOST);
        if marker.is_empty() {
            log::info!("the network process stopped; keep {}", self.path.display());
            return Ok(());
        }
        cookies.sort();
        if *self.saved.borrow() == cookies {
            return Ok(());
        }
        // The temporary file, and so the result, is readable only for the user.
        crate::session::write_atomic(&self.path, |file| {
            Ok(file.write_all(&serde_json::to_vec(&cookies)?)?)
        })?;
        self.saved.replace(cookies);
        Ok(())
    }
}

fn cookie_manager(network: &NetworkSession) -> Result<CookieManager> {
    network.cookie_manager().context("no cookie manager")
}

fn read(path: &Path) -> Result<Vec<SavedCookie>> {
    let text = match fs::read(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error).with_context(|| format!("read {}", path.display())),
    };
    serde_json::from_slice(&text).with_context(|| format!("decode {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_session_cookie_keeps_all_its_properties() {
        let saved = SavedCookie {
            domain: "shop.example".into(),
            path: "/basket".into(),
            name: "id".into(),
            value: "a=b; \"c\"".into(),
            secure: true,
            http_only: true,
            same_site: soup::SameSitePolicy::Strict.into_glib(),
        };
        let restored = SavedCookie::from_session_cookie(saved.to_cookie());
        assert_eq!(restored, Some(saved));
    }

    #[test]
    fn webkit_saves_a_cookie_with_an_end_date() {
        let cookie = soup::Cookie::new("id", "1", "shop.example", "/", 60);
        assert_eq!(SavedCookie::from_session_cookie(cookie), None);
    }
}
