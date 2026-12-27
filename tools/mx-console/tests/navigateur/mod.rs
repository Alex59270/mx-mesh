//! Un Chrome ou un Edge sans fenêtre, déjà installé sur la machine.

use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

const KNOWN: [&str; 6] = [
    "C:/Program Files/Google/Chrome/Application/chrome.exe",
    "C:/Program Files (x86)/Microsoft/Edge/Application/msedge.exe",
    "/usr/bin/google-chrome",
    "/usr/bin/chromium",
    "/usr/bin/chromium-browser",
    "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
];

/// `None` seulement si `MX_SANS_NAVIGATEUR` est posé : une machine sans navigateur le dit,
/// sinon le test échoue.
fn browser() -> Option<PathBuf> {
    if std::env::var_os("MX_SANS_NAVIGATEUR").is_some() {
        return None;
    }
    let chosen = std::env::var_os("MX_NAVIGATEUR").map(PathBuf::from);
    Some(chosen.unwrap_or_else(|| {
        KNOWN
            .iter()
            .map(PathBuf::from)
            .find(|path| path.exists())
            .expect("aucun navigateur : MX_NAVIGATEUR=<chemin>, ou MX_SANS_NAVIGATEUR=1")
    }))
}

pub(crate) fn scratch() -> PathBuf {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "navigateur-{}-{}",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&dir).expect("dossier");
    dir
}

/// DOM de `url` une fois ses scripts passés ; `None` si les tests au navigateur sont écartés.
pub(crate) fn dom(url: &str, dir: &Path) -> Option<String> {
    let out = dir.join("dom.html");
    let mut child = Command::new(browser()?)
        .args([
            "--headless=new",
            "--disable-gpu",
            "--no-sandbox",
            "--no-first-run",
            "--virtual-time-budget=10000",
            "--dump-dom",
        ])
        .arg(format!("--user-data-dir={}", dir.join("profil").display()))
        .arg(url)
        .stdout(File::create(&out).expect("fichier"))
        .stderr(Stdio::null())
        .spawn()
        .expect("navigateur");
    let started = Instant::now();
    while child.try_wait().expect("état").is_none() {
        if started.elapsed() > Duration::from_secs(60) {
            let _ = child.kill();
            panic!("le navigateur n'a pas fini en 60 s : {url}");
        }
        thread::sleep(Duration::from_millis(50));
    }
    Some(fs::read_to_string(out).expect("DOM"))
}

/// Contenu texte du premier élément d'identifiant `id`, sans élément enfant.
pub(crate) fn text_of(dom: &str, id: &str) -> String {
    let (_, after) = dom
        .split_once(&format!("id=\"{id}\""))
        .unwrap_or_else(|| panic!("pas d'élément {id} : {dom}"));
    let (_, inner) = after.split_once('>').expect("balise");
    let (inner, _) = inner.split_once("</").expect("fin");
    inner
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&")
}
