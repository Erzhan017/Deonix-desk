//! Проверка обновлений. Релизы лежат в открытом репозитории GitHub, поэтому
//! запрос идёт без токена. Скачивание и запуск установщика лежат в install.rs.

use reqwest::{blocking, header, Url};
use serde::Deserialize;
use serde_json::{json, Value};

pub const PAGE: &str = "https://github.com/Erzhan017/Deonix-desk/releases";
const API: &str = "https://api.github.com/repos/Erzhan017/Deonix-desk/releases?per_page=30";
const MAX_NOTES: usize = 4000;

/// Название системы и окончание имени её установщика.
const SYSTEM: Option<(&str, &str)> = if cfg!(target_os = "windows") {
    Some(("Windows", "-x64.msi"))
} else if cfg!(target_os = "macos") {
    Some(("Mac", ".dmg"))
} else {
    None
};

type Version = [u64; 3];

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    #[serde(default)]
    draft: bool,
    #[serde(default)]
    prerelease: bool,
    body: Option<String>,
    #[serde(default)]
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    browser_download_url: String,
    #[serde(default)]
    size: u64,
    /// Контрольная сумма вида «sha256:…», её считает сам GitHub.
    digest: Option<String>,
}

/// Установщик новой версии для этой системы.
pub struct Offer {
    pub version: String,
    pub url: String,
    pub size: u64,
    pub digest: Option<String>,
    /// Адрес файла с подписью автора, она нужна только в Windows.
    pub signature: Option<String>,
}

pub fn check(http: &blocking::Client) -> Result<Value, String> {
    let releases = fetch(http, API)?;
    Ok(compare(&releases, env!("CARGO_PKG_VERSION"), SYSTEM))
}

pub fn offer(http: &blocking::Client) -> Result<Option<Offer>, String> {
    let releases = fetch(http, API)?;
    let (_, ending) = SYSTEM.ok_or("Для этой системы установщиков нет.")?;
    let newer = newer(&releases, env!("CARGO_PKG_VERSION"));
    Ok(newest(&newer, ending).map(|(number, asset)| Offer {
        version: label(number),
        url: asset.browser_download_url.clone(),
        size: asset.size,
        digest: asset.digest.clone(),
        signature: signature(&newer, asset),
    }))
}

fn fetch(http: &blocking::Client, address: &str) -> Result<Vec<Release>, String> {
    let response = http
        .get(address)
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .map_err(|error| {
            if error.is_timeout() {
                "GitHub не ответил вовремя. Попробуйте ещё раз."
            } else {
                "Не удалось подключиться к GitHub. Проверьте интернет: рабочая сеть или VPN могут его закрывать."
            }
        })?;
    match response.status().as_u16() {
        200 => response
            .json()
            .map_err(|_| "GitHub вернул неожиданный ответ.".into()),
        // Без токена GitHub отвечает на 60 запросов в час с одного адреса.
        403 | 429 => Err("GitHub ограничил частоту запросов. Повторите через час.".into()),
        code => Err(format!("GitHub не отдал список версий (HTTP {code}).")),
    }
}

/// Вышедшие версии новее установленной, сначала самая новая.
fn newer<'a>(releases: &'a [Release], current: &str) -> Vec<(Version, &'a Release)> {
    let installed = version(current).unwrap_or_default();
    let mut newer: Vec<_> = releases
        .iter()
        .filter(|release| !release.draft && !release.prerelease)
        .filter_map(|release| Some((version(&release.tag_name)?, release)))
        .filter(|(number, _)| *number > installed)
        .collect();
    newer.sort_by_key(|(number, _)| std::cmp::Reverse(*number));
    newer
}

fn newest<'a>(newer: &[(Version, &'a Release)], ending: &str) -> Option<(Version, &'a Asset)> {
    newer
        .iter()
        .find_map(|(number, release)| Some((*number, installer(release, ending)?)))
}

/// Предлагает самую новую версию, у которой есть установщик для этой системы.
fn compare(releases: &[Release], current: &str, system: Option<(&str, &str)>) -> Value {
    let newer = newer(releases, current);
    let offer = system.and_then(|(_, ending)| newest(&newer, ending));
    let update = offer.map(|(number, asset)| {
        let notes: Vec<_> = newer
            .iter()
            .filter(|(other, _)| *other <= number)
            .map(|(other, release)| {
                let text = release.body.as_deref().unwrap_or_default().trim();
                json!({ "version": label(*other), "text": shorten(&plain(text)) })
            })
            .collect();
        json!({
            "version": label(number),
            "file": asset.name,
            "url": asset.browser_download_url,
            "notes": notes,
        })
    });
    // Самая новая версия может выйти сначала только для другой системы.
    let waiting = newer
        .first()
        .filter(|(number, _)| offer.is_none_or(|(offered, _)| offered < *number))
        .map(|(number, _)| label(*number));
    json!({
        "current": current,
        "system": system.map(|(name, _)| name),
        "update": update,
        "waiting": waiting,
    })
}

