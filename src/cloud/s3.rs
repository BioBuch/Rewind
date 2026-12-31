use std::fs::File;
use std::path::Path;

use super::http::{send, target, with_retries, Answer, Body, CHUNK};
use super::{hex, hmac_sha256, mime_of, random_bytes, sha256, uri_encode, CloudProvider, CloudUploadResult, Progress};
use crate::config::{CloudConfig, CloudProviderKind};
use crate::win_ffi::unix_now_secs;

const UNSIGNED: &str = "UNSIGNED-PAYLOAD";
const MOST_PARTS: u64 = 9_000;

pub struct Keys {
    pub id: String,
    pub secret: String,
    pub region: String,
}

pub fn amz_time(unix: i64) -> String {
    let (days, secs) = (unix.div_euclid(86_400), unix.rem_euclid(86_400));
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", secs / 3_600, secs / 60 % 60, secs % 60)
}

pub fn authorization(
    keys: &Keys,
    method: &str,
    path: &str,
    query: &str,
    headers: &[(&str, String)],
    payload: &str,
    time: &str,
) -> String {
    let mut sorted: Vec<(String, &str)> =
        headers.iter().map(|(name, value)| (name.to_ascii_lowercase(), value.trim())).collect();
    sorted.sort();
    let lines: String = sorted.iter().map(|(name, value)| format!("{name}:{value}\n")).collect();
    let names = sorted.iter().map(|h| h.0.as_str()).collect::<Vec<_>>().join(";");
    let request = format!("{method}\n{path}\n{query}\n{lines}\n{names}\n{payload}");
    let day = &time[..8];
    let scope = format!("{day}/{}/s3/aws4_request", keys.region);
    let text = format!("AWS4-HMAC-SHA256\n{time}\n{scope}\n{}", hex(&sha256(request.as_bytes())));
    let first = hmac_sha256(format!("AWS4{}", keys.secret).as_bytes(), day.as_bytes());
    let key = [keys.region.as_str(), "s3", "aws4_request"]
        .iter()
        .fold(first, |key, part| hmac_sha256(&key, part.as_bytes()));
    let signature = hex(&hmac_sha256(&key, text.as_bytes()));
    format!("AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={names},Signature={signature}", keys.id)
}

pub fn tag<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let (_, rest) = xml.split_once(&format!("<{name}>"))?;
    Some(rest.split_once(&format!("</{name}>"))?.0)
}

pub fn failure(answer: &Answer) -> String {
    let text = answer.text();
    let code: String =
        tag(&text, "Code").unwrap_or_default().chars().filter(char::is_ascii_alphanumeric).take(40).collect();
    match code.as_str() {
        "RequestTimeTooSkewed" => "The clock of this PC is wrong. Correct it and try again.".to_owned(),
        "NoSuchBucket" => "The storage bucket does not exist".to_owned(),
        "InvalidAccessKeyId" | "SignatureDoesNotMatch" => "The storage access keys are not correct".to_owned(),
        _ => format!("The storage refused the request ({} {code})", answer.status),
    }
}

pub fn part_size(total: u64) -> u64 {
    CHUNK.max(total.div_ceil(MOST_PARTS))
}

fn with_scheme(address: &str) -> String {
    let address = address.trim().trim_end_matches('/');
    if address.contains("://") { address.to_owned() } else { format!("https://{address}") }
}

pub struct S3 {
    endpoint: String,
    authority: String,
    bucket: String,
    public_url: String,
    keys: Keys,
}

