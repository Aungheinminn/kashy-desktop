//! The Google Drive v3 REST API, with an access token for the app's hidden folder (`drive.appdata`) and the
//! files it made in My Drive (`drive.file`).

use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use kashy_core::{Drive, HttpError};
use rand::Rng;
use serde_json::{json, Value};
use ureq::Agent;
use url::Url;

use crate::{agent, read_bytes};

const API: &str = "https://www.googleapis.com/drive/v3";
const UPLOAD: &str = "https://www.googleapis.com/upload/drive/v3";
const FOLDER: &str = "application/vnd.google-apps.folder";
const SHEET: &str = "application/vnd.google-apps.spreadsheet";
const CSV: &str = "text/csv; charset=UTF-8";
const JSON: &str = "application/json; charset=UTF-8";
/// For a whole request, so a big backup still fits through a slow connection.
const TIMEOUT: Duration = Duration::from_secs(5 * 60);

type Http<T> = Result<T, HttpError>;

pub struct GoogleDrive {
    token: String,
    agent: Agent,
    api: String,
    upload: String,
}

fn unexpected() -> HttpError {
    HttpError::Format("Google Drive answered something else".into())
}

/// An item that is already gone needs no deleting.
fn unless_gone(result: Http<Vec<u8>>) -> Http<()> {
    match result {
        Ok(_) | Err(HttpError::Status { status: 404, .. }) => Ok(()),
        Err(e) => Err(e),
    }
}

impl GoogleDrive {
    pub fn new(token: &str) -> GoogleDrive {
        GoogleDrive { token: token.into(), agent: agent(TIMEOUT), api: API.into(), upload: UPLOAD.into() }
    }

    /// Stands in for Google in tests.
    pub fn with_urls(self, api: String, upload: String) -> GoogleDrive {
        GoogleDrive { api, upload, ..self }
    }

    fn call(&self, method: &str, url: &str, body: Option<(&[u8], &str)>) -> Http<Vec<u8>> {
        let bearer = format!("Bearer {}", self.token);
        let reply = match (method, body) {
            ("GET", _) => self.agent.get(url).header("Authorization", bearer).call(),
            ("DELETE", _) => self.agent.delete(url).header("Authorization", bearer).call(),
            ("PATCH", Some((bytes, mime))) => self.agent.patch(url).header("Authorization", bearer).header("Content-Type", mime).send(bytes),
            (_, body) => {
                let (bytes, mime) = body.unwrap_or((b"", JSON));
                self.agent.post(url).header("Authorization", bearer).header("Content-Type", mime).send(bytes)
            }
        };
        let (status, bytes) = read_bytes(reply)?;
        if (200..300).contains(&status) { Ok(bytes) } else { Err(HttpError::Status { status, code: None }) }
    }

    /// Every file of that name in the hidden folder, newest first.
    fn find_all(&self, name: &str) -> Http<Vec<String>> {
        self.find(name, "appDataFolder", "")
    }

    fn find(&self, name: &str, space: &str, also: &str) -> Http<Vec<String>> {
        let q = format!("name = '{}' and trashed = false{also}", name.replace('\'', "\\'"));
        let url = Url::parse_with_params(
            &format!("{}/files", self.api),
            [("spaces", space), ("q", &q), ("fields", "files(id)"), ("orderBy", "modifiedTime desc"), ("pageSize", "100")],
        )
        .map_err(|_| unexpected())?;
        let reply: Value = serde_json::from_slice(&self.call("GET", url.as_str(), None)?).map_err(|_| unexpected())?;
        let files = reply["files"].as_array().ok_or_else(unexpected)?;
        Ok(files.iter().filter_map(|f| f["id"].as_str().map(str::to_owned)).collect())
    }

    /// Metadata and content in one request. Returns the new file's id.
    fn create(&self, metadata: &Value, bytes: &[u8], mime: &str) -> Http<String> {
        let mut random = [0u8; 18];
        rand::rng().fill_bytes(&mut random);
        let boundary = format!("kashy-{}", URL_SAFE_NO_PAD.encode(random));
        let head = format!("--{boundary}\r\nContent-Type: {JSON}\r\n\r\n{metadata}\r\n--{boundary}\r\nContent-Type: {mime}\r\n\r\n");
        let body = [head.as_bytes(), bytes, format!("\r\n--{boundary}--\r\n").as_bytes()].concat();
        id_of(&self.call("POST", &format!("{}/files?uploadType=multipart&fields=id", self.upload), Some((&body, &format!("multipart/related; boundary={boundary}"))))?)
    }

    fn create_hidden(&self, name: &str, bytes: &[u8], mime: &str) -> Http<String> {
        self.create(&json!({ "name": name, "parents": ["appDataFolder"] }), bytes, mime)
    }
}

fn id_of(reply: &[u8]) -> Http<String> {
    let reply: Value = serde_json::from_slice(reply).map_err(|_| unexpected())?;
    reply["id"].as_str().map(str::to_owned).ok_or_else(unexpected)
}

impl Drive for GoogleDrive {
    fn read(&self, name: &str) -> Http<Option<Vec<u8>>> {
        match self.find_all(name)?.first() {
            Some(id) => self.call("GET", &format!("{}/files/{id}?alt=media", self.api), None).map(Some),
            None => Ok(None),
        }
    }

    fn replace(&self, name: &str, bytes: &[u8], mime: &str) -> Http<()> {
        let older = self.find_all(name)?;
        self.create_hidden(name, bytes, mime)?;
        older.iter().try_for_each(|id| self.delete(id))
    }

    fn delete_older(&self, name: &str) -> Http<()> {
        self.find_all(name)?.iter().skip(1).try_for_each(|id| self.delete(id))
    }

    fn write_sheet(&self, folder: &str, name: &str, csv: &str, changed: bool) -> Http<()> {
        let parent = match self.find(folder, "drive", &format!(" and mimeType = '{FOLDER}'"))?.into_iter().next() {
            Some(id) => id,
            None => id_of(&self.call("POST", &format!("{}/files?fields=id", self.api), Some((json!({ "name": folder, "mimeType": FOLDER }).to_string().as_bytes(), JSON)))?)?,
        };
        match self.find(name, "drive", &format!(" and mimeType = '{SHEET}' and '{parent}' in parents"))?.first() {
            Some(_) if !changed => Ok(()),
            Some(id) => self.call("PATCH", &format!("{}/files/{id}?uploadType=media", self.upload), Some((csv.as_bytes(), CSV))).map(drop),
            None => self.create(&json!({ "name": name, "mimeType": SHEET, "parents": [parent] }), csv.as_bytes(), CSV).map(drop),
        }
    }
}

impl GoogleDrive {
    fn delete(&self, id: &str) -> Http<()> {
        unless_gone(self.call("DELETE", &format!("{}/files/{id}", self.api), None))
    }
}
