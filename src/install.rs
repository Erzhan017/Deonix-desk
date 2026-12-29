//! Скачивает найденное обновление и запускает его установщик.
//! Адрес файла берётся только из списка релизов, окно программы его не передаёт.

use crate::update::{self, Offer};
use reqwest::{blocking, header, Url};
use serde_json::{json, Value};
use std::{
    path::{Path, PathBuf},
    process::Command,
    sync::{Arc, Mutex, PoisonError},
    time::Duration,
};

/// Установщик занимает около 9 МБ, намного больший файл им не является.
const MAX_SIZE: u64 = 200 * 1024 * 1024;

struct Ready {
    version: String,
    file: PathBuf,
}

/// Скачанный установщик. Второе скачивание ждёт первое и берёт его файл.
#[derive(Clone, Default)]
pub struct Updates(Arc<Mutex<Option<Ready>>>);

impl Updates {
    pub fn download(&self, http: &blocking::Client) -> Result<Value, String> {
        let mut ready = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let offer = update::offer(http)?.ok_or("Новой версии для вашей системы больше нет.")?;
        let have = ready
            .as_ref()
            .is_some_and(|ready| ready.version == offer.version && ready.file.is_file());
        if !have {
            let file = save(&offer, &fetch(http, &offer, from_github)?)?;
            *ready = Some(Ready {
                version: offer.version.clone(),
                file,
            });
        }
        Ok(json!({ "version": offer.version }))
    }

    /// Запускает установщик. После этого программа закрывается, чтобы он смог её заменить.
    pub fn install(&self) -> Result<Value, String> {
        let ready = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        let file = ready
            .as_ref()
            .map(|ready| &ready.file)
            .filter(|file| file.is_file())
            .ok_or("Скачанного обновления больше нет. Проверьте обновления ещё раз.")?;
        launcher(file)
            .spawn()
            .map_err(|_| format!("Не удалось запустить установщик. Он лежит здесь: {}", file.display()))?;
        Ok(json!({ "installing": true }))
    }
}

fn launcher(file: &Path) -> Command {
    if cfg!(target_os = "windows") {
        let mut command = Command::new("msiexec.exe");
        command.arg("/i").arg(file);
        command
    } else {
        let mut command = Command::new("open");
        command.arg(file);
        command
    }
}

/// GitHub отдаёт файлы релизов через переадресацию на свой второй домен.
fn from_github(url: &Url) -> bool {
    url.scheme() == "https"
        && url
            .host_str()
            .is_some_and(|host| host == "github.com" || host.ends_with(".githubusercontent.com"))
}

fn fetch(
    http: &blocking::Client,
    offer: &Offer,
    trusted: fn(&Url) -> bool,
) -> Result<Vec<u8>, String> {
    // Программа без подписи, поэтому файл без контрольной суммы не запускаем.
    let digest = offer
        .digest
        .as_deref()
        .and_then(|digest| digest.strip_prefix("sha256:"))
        .ok_or("GitHub не прислал контрольную сумму файла, поэтому его нельзя проверить. Скачайте его в браузере.")?;
    if offer.size > MAX_SIZE {
        return Err("Файл обновления слишком большой. Скачайте его в браузере.".into());
    }
    let failed = "Не удалось скачать обновление. Проверьте интернет и попробуйте ещё раз.";
    let mut url = Url::parse(&offer.url).map_err(|_| failed)?;
    for _ in 0..5 {
        if !trusted(&url) {
            return Err("GitHub направил на незнакомый сайт, поэтому файл не скачан.".into());
        }
        let response = http
            .get(url.clone())
            .timeout(Duration::from_secs(600))
            .send()
            .map_err(|_| failed)?;
        if response.status().is_redirection() {
            url = response
                .headers()
                .get(header::LOCATION)
                .and_then(|place| url.join(place.to_str().ok()?).ok())
                .ok_or(failed)?;
            continue;
        }
        if response.status().as_u16() != 200 {
            return Err(format!(
                "GitHub не отдал файл обновления (HTTP {}).",
                response.status().as_u16()
            ));
        }
        if response.content_length().is_some_and(|size| size > MAX_SIZE) {
            return Err("Файл обновления слишком большой. Скачайте его в браузере.".into());
        }
        let bytes = response.bytes().map_err(|_| failed)?;
        let sum: String = ring::digest::digest(&ring::digest::SHA256, &bytes)
            .as_ref()
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        if !sum.eq_ignore_ascii_case(digest) {
            return Err("Скачанный файл не совпал с контрольной суммой GitHub, поэтому он удалён. Попробуйте ещё раз.".into());
        }
        return Ok(bytes.to_vec());
    }
    Err(failed.into())
}