fn installer<'a>(release: &'a Release, ending: &str) -> Option<&'a Asset> {
    release.assets.iter().find(|asset| {
        asset.name.to_ascii_lowercase().ends_with(ending)
            && Url::parse(&asset.browser_download_url)
                .is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("github.com"))
    })
}

/// Подпись лежит рядом с установщиком и называется так же, но с «.sig» на конце.
fn signature(newer: &[(Version, &Release)], installer: &Asset) -> Option<String> {
    let name = format!("{}.sig", installer.name);
    newer
        .iter()
        .find(|(_, release)| release.assets.iter().any(|asset| std::ptr::eq(asset, installer)))?
        .1
        .assets
        .iter()
        .find(|asset| asset.name == name)
        .map(|asset| asset.browser_download_url.clone())
}

/// Понимает «v0.18.0» и «0.18». Остальные метки не считаются версиями.
fn version(text: &str) -> Option<Version> {
    let mut parts = text.trim().trim_start_matches(['v', 'V']).split('.');
    let mut number = [parts.next()?.parse().ok()?, 0, 0];
    for slot in &mut number[1..] {
        if let Some(part) = parts.next() {
            *slot = part.parse().ok()?;
        }
    }
    parts.next().is_none().then_some(number)
}

fn label([major, minor, patch]: Version) -> String {
    format!("{major}.{minor}.{patch}")
}

/// Описание релиза приходит в Markdown, а окно показывает обычный текст.
fn plain(markdown: &str) -> String {
    let lines: Vec<String> = markdown
        .lines()
        .map(|line| {
            let line = line.trim_end();
            let heading = line.trim_start_matches('#');
            let line = if heading.starts_with(' ') {
                heading.trim_start()
            } else {
                line
            };
            let line = match line
                .trim_start()
                .strip_prefix("- ")
                .or_else(|| line.trim_start().strip_prefix("* "))
            {
                Some(item) => format!("• {item}"),
                None => line.to_owned(),
            };
            line.replace("**", "").replace('`', "")
        })
        .collect();
    lines.join("\n")
}

