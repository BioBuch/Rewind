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
        redirect_host: "127.0.0.1",
        redirect_port: 0,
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
        dropbox_refresh_token: "dropbox-token".to_owned(),
        s3_secret_access_key: "s3-secret".to_owned(),
    };
    vault.save(&dir.0).unwrap();
    assert!(Vault::load(&dir.0) == vault);
    let path = dir.0.join(VAULT_FILE);
    let mut sealed = std::fs::read(&path).unwrap();
    for secret in ["google", "dropbox", "s3-secret", "token"] {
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
fn hashes_and_the_sign_in_proof_match_the_published_examples() {
    assert_eq!(hex(&sha256(b"abc")), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    assert_eq!(
        hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );
    assert_eq!(
        oauth::challenge_of("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
        "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
    );
    assert_ne!(random_bytes::<16>(), random_bytes::<16>());
}

#[test]
fn storage_requests_are_signed_like_the_amazon_examples() {
    let keys = s3::Keys {
        id: "AKIAIOSFODNN7EXAMPLE".to_owned(),
        secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY".to_owned(),
        region: "us-east-1".to_owned(),
    };
    let time = s3::amz_time(1_369_353_600);
    let empty = hex(&sha256(b""));
    let sign = |path: &str, query: &str, extra: Option<(&'static str, String)>| {
        let mut headers = vec![
            ("x-amz-date", time.clone()),
            ("Host", "examplebucket.s3.amazonaws.com".to_owned()),
            ("x-amz-content-sha256", empty.clone()),
        ];
        headers.extend(extra);
        s3::authorization(&keys, "GET", path, query, &headers, &empty, &time)
    };
    let object = sign("/test.txt", "", Some(("Range", "bytes=0-9".to_owned())));
    assert_eq!(
        object,
        "AWS4-HMAC-SHA256 Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,\
         SignedHeaders=host;range;x-amz-content-sha256;x-amz-date,\
         Signature=f0e8bdb87c964420e857bd35b5d6ed310bd44f0170aba48dd91039c6036bdb41"
    );
    let lifecycle = sign("/", "lifecycle=", None);
    assert!(lifecycle.ends_with("fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543"), "{lifecycle}");
    for (unix, text) in [
        (0, "19700101T000000Z"),
        (951_782_400, "20000229T000000Z"),
        (1_709_251_199, "20240229T235959Z"),
        (1_798_761_599, "20261231T235959Z"),
    ] {
        assert_eq!(s3::amz_time(unix), text);
    }
}

#[test]
fn only_safe_addresses_are_used() {
    for bad in ["http://example.com/x", "ftp://a.b/c", "https://", "https://a b/c", "https://user@host/", "https://h:99999/", "nothing"] {
        assert!(http::target(bad).is_err(), "{bad}");
    }
    let to = http::target("https://Account.r2.cloudflarestorage.com:8443/a?b=c").unwrap();
    assert!(to.secure && to.authority == "account.r2.cloudflarestorage.com:8443");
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
    assert_eq!((drive.delete("file_1"), drive.delete("gone")), (Ok(()), Ok(())));
    assert!(!gdrive::matches_size(&json!({ "size": "5", "trashed": true }), 5));
    assert_eq!(drive.upload(&path, "x.mp4", &|_| false), Err(PAUSED.to_owned()));
}

#[test]
fn a_clip_goes_to_dropbox_and_gets_a_link() {
    let dir = Folder::new("dropbox");
    let (path, data) = clip_file(&dir.0, http::CHUNK as usize + 99);
    let total = data.len();
    let (mut stored, mut lost) = (Vec::<u8>::new(), false);
    let (url, seen) = serve(move |r| {
        let arg = || serde_json::from_str::<Value>(&r.headers["dropbox-api-arg"]).unwrap();
        match r.path.as_str() {
            "/token" => ok(json!({ "access_token": "fresh", "expires_in": 14400 })),
            "/2/files/upload_session/start" => ok(json!({ "session_id": "s1" })),
            "/2/files/upload_session/append_v2" => {
                if arg()["cursor"]["offset"] != stored.len() {
                    let error = json!({ ".tag": "incorrect_offset", "correct_offset": stored.len() });
                    return (409, vec![], json!({ "error_summary": "incorrect_offset/", "error": error }).to_string());
                }
                stored.extend(&r.body);
                assert_eq!(arg()["close"], stored.len() == total);
                if !lost {
                    lost = true;
                    return (503, vec![], String::new());
                }
                ok(Value::Null)
            }
            "/2/files/upload_session/finish" => {
                assert_eq!(arg()["cursor"]["offset"], total);
                assert_eq!(arg()["commit"]["path"], "/Ace ✓😀.mp4");
                ok(json!({ "id": "id:abc", "size": stored.len() }))
            }
            "/2/sharing/create_shared_link_with_settings" => ok(json!({ "url": "https://www.dropbox.com/scl/fi/x?dl=0" })),
            "/2/files/get_metadata" if r.json()["path"] == "id:abc" => ok(json!({ "size": total })),
            _ => {
                let at = if r.path.ends_with("delete_v2") { "path_lookup" } else { "path" };
                let error = json!({ ".tag": at, at: { ".tag": "not_found" } });
                (409, vec![], json!({ "error": error }).to_string())
            }
        }
    });
    let mut dropbox = dropbox::Dropbox::new(app(format!("{url}/token")), "long");
    (dropbox.api, dropbox.content) = (url.clone(), url);
    let sent = dropbox.upload(&path, "Ace ✓😀.mp4", ON).unwrap();
    let wanted = CloudUploadResult {
        remote_id: "id:abc".to_owned(),
        share_url: "https://www.dropbox.com/scl/fi/x?dl=0".to_owned(),
        size_bytes: total as u64,
    };
    assert_eq!(sent, wanted);
    let finish = seen.lock().unwrap().iter().find(|r| r.path.ends_with("finish")).unwrap().clone();
    assert!(finish.headers["dropbox-api-arg"].contains(r"\u2713\ud83d\ude00"));
    assert_eq!(dropbox.verify("id:abc", total as u64), Ok(true));
    assert_eq!((dropbox.verify("id:abc", 1), dropbox.verify("id:gone", 1)), (Ok(false), Ok(false)));
    assert_eq!(dropbox.delete("id:gone"), Ok(()));
}

fn storage_cfg(endpoint: &str) -> CloudConfig {
    CloudConfig {
        enabled: true,
        provider: CloudProviderKind::S3,
        s3_endpoint: endpoint.to_owned(),
        s3_bucket: "clips".to_owned(),
        s3_public_url: "pub-1.r2.dev/".to_owned(),
        s3_access_key_id: "KEYID".to_owned(),
        ..Default::default()
    }
}

#[test]
fn clips_of_every_size_go_to_s3_storage_with_valid_signatures() {
    let dir = Folder::new("s3");
    let (mut objects, mut parts) = (BTreeMap::<String, Vec<u8>>::new(), BTreeMap::<u32, Vec<u8>>::new());
    let (url, seen) = serve(move |r| {
        let keys = s3::Keys { id: "KEYID".to_owned(), secret: "topsecret".to_owned(), region: "auto".to_owned() };
        let proof = &r.headers["authorization"];
        let names = proof.split_once("SignedHeaders=").unwrap().1.split(',').next().unwrap();
        let headers: Vec<(&str, String)> = names.split(';').map(|n| (n, r.headers[n].clone())).collect();
        let (path, query) = r.path.split_once('?').unwrap_or((&r.path, ""));
        let time = &r.headers["x-amz-date"];
        assert_eq!(*proof, s3::authorization(&keys, &r.method, path, query, &headers, "UNSIGNED-PAYLOAD", time));
        let empty = || (200, vec![], String::new());
        match (r.method.as_str(), query) {
            ("POST", "uploads=") => (200, vec![], "<R><UploadId>up/1+=</UploadId></R>".to_owned()),
            ("PUT", "") => {
                objects.insert(path.to_owned(), r.body.clone());
                empty()
            }
            ("PUT", _) => {
                let number = query.strip_prefix("partNumber=").unwrap().split_once("&uploadId=up%2F1%2B%3D").unwrap();
                let number = number.0.parse().unwrap();
                parts.insert(number, r.body.clone());
                (200, vec![("ETag", format!("\"e{number}\""))], String::new())
            }
            ("POST", _) => {
                let list = String::from_utf8(r.body.clone()).unwrap();
                assert_eq!(list.matches("<Part>").count(), parts.len());
                assert!(list.contains("<PartNumber>2</PartNumber><ETag>\"e2\"</ETag>"));
                objects.insert(path.to_owned(), std::mem::take(&mut parts).into_values().flatten().collect());
                empty()
            }
            ("HEAD", _) => match objects.get(path) {
                Some(data) => (200, vec![("Content-Length", data.len().to_string())], String::new()),
                None => (404, vec![], String::new()),
            },
            ("DELETE", _) => {
                objects.remove(path);
                (204, vec![], String::new())
            }
            _ => (400, vec![], "<Error><Code>Odd</Code></Error>".to_owned()),
        }
    });
    let storage = s3::S3::new(&storage_cfg(&url), "topsecret").unwrap();
    storage.check().unwrap();
    for len in [1, http::CHUNK as usize, http::CHUNK as usize * 2 + 5] {
        let (path, _) = clip_file(&dir.0, len);
        let sent = storage.upload(&path, "Ace ✓ (1).mp4", ON).unwrap();
        assert!(sent.remote_id.starts_with("rewind/") && sent.remote_id.ends_with("/Ace ✓ (1).mp4"));
        let folder = sent.remote_id.split('/').nth(1).unwrap();
        assert_eq!(sent.share_url, format!("https://pub-1.r2.dev/rewind/{folder}/Ace%20%E2%9C%93%20%281%29.mp4"));
        assert_eq!(storage.verify(&sent.remote_id, len as u64), Ok(true), "{len}");
        assert_eq!(storage.verify(&sent.remote_id, len as u64 + 1), Ok(false));
        storage.delete(&sent.remote_id).unwrap();
        assert_eq!(storage.verify(&sent.remote_id, len as u64), Ok(false));
    }
    let (path, _) = clip_file(&dir.0, http::CHUNK as usize * 2);
    let paused = storage.upload(&path, "a.mp4", &|sent| sent < http::CHUNK);
    assert_eq!(paused, Err(PAUSED.to_owned()));
    let last = seen.lock().unwrap().last().unwrap().clone();
    assert!(last.method == "DELETE" && last.path.contains("uploadId="), "unfinished parts stayed in the storage");
    let huge = 400 * 1024 * 1024 * 1024;
    assert!(huge / s3::part_size(huge) < 10_000);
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
fn nothing_is_connected_until_everything_is_filled_in() {
    let full = storage_cfg("https://a.example.com");
    assert!(s3::S3::new(&full, "k").is_ok());
    assert!(s3::S3::new(&full, "").is_err());
    for blank in [
        |c: &mut CloudConfig| c.s3_endpoint.clear(),
        |c: &mut CloudConfig| c.s3_bucket.clear(),
        |c: &mut CloudConfig| c.s3_public_url.clear(),
        |c: &mut CloudConfig| c.s3_access_key_id.clear(),
        |c: &mut CloudConfig| c.s3_endpoint = "http://a.example.com".to_owned(),
        |c: &mut CloudConfig| c.s3_bucket = "a/b".to_owned(),
    ] {
        let mut cfg = full.clone();
        blank(&mut cfg);
        assert!(s3::S3::new(&cfg, "k").is_err(), "{cfg:?}");
    }
    let off = CloudConfig { enabled: false, ..full };
    assert!(!is_connected(&off) && provider(&off).is_err() && connect(&off, &|| true).is_err());
    let empty = Vault::default();
    for provider in [CloudProviderKind::GoogleDrive, CloudProviderKind::Dropbox] {
        let cfg = CloudConfig { enabled: true, provider, ..Default::default() };
        assert!(!empty.connected(&cfg) && empty.provider(&cfg).is_err());
    }
}

#[derive(Default)]
struct Mock {
    files: RefCell<BTreeMap<String, u64>>,
    during_upload: RefCell<Option<Box<dyn Fn()>>>,
    during_verify: RefCell<Option<Box<dyn Fn()>>>,
    during_delete: RefCell<Option<Box<dyn Fn(&str)>>>,
    offline: Cell<bool>,
    short: Cell<bool>,
}

impl CloudProvider for Mock {
    fn kind(&self) -> CloudProviderKind {
        CloudProviderKind::Dropbox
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
        self.files.borrow_mut().remove(remote_id);
        Ok(())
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
            provider: CloudProviderKind::Dropbox,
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
    assert_eq!(clip.cloud_provider.as_deref(), Some("dropbox"));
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