impl S3 {
    pub fn new(cfg: &CloudConfig, secret: &str) -> Result<Self, String> {
        let (bucket, id, region) = (cfg.s3_bucket.trim(), cfg.s3_access_key_id.trim(), cfg.s3_region.trim());
        if [cfg.s3_endpoint.trim(), bucket, id, cfg.s3_public_url.trim(), secret].contains(&"") {
            return Err("Fill in the storage address, bucket, public address and both keys first".to_owned());
        }
        if !bucket.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._".contains(&b)) {
            return Err("The bucket name is not valid".to_owned());
        }
        let endpoint = with_scheme(&cfg.s3_endpoint);
        let public_url = with_scheme(&cfg.s3_public_url);
        target(&public_url)?;
        Ok(Self {
            authority: target(&endpoint)?.authority,
            endpoint,
            bucket: bucket.to_owned(),
            public_url,
            keys: Keys {
                id: id.to_owned(),
                secret: secret.to_owned(),
                region: if region.is_empty() { "auto" } else { region }.to_owned(),
            },
        })
    }

    pub fn check(&self) -> Result<(), String> {
        let key = format!("rewind/{}/connected.txt", hex(&random_bytes::<8>()));
        let sent = self.request("PUT", &key, "", Some("text/plain"), Body::Bytes(b"Rewind"))?;
        if !sent.ok() {
            return Err(failure(&sent));
        }
        self.delete(&key)
    }

    pub fn public_link(&self, key: &str) -> String {
        format!("{}/{}", self.public_url, uri_encode(key, "/"))
    }

    fn request(&self, method: &str, key: &str, query: &str, kind: Option<&str>, body: Body) -> Result<Answer, String> {
        let path = format!("/{}/{}", self.bucket, uri_encode(key, "/"));
        let time = amz_time(unix_now_secs());
        let mut headers = vec![("x-amz-content-sha256", UNSIGNED.to_owned()), ("x-amz-date", time.clone())];
        headers.extend(kind.map(|kind| ("content-type", kind.to_owned())));
        let mut signed = headers.clone();
        signed.push(("host", self.authority.clone()));
        let proof = authorization(&self.keys, method, &path, query, &signed, UNSIGNED, &time);
        headers.push(("authorization", proof));
        let mark = if query.is_empty() { "" } else { "?" };
        send(method, &format!("{}{path}{mark}{query}", self.endpoint), &headers, body)
    }

    fn send_parts(&self, key: &str, upload: &str, file: &File, total: u64, progress: Progress) -> Result<(), String> {
        let size = part_size(total);
        let mut list = String::new();
        let (mut from, mut number) = (0, 1);
        while from < total {
            let len = size.min(total - from);
            let query = format!("partNumber={number}&uploadId={upload}");
            let sent = with_retries(&|| progress(from), || {
                self.request("PUT", key, &query, None, Body::File { file, from, len, progress })
            })?;
            let etag = sent.header("ETag").filter(|_| sent.ok()).ok_or_else(|| failure(&sent))?;
            list.push_str(&format!("<Part><PartNumber>{number}</PartNumber><ETag>{etag}</ETag></Part>"));
            from += len;
            number += 1;
        }
        let list = format!("<CompleteMultipartUpload>{list}</CompleteMultipartUpload>");
        let query = format!("uploadId={upload}");
        let done = with_retries(&|| true, || {
            self.request("POST", key, &query, Some("application/xml"), Body::Bytes(list.as_bytes()))
        })?;
        if done.ok() && tag(&done.text(), "Code").is_none() { Ok(()) } else { Err(failure(&done)) }
    }
}

impl CloudProvider for S3 {
    fn kind(&self) -> CloudProviderKind {
        CloudProviderKind::S3
    }

    fn upload(&self, path: &Path, name: &str, progress: Progress) -> Result<CloudUploadResult, String> {
        let file = File::open(path).map_err(|e| format!("The clip could not be opened: {e}"))?;
        let total = file.metadata().map_err(|e| e.to_string())?.len();
        let key = format!("rewind/{}/{name}", hex(&random_bytes::<8>()));
        let kind = Some(mime_of(name));
        if total <= CHUNK {
            let sent = with_retries(&|| progress(0), || {
                self.request("PUT", &key, "", kind, Body::File { file: &file, from: 0, len: total, progress })
            })?;
            if !sent.ok() {
                return Err(failure(&sent));
            }
        } else {
            let started =
                with_retries(&|| progress(0), || self.request("POST", &key, "uploads=", kind, Body::Bytes(&[])))?;
            let text = started.text();
            let upload = tag(&text, "UploadId").filter(|_| started.ok()).ok_or_else(|| failure(&started))?;
            let upload = uri_encode(upload, "");
            if let Err(e) = self.send_parts(&key, &upload, &file, total, progress) {
                let _ = self.request("DELETE", &key, &format!("uploadId={upload}"), None, Body::Bytes(&[]));
                return Err(e);
            }
        }
        Ok(CloudUploadResult { share_url: self.public_link(&key), remote_id: key, size_bytes: total })
    }

    fn verify(&self, remote_id: &str, expected_bytes: u64) -> Result<bool, String> {
        let answer = with_retries(&|| true, || self.request("HEAD", remote_id, "", None, Body::Bytes(&[])))?;
        match answer.status {
            200 => Ok(answer.header("Content-Length").and_then(|v| v.parse().ok()) == Some(expected_bytes)),
            404 => Ok(false),
            _ => Err(failure(&answer)),
        }
    }

    fn delete(&self, remote_id: &str) -> Result<(), String> {
        let answer = with_retries(&|| true, || self.request("DELETE", remote_id, "", None, Body::Bytes(&[])))?;
        if answer.ok() || answer.status == 404 { Ok(()) } else { Err(failure(&answer)) }
    }
}