fn shorten(text: &str) -> String {
    match text.char_indices().nth(MAX_NOTES) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WINDOWS: Option<(&str, &str)> = Some(("Windows", "-x64.msi"));
    const MAC: Option<(&str, &str)> = Some(("Mac", ".dmg"));

    fn release(tag: &str, files: &[&str]) -> Value {
        let assets: Vec<_> = files
            .iter()
            .map(|name| json!({ "name": name, "browser_download_url": format!("https://github.com/o/r/releases/download/{tag}/{name}") }))
            .collect();
        json!({ "tag_name": tag, "draft": false, "prerelease": false, "body": format!("Что нового в {tag}"), "assets": assets })
    }

    fn found(releases: Value, current: &str, system: Option<(&str, &str)>) -> Value {
        let releases: Vec<Release> = serde_json::from_value(releases).unwrap();
        compare(&releases, current, system)
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert_eq!(version("v0.18.0"), Some([0, 18, 0]));
        assert_eq!(version("0.18"), Some([0, 18, 0]));
        assert!(version("v0.10.0") > version("v0.9.9"));
        for tag in ["", "latest", "v1.2.3.4", "v1.2-beta"] {
            assert_eq!(version(tag), None, "{tag}");
        }
    }

    #[test]
    fn installer_matches_the_system() {
        let files = [
            "D-0.18.0.dmg",
            "D-0.18.0-x64.msi.sha256",
            "D-0.18.0-x64.msi",
        ];
        let releases = json!([release("v0.18.0", &files)]);
        let windows = found(releases.clone(), "0.17.0", WINDOWS);
        assert_eq!(windows["update"]["file"], "D-0.18.0-x64.msi");
        assert_eq!(windows["waiting"], Value::Null);
        assert_eq!(
            found(releases.clone(), "0.17.0", MAC)["update"]["file"],
            "D-0.18.0.dmg"
        );
        assert_eq!(found(releases, "0.17.0", None)["update"], Value::Null);
    }

    #[test]
    fn signature_belongs_to_the_same_release() {
        let files = ["D-0.19.0-x64.msi"];
        let old = ["D-0.18.0-x64.msi", "D-0.18.0-x64.msi.sig"];
        let releases: Vec<Release> =
            serde_json::from_value(json!([release("v0.19.0", &files), release("v0.18.0", &old)]))
                .unwrap();
        let find = |releases: &[Release]| {
            let newer = newer(releases, "0.17.0");
            signature(&newer, newest(&newer, "-x64.msi").unwrap().1)
        };
        assert_eq!(find(&releases), None);
        assert!(find(&releases[1..]).unwrap().ends_with("/v0.18.0/D-0.18.0-x64.msi.sig"));
    }

    #[test]
    fn another_systems_installer_is_not_offered() {
        let only_mac = found(json!([release("v0.18.0", &["D.dmg"])]), "0.17.0", WINDOWS);
        assert_eq!(only_mac["update"], Value::Null);
        assert_eq!(only_mac["waiting"], "0.18.0");

        let releases = json!([
            release("v0.19.0", &["D.dmg"]),
            release("v0.18.0", &["D-x64.msi"])
        ]);
        let older = found(releases, "0.17.0", WINDOWS);
        assert_eq!(older["update"]["version"], "0.18.0");
        assert_eq!(older["update"]["notes"].as_array().unwrap().len(), 1);
        assert_eq!(older["waiting"], "0.19.0");
    }

    #[test]
    fn notes_cover_every_missed_version() {
        let releases = json!([
            release("v0.18.0", &[]),
            release("v0.19.0", &["D.dmg"]),
            release("v0.17.0", &[])
        ]);
        let update = &found(releases, "0.17.0", MAC)["update"];
        let versions: Vec<_> = update["notes"]
            .as_array()
            .unwrap()
            .iter()
            .map(|note| &note["version"])
            .collect();
        assert_eq!(versions, ["0.19.0", "0.18.0"]);
    }

    #[test]
    fn notes_lose_the_markup() {
        assert_eq!(
            plain("## Новое\r\n\r\n- **Кнопка** `Ещё`\r\n#1"),
            "Новое\n\n• Кнопка Ещё\n#1"
        );
        assert_eq!(
            shorten(&"я".repeat(MAX_NOTES + 1)).chars().count(),
            MAX_NOTES + 1
        );
    }

    #[test]
    fn request_carries_no_token_and_errors_are_explained() {
        use std::{
            io::{Read, Write},
            net::TcpListener,
            thread,
        };
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = format!("http://{}/", listener.local_addr().unwrap());
        let list = json!([release("v0.18.0", &["D.dmg"])]).to_string();
        let server = thread::spawn(move || {
            [(200, list.as_str()), (403, "{}"), (200, "<html>")].map(|(code, body)| {
                let (mut stream, _) = listener.accept().unwrap();
                let mut request = String::new();
                let mut buffer = [0; 4096];
                while !request.contains("\r\n\r\n") {
                    let size = stream.read(&mut buffer).unwrap();
                    request.push_str(&String::from_utf8_lossy(&buffer[..size]));
                }
                write!(
                    stream,
                    "HTTP/1.1 {code} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .unwrap();
                request.to_ascii_lowercase()
            })
        });
        let http = blocking::Client::new();
        assert_eq!(fetch(&http, &address).unwrap()[0].tag_name, "v0.18.0");
        assert!(fetch(&http, &address).err().unwrap().contains("ограничил"));
        assert!(fetch(&http, &address)
            .err()
            .unwrap()
            .contains("неожиданный"));
        for request in server.join().unwrap() {
            assert!(!request.contains("authorization"));
        }
    }

    #[test]
    fn drafts_old_versions_and_foreign_links_are_ignored() {
        let mut draft = release("v0.20.0", &["D.dmg"]);
        draft["draft"] = json!(true);
        let mut early = release("v0.21.0", &["D.dmg"]);
        early["prerelease"] = json!(true);
        let same = found(
            json!([draft, early, release("v0.18.0", &["D.dmg"])]),
            "0.18.0",
            MAC,
        );
        assert_eq!(same["update"], Value::Null);
        assert_eq!(same["waiting"], Value::Null);

        let mut foreign = release("v0.19.0", &["D.dmg"]);
        foreign["assets"][0]["browser_download_url"] = json!("https://example.com/D.dmg");
        assert_eq!(
            found(json!([foreign]), "0.18.0", MAC)["update"],
            Value::Null
        );
    }
}