/// Папка не удаляется при выходе: установщик работает уже после закрытия программы.
fn save(offer: &Offer, bytes: &[u8]) -> Result<PathBuf, String> {
    let failed = |_| "Не удалось сохранить обновление во временную папку.".to_owned();
    let folder = tempfile::Builder::new()
        .prefix("deonix-desk-update-")
        .tempdir()
        .map_err(failed)?;
    let ending = if cfg!(target_os = "windows") { "msi" } else { "dmg" };
    let file = folder
        .path()
        .join(format!("DeonixDesk-{}.{ending}", offer.version));
    std::fs::write(&file, bytes).map_err(failed)?;
    let _ = folder.keep();
    Ok(file)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpListener,
        thread,
    };

    // SHA-256 строки «installer».
    const SUM: &str = "sha256:9c0d294c05fc1d88d698034609bb81c0c69196327594e4c69d2915c80fd9850c";

    fn offer(url: String, digest: Option<&str>) -> Offer {
        Offer {
            version: "9.0.0".into(),
            url,
            size: 9,
            digest: digest.map(str::to_owned),
        }
    }

    fn get(replies: Vec<&'static str>, digest: Option<&str>, trusted: fn(&Url) -> bool) -> Result<Vec<u8>, String> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/file", listener.local_addr().unwrap());
        thread::spawn(move || {
            for reply in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let _ = stream.read(&mut [0; 4096]);
                let _ = write!(stream, "HTTP/1.1 {reply}");
            }
        });
        let http = blocking::Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .unwrap();
        fetch(&http, &offer(address, digest), trusted)
    }

    const FILE: &str = "200 OK\r\nContent-Length: 9\r\nConnection: close\r\n\r\ninstaller";
    const MOVED: &str = "302 Found\r\nLocation: /other\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";

    #[test]
    fn file_is_checked_and_redirects_are_followed() {
        assert_eq!(get(vec![MOVED, FILE], Some(SUM), |_| true).unwrap(), b"installer");
        let wrong = format!("sha256:{}", "0".repeat(64));
        assert!(get(vec![FILE], Some(&wrong), |_| true).unwrap_err().contains("не совпал"));
        assert!(get(vec![], None, |_| true).unwrap_err().contains("контрольную сумму"));
        assert!(get(vec![MOVED], Some(SUM), |url| url.path() == "/file").unwrap_err().contains("незнакомый"));
        assert!(get(vec!["404 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"], Some(SUM), |_| true).unwrap_err().contains("404"));
    }

    #[test]
    fn only_github_is_trusted() {
        let trusted = |url| from_github(&Url::parse(url).unwrap());
        assert!(trusted("https://github.com/o/r/releases/download/v1/a.msi"));
        assert!(trusted("https://release-assets.githubusercontent.com/x"));
        for url in ["http://github.com/a", "https://example.com/a", "https://githubusercontent.com.example.com/a", "https://evilgithub.com/a"] {
            assert!(!trusted(url), "{url}");
        }
    }

    #[test]
    fn installer_is_kept_and_needs_a_download_first() {
        assert!(Updates::default().install().is_err());
        let file = save(&offer(String::new(), None), b"installer").unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), b"installer");
        std::fs::remove_dir_all(file.parent().unwrap()).unwrap();
    }
}
