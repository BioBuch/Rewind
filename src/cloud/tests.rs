use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex as StdMutex};

use serde_json::{json, Value};

use super::*;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("rewind_cloud_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[derive(Clone, Default)]
struct Asked {
    method: String,
    path: String,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Asked {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

type Reply = (u32, Vec<(&'static str, String)>, String);

fn serve(mut answer: impl FnMut(&Asked) -> Reply + Send + 'static) -> (String, Arc<StdMutex<Vec<Asked>>>) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", listener.local_addr().unwrap());
    let seen = Arc::new(StdMutex::new(Vec::new()));
    let log = seen.clone();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { return };
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            if reader.read_line(&mut line).is_err() || line.is_empty() {
                continue;
            }
            let mut words = line.split_whitespace().map(str::to_owned);
            let mut asked = Asked {
                method: words.next().unwrap(),
                path: words.next().unwrap(),
                ..Default::default()
            };
            loop {
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                let Some((name, value)) = line.trim().split_once(':') else { break };
                asked.headers.insert(name.to_ascii_lowercase(), value.trim().to_owned());
            }
            let length = asked.headers.get("content-length").map_or(0, |v| v.parse().unwrap());
            asked.body = vec![0; length];
            if reader.read_exact(&mut asked.body).is_err() {
                continue;
            }
            let (status, headers, body) = answer(&asked);
            log.lock().unwrap().push(asked);
            if status == 0 {
                continue;
            }
            let mut text = format!("HTTP/1.1 {status} X\r\nConnection: close\r\n");
            if !headers.iter().any(|h| h.0 == "Content-Length") {
                text.push_str(&format!("Content-Length: {}\r\n", body.len()));
            }
            for (name, value) in headers {
                text.push_str(&format!("{name}: {value}\r\n"));
            }
            let _ = stream.write_all(format!("{text}\r\n{body}").as_bytes());
        }
    });
    (address, seen)
}

fn ok(body: Value) -> Reply {
    (200, vec![], body.to_string())
}

fn app(token_url: String) -> oauth::App {
    oauth::App {
        name: "Test",
        client_id: "client".to_owned(),
        client_secret: "shh".to_owned(),
        authorize_url: "https://example.com/auth".to_owned(),
        token_url,
        scope: "one two",
        extra: &[("access_type", "offline")],
    }
}

fn clip_file(dir: &Path, len: usize) -> (PathBuf, Vec<u8>) {
    let data: Vec<u8> = (0..len).map(|i| (i * 31 % 251) as u8).collect();
    let path = dir.join("Ελληνικά clip.mp4");
    std::fs::write(&path, &data).unwrap();
    (path, data)
}

const ON: Progress = &|_| true;

#[test]
fn the_sign_in_is_saved_encrypted_and_a_damaged_file_only_signs_out() {
    let dir = Folder::new("vault");
    assert!(Vault::load(&dir.0) == Vault::default());
    let vault = Vault {
        gdrive_refresh_token: "google-token".to_owned(),
        gdrive_client_secret: "google-secret".to_owned(),
    };
    vault.save(&dir.0).unwrap();
    assert!(Vault::load(&dir.0) == vault);
    let path = dir.0.join(VAULT_FILE);
    let mut sealed = std::fs::read(&path).unwrap();
    for secret in ["google", "secret", "token"] {
        assert!(!sealed.windows(secret.len()).any(|w| w == secret.as_bytes()), "{secret}");
    }
    let middle = sealed.len() / 2;
    sealed[middle] ^= 0xFF;
    for broken in [&sealed[..], b"", b"{}"] {
        std::fs::write(&path, broken).unwrap();
        assert!(Vault::load(&dir.0) == Vault::default());
    }
    assert!(clean_secret("  abc/+= \n").as_deref() == Ok("abc/+="));
    assert!(clean_secret("two words").is_err() && clean_secret("a\r\nHost: x").is_err());
}

#[test]
fn the_sign_in_proof_matches_the_published_example() {
    assert_eq!(
        oauth::challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_ne!(random_bytes::<16>(), random_bytes::<16>());
}

#[test]
fn only_safe_addresses_are_used() {
    for bad in ["http://example.com/x", "ftp://a.b/c", "https://", "https://a b/c", "https://user@host/", "https://h:99999/", "nothing"] {
        assert!(http::target(bad).is_err(), "{bad}");
    }
    let to = http::target("https://WWW.Example.com:8443/a?b=c").unwrap();
    assert!(to.secure && to.host == "WWW.Example.com" && to.port == 8443);
    assert!(http::send("GET", "http://127.0.0.1:1/", &[("A", "x\r\nB: y".to_owned())], http::Body::Bytes(&[])).is_err());
}

#[test]
fn only_the_answer_to_our_own_sign_in_is_accepted() {
    let read = |line: &str| oauth::read_callback(line, "st-1");
    assert_eq!(read("GET /?state=st-1&code=4%2F0Ab_c HTTP/1.1\r\n"), Some(Ok("4/0Ab_c".to_owned())));
    assert!(matches!(read("GET /?state=st-1&error=access_denied HTTP/1.1"), Some(Err(_))));
    for other in ["GET /?state=other&code=x HTTP/1.1", "GET /?code=x HTTP/1.1", "GET /favicon.ico HTTP/1.1", "POST /?state=st-1&code=x HTTP/1.1", "", "GET /?state=st-1%"] {
        assert_eq!(read(other), None, "{other}");
    }
}

#[test]
fn signing_in_uses_the_proof_and_keeps_the_long_lived_token() {
    let (url, seen) = serve(|_| ok(json!({ "access_token": "a", "refresh_token": "long", "expires_in": 3600 })));
    let opened = Arc::new(StdMutex::new(String::new()));
    let page = opened.clone();
    let open = move |url: &str| {
        *page.lock().unwrap() = url.to_owned();
        let field = |name: &str| {
            let at = url.split_once(&format!("{name}=")).unwrap().1;
            at.split('&').next().unwrap().to_owned()
        };
        let host = field("redirect_uri").replace("%3A", ":").replace("%2F", "/");
        let host = host.trim_start_matches("http://").trim_end_matches('/').to_owned();
        let state = field("state");
        std::thread::spawn(move || {
            for query in ["state=wrong&code=stolen".to_owned(), format!("state={state}&code=good")] {
                let mut stream = TcpStream::connect(&host).unwrap();
                write!(stream, "GET /?{query} HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
                let mut page = String::new();
                let _ = stream.read_to_string(&mut page);
            }
        });
        Ok(())
    };
    assert_eq!(oauth::sign_in(&app(url), &|| true, &open).as_deref(), Ok("long"));
    let seen = seen.lock().unwrap();
    let sent = String::from_utf8(seen[0].body.clone()).unwrap();
    let verifier = sent.split_once("code_verifier=").unwrap().1.split('&').next().unwrap();
    assert!((43..=128).contains(&verifier.len()));
    let opened = opened.lock().unwrap();
    assert!(opened.contains(&format!("code_challenge={}&code_challenge_method=S256", oauth::challenge_of(verifier))));
    assert!(sent.contains("code=good&") && sent.contains("client_secret=shh") && !opened.contains("shh"), "{sent}");
    assert!(oauth::sign_in(&app(String::new()), &|| false, &|_| Ok(())).is_err());
}

#[test]
fn a_clip_goes_to_google_drive_even_when_the_connection_drops() {
    let dir = Folder::new("drive");
    let (path, data) = clip_file(&dir.0, http::CHUNK as usize * 2 + 77);
    let total = data.len();
    let (mut stored, mut dropped) = (Vec::<u8>::new(), false);
    let (url, seen) = serve(move |r| {
        if r.path == "/token" {
            return ok(json!({ "access_token": "fresh", "expires_in": 3600 }));
        }
        if r.path.starts_with("/upload/") {
            let session = format!("http://{}/session?id=1", r.headers["host"]);
            return (200, vec![("Location", session)], String::new());
        }
        if r.path.starts_with("/session") {
            let range = r.headers["content-range"].clone();
            if !range.starts_with("bytes */") {
                assert!(range.starts_with(&format!("bytes {}-", stored.len())), "{range}");
                if stored.len() == http::CHUNK as usize && !dropped {
                    dropped = true;
                    stored.extend(&r.body[..256 * 1024]);
                    return (0, vec![], String::new());
                }
                stored.extend(&r.body);
            }
            if stored.len() == total {
                return ok(json!({ "id": "file_1" }));
            }
            return (308, vec![("Range", format!("bytes=0-{}", stored.len() - 1))], String::new());
        }
        match (r.method.as_str(), r.path.as_str()) {
            ("POST", "/drive/v3/files/file_1/permissions") => ok(json!({ "id": "anyoneWithLink" })),
            ("GET", "/drive/v3/files/file_1?fields=size,trashed") => ok(json!({ "size": total.to_string() })),
            ("DELETE", "/drive/v3/files/file_1") => (204, vec![], String::new()),
            _ => (404, vec![], json!({ "error": { "errors": [{ "reason": "notFound" }] } }).to_string()),
        }
    });
    let mut drive = gdrive::GoogleDrive::new(app(format!("{url}/token")), "long");
    drive.api = url;
    let sent = drive.upload(&path, "Ace ✓.mp4", ON).unwrap();
    assert_eq!(sent.share_url, "https://drive.google.com/file/d/file_1/view");
    assert_eq!((sent.remote_id.as_str(), sent.size_bytes), ("file_1", total as u64));
    {
        let seen = seen.lock().unwrap();
        let start = seen.iter().find(|r| r.path.starts_with("/upload/")).unwrap();
        assert_eq!(start.json(), json!({ "name": "Ace ✓.mp4", "mimeType": "video/mp4" }));
        assert_eq!(start.headers["authorization"], "Bearer fresh");
        let shared = seen.iter().find(|r| r.path.ends_with("permissions")).unwrap();
        assert_eq!(shared.json(), json!({ "role": "reader", "type": "anyone" }));
        assert_eq!(seen.iter().filter(|r| r.path == "/token").count(), 1);
    }
    assert_eq!(drive.verify("file_1", total as u64), Ok(true));
    assert_eq!(drive.verify("file_1", 5), Ok(false));
    assert_eq!(drive.verify("gone", 5), Ok(false));
    assert_eq!((drive.delete("file_1"), drive.delete("gone")), (Ok(()), Err(gdrive::NOT_IN_ACCOUNT.to_owned())));
    assert!(!gdrive::matches_size(&json!({ "size": "5", "trashed": true }), 5));
    assert_eq!(drive.upload(&path, "x.mp4", &|_| false), Err(PAUSED.to_owned()));
}

#[test]
fn a_google_client_id_is_only_used_with_its_own_secret() {
    let builtin = ("built-in-id", " built-in-secret\n");
    assert_eq!(gdrive::keys((" ", "saved-secret"), builtin), ("built-in-id", "built-in-secret"));
    assert_eq!(gdrive::keys(("", ""), builtin), ("built-in-id", "built-in-secret"));
    assert_eq!(gdrive::keys((" own-id ", "saved-secret"), builtin), ("own-id", "saved-secret"));
    assert_eq!(gdrive::keys(("own-id", ""), builtin), ("own-id", ""));
}

#[test]
fn nothing_is_connected_before_signing_in() {
    let off = CloudConfig::default();
    assert!(!is_connected(&off) && provider(&off).is_err() && connect(&off, &|| true).is_err());
    let empty = Vault::default();
    let cfg = CloudConfig { enabled: true, ..Default::default() };
    assert!(!empty.connected(&cfg) && empty.provider(&cfg).is_err());
}

#[derive(Default)]
struct Mock {
    files: RefCell<BTreeMap<String, u64>>,
    during_upload: RefCell<Option<Box<dyn Fn()>>>,
    during_verify: RefCell<Option<Box<dyn Fn()>>>,
    during_delete: RefCell<Option<Box<dyn Fn(&str)>>>,
    offline: Cell<bool>,
    short: Cell<bool>,
    refuses: Cell<bool>,
}

impl CloudProvider for Mock {
    fn kind(&self) -> CloudProviderKind {
        CloudProviderKind::GoogleDrive
    }

    fn upload(&self, path: &Path, name: &str, progress: Progress) -> Result<CloudUploadResult, String> {
        if !progress(0) {
            return Err(PAUSED.to_owned());
        }
        let size_bytes = std::fs::metadata(path).unwrap().len();
        if let Some(act) = &*self.during_upload.borrow() {
            act();
        }
        let kept = size_bytes - u64::from(self.short.get());
        self.files.borrow_mut().insert(name.to_owned(), kept);
        Ok(CloudUploadResult { remote_id: name.to_owned(), share_url: format!("https://x/{name}"), size_bytes })
    }

    fn verify(&self, remote_id: &str, expected: u64) -> Result<bool, String> {
        if let Some(act) = &*self.during_verify.borrow() {
            act();
        }
        if self.offline.get() {
            return Err("offline".to_owned());
        }
        Ok(self.files.borrow().get(remote_id) == Some(&expected))
    }

    fn delete(&self, remote_id: &str) -> Result<(), String> {
        if let Some(act) = &*self.during_delete.borrow() {
            act(remote_id);
        }
        if self.refuses.get() {
            return Err("offline".to_owned());
        }
        self.files.borrow_mut().remove(remote_id).map(|_| ()).ok_or(gdrive::NOT_IN_ACCOUNT.to_owned())
    }
}

struct Bench {
    dir: Folder,
    library: ClipLibrary,
    cloud: Mock,
}

impl Bench {
    fn new(name: &str) -> Self {
        let dir = Folder::new(name);
        let library = ClipLibrary::open(&dir.0.join("clips.db")).unwrap();
        Self { dir, library, cloud: Mock::default() }
    }

    fn add(&self, title: &str) -> i64 {
        let path = self.dir.0.join(format!("{title}.mp4"));
        std::fs::write(&path, title.repeat(10)).unwrap();
        self.library.register_clip(&path, &self.dir.0, title, "Game", 2.0, 640, 360, 30, "H264", 100).unwrap().id
    }

    fn upload(&self, id: i64) -> Result<String, String> {
        upload_clip(&self.library, &self.cloud, id, ON)
    }

    fn clip(&self, id: i64) -> ClipRecord {
        self.library.get_by_id(id).unwrap().unwrap()
    }

    fn clean(&self, local: Option<u32>, cloud: Option<u32>, days_later: i64) -> Result<usize, String> {
        let cfg = CloudConfig {
            enabled: true,
            local_delete_after_days: local,
            cloud_delete_after_days: cloud,
            ..Default::default()
        };
        let now = unix_now_secs() + days_later * DAY_SECS;
        let remove = |path: &Path| std::fs::remove_file(path).map_err(|e| e.to_string());
        clean_up(&self.library, &self.cloud, &cfg, None, now, &|| true, &remove)
    }
}

#[test]
fn an_upload_is_only_remembered_when_it_is_complete() {
    let b = Bench::new("upload");
    let id = b.add("ace");
    b.cloud.short.set(true);
    assert!(b.upload(id).is_err());
    assert!(b.clip(id).cloud_remote_id.is_none() && b.cloud.files.borrow().is_empty());
    b.cloud.short.set(false);

    let path = PathBuf::from(b.clip(id).file_path);
    *b.cloud.during_upload.borrow_mut() = Some(Box::new(move || std::fs::write(&path, "edited").unwrap()));
    assert!(b.upload(id).is_err());
    assert!(b.clip(id).cloud_remote_id.is_none() && b.cloud.files.borrow().is_empty());
    *b.cloud.during_upload.borrow_mut() = None;

    assert_eq!(b.upload(id).as_deref(), Ok("https://x/ace.mp4"));
    let clip = b.clip(id);
    assert_eq!(clip.cloud_provider.as_deref(), Some("gdrive"));
    assert_eq!(clip.cloud_url.as_deref(), Some("https://x/ace.mp4"));
    assert!(clip.cloud_uploaded_unix.is_some() && !clip.cloud_local_deleted);
    assert_eq!(b.upload(id).as_deref(), Ok("https://x/ace.mp4"));
    let paused = b.add("two");
    assert_eq!(upload_clip(&b.library, &b.cloud, paused, &|_| false), Err(PAUSED.to_owned()));
    assert!(b.upload(999).is_err());
}

#[test]
fn a_local_clip_is_only_removed_when_its_cloud_copy_is_proven() {
    let b = Bench::new("local");
    let [gone, favorite, not_uploaded, damaged, edited, late] =
        ["gone", "favorite", "not_uploaded", "damaged", "edited", "late"].map(|t| b.add(t));
    for id in [gone, favorite, damaged, edited, late] {
        b.upload(id).unwrap();
    }
    b.library.toggle_favorite(favorite).unwrap();
    b.cloud.files.borrow_mut().insert("damaged.mp4".to_owned(), 1);
    let edit = PathBuf::from(b.clip(edited).file_path);
    let future = SystemTime::now() + std::time::Duration::from_secs(3600);
    std::fs::File::options().write(true).open(&edit).unwrap().set_modified(future).unwrap();
    let here = |id: i64| Path::new(&b.clip(id).file_path).exists();

    assert_eq!(b.clean(None, None, 400), Ok(0));
    assert_eq!(b.clean(Some(7), None, 6), Ok(0));
    b.cloud.offline.set(true);
    assert!(b.clean(Some(7), None, 8).is_err());
    b.cloud.offline.set(false);
    assert!([gone, favorite, not_uploaded, damaged, edited, late].into_iter().all(here));

    let db = b.dir.0.join("clips.db");
    *b.cloud.during_verify.borrow_mut() = Some(Box::new(move || {
        let other = ClipLibrary::open(&db).unwrap();
        if !other.get_by_id(late).unwrap().unwrap().favorite {
            other.toggle_favorite(late).unwrap();
        }
    }));
    assert_eq!(b.clean(Some(7), None, 8), Ok(2));
    assert!(!here(gone) && b.clip(gone).cloud_local_deleted);
    assert!([favorite, not_uploaded, damaged, edited].into_iter().all(here));
    assert!(here(late), "a clip that became a favorite at the last moment was removed");
    assert!(b.clip(damaged).cloud_remote_id.is_none() && b.clip(gone).cloud_url.is_some());

    let stuck = b.add("stuck");
    b.upload(stuck).unwrap();
    let cfg = CloudConfig { enabled: true, local_delete_after_days: Some(0), ..Default::default() };
    let locked = |_: &Path| Err("locked".to_owned());
    let now = unix_now_secs();
    clean_up(&b.library, &b.cloud, &cfg, None, now, &|| true, &locked).unwrap();
    assert!(!b.clip(stuck).cloud_local_deleted && here(stuck));
    let calls = Cell::new(0);
    let count = |_: &Path| {
        calls.set(calls.get() + 1);
        Err(String::new())
    };
    clean_up(&b.library, &b.cloud, &cfg, Some(&b.dir.0), now, &|| true, &count).unwrap();
    let off = CloudConfig { enabled: false, ..cfg.clone() };
    clean_up(&b.library, &b.cloud, &off, None, now, &|| true, &count).unwrap();
    clean_up(&b.library, &b.cloud, &cfg, None, now, &|| false, &count).unwrap();
    assert_eq!(calls.get(), 0, "exports, a switched off cloud and a running game must stop the clean-up");
}

#[test]
fn old_cloud_copies_expire_but_never_a_favorite_or_the_last_copy() {
    let b = Bench::new("expiry");
    let [old, favorite, cloud_only] = ["old", "favorite", "cloud_only"].map(|t| b.add(t));
    for id in [old, favorite, cloud_only] {
        b.upload(id).unwrap();
    }
    b.library.toggle_favorite(favorite).unwrap();
    let only = b.clip(cloud_only);
    assert!(b.library.begin_local_delete(&only).unwrap());
    std::fs::remove_file(&only.file_path).unwrap();

    assert_eq!(b.clean(None, Some(30), 29), Ok(0));
    assert_eq!(b.clean(Some(7), Some(30), 31), Ok(1));
    let left: Vec<String> = b.cloud.files.borrow().keys().cloned().collect();
    assert_eq!(left, ["cloud_only.mp4", "favorite.mp4"]);
    let clip = b.clip(old);
    assert!(Path::new(&clip.file_path).exists() && clip.cloud_url.is_none() && clip.cloud_remote_id.is_none());
    let cfg = CloudConfig { enabled: true, auto_upload: true, ..Default::default() };
    assert_eq!(next_auto_upload(&[clip], &cfg, unix_now_secs(), |_| false), None, "an expired clip is uploaded again");
}

#[test]
fn a_cloud_copy_is_only_removed_while_the_clip_on_the_pc_is_held() {
    let b = Bench::new("race");
    let ids = ["one", "two", "three"].map(|t| b.add(t));
    for id in ids {
        b.upload(id).unwrap();
    }
    let db = b.dir.0.join("clips.db");
    let calls = Arc::new(StdMutex::new(0));
    let count = calls.clone();
    *b.cloud.during_delete.borrow_mut() = Some(Box::new(move |remote| {
        *count.lock().unwrap() += 1;
        let other = ClipLibrary::open(&db).unwrap();
        let clips = other.list_active_clips().unwrap();
        let (now, later): (Vec<_>, Vec<_>) =
            clips.into_iter().partition(|c| c.cloud_remote_id.as_deref() == Some(remote));
        assert!(other.reserve(now[0].id).is_none(), "the storage limit could delete the last copy");
        other.toggle_favorite(later[0].id).unwrap();
        other.soft_delete_clip(later[1].id, 1).unwrap();
    }));
    let held = b.library.reserve(ids[0]).unwrap();
    let others = ids[1..].iter().map(|id| b.library.reserve(*id).unwrap()).collect::<Vec<_>>();
    assert_eq!(b.clean(None, Some(30), 31), Ok(0), "a clip that is being deleted from the PC lost its cloud copy");
    drop((held, others));
    assert_eq!(b.clean(None, Some(30), 31), Ok(1));
    assert_eq!(*calls.lock().unwrap(), 1, "a clip that changed in the meantime lost its cloud copy");
    assert_eq!(b.cloud.files.borrow().len(), 2);
    assert!(ids.iter().all(|id| b.library.reserve(*id).is_some()));
}

#[test]
fn removing_a_cloud_copy_never_loses_the_last_copy_by_accident() {
    let b = Bench::new("remove");
    let [kept, cloud_only, lost, other, plain] =
        ["kept", "cloud_only", "lost", "other", "plain"].map(|t| b.add(t));
    for id in [kept, cloud_only, lost, other] {
        b.upload(id).unwrap();
    }
    let remove = |id: i64, last: bool| remove_copy(&b.library, &b.cloud, id, last);
    let stored = |title: &str| b.cloud.files.borrow().contains_key(&format!("{title}.mp4"));

    b.cloud.refuses.set(true);
    assert!(remove(kept, false).is_err() && b.clip(kept).cloud_url.is_some());
    b.cloud.refuses.set(false);
    let held = b.library.reserve(kept).unwrap();
    assert!(remove(kept, false).is_err() && stored("kept"));
    drop(held);
    assert_eq!(remove(kept, false), Ok(()));
    let clip = b.clip(kept);
    assert!(!stored("kept") && Path::new(&clip.file_path).exists());
    assert!(clip.cloud_url.is_none() && clip.cloud_remote_id.is_none());
    let cfg = CloudConfig { enabled: true, auto_upload: true, ..Default::default() };
    assert_eq!(next_auto_upload(&[clip], &cfg, unix_now_secs() + 60, |_| false), None, "a removed clip is uploaded again");
    assert!(remove(kept, false).is_err() && remove(plain, true).is_err() && remove(999, true).is_err());

    let only = b.clip(cloud_only);
    assert!(b.library.begin_local_delete(&only).unwrap());
    for clip in [only, b.clip(lost)] {
        std::fs::remove_file(&clip.file_path).unwrap();
        assert!(remove(clip.id, false).is_err());
    }
    assert!(stored("cloud_only") && stored("lost"), "the last copy was removed without asking");
    assert_eq!((remove(cloud_only, true), remove(lost, true)), (Ok(()), Ok(())));
    assert!(!stored("cloud_only") && !stored("lost"));
    assert!(b.library.get_by_id(cloud_only).unwrap().is_none());

    b.library.set_cloud_copy(other, "dropbox", "other.mp4", "https://x", 1).unwrap();
    assert!(remove(other, true).is_err() && stored("other"), "a copy on another service was touched");
}

#[test]
fn a_copy_in_another_google_account_keeps_its_link() {
    let b = Bench::new("account");
    let [first, second] = ["first", "second"].map(|t| b.add(t));
    b.upload(first).unwrap();
    b.cloud.files.borrow_mut().clear();
    b.upload(second).unwrap();
    assert_eq!(remove_copy(&b.library, &b.cloud, first, true), Err(gdrive::NOT_IN_ACCOUNT.to_owned()));
    assert_eq!(b.clean(None, Some(1), 3), Ok(1));
    assert!(b.clip(first).cloud_url.is_some() && b.clip(second).cloud_url.is_none());
}

#[test]
fn only_new_clips_are_uploaded_on_their_own() {
    let clip = |id: i64, created_at_unix: i64| ClipRecord { id, created_at_unix, ..Default::default() };
    let clips = [clip(4, 990), clip(3, 700), clip(2, 600), clip(1, 100)];
    let cfg = CloudConfig { enabled: true, auto_upload: true, auto_upload_since_unix: 500, ..Default::default() };
    let next = |cfg: &CloudConfig, skip: &[i64]| next_auto_upload(&clips, cfg, 1000, |id| skip.contains(&id));
    assert_eq!(next(&cfg, &[]), Some(2));
    assert_eq!(next(&cfg, &[2]), Some(3));
    assert_eq!(next(&cfg, &[2, 3]), None);
    assert_eq!(next(&CloudConfig { enabled: false, ..cfg.clone() }, &[]), None);
    assert_eq!(next(&CloudConfig { auto_upload: false, ..cfg }, &[]), None);
}
