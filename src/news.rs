//! Сам узнаёт о новых версиях: при запуске и потом несколько раз в день.

use crate::{
    update,
    watch::{shorten, Notice},
};
use reqwest::blocking::Client;
use serde_json::Value;
use std::{fs, path::PathBuf, thread, time::Duration};

/// Окно успевает загрузиться и принять сообщение.
const START: Duration = Duration::from_secs(10);
const INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);
/// Интернет или VPN при запуске компьютера часто включаются не сразу.
const RETRY: Duration = Duration::from_secs(15 * 60);

/// `found` получает номер версии при каждой проверке, `show` показывает
/// уведомление системы, и для каждой версии оно появляется один раз.
pub fn start(
    http: Client,
    dir: Option<PathBuf>,
    found: impl Fn(&str) + Send + 'static,
    show: impl Fn(Notice) -> Result<(), String> + Send + 'static,
) {
    thread::spawn(move || {
        let mut announced = Announced::load(dir);
        thread::sleep(START);
        loop {
            let result = update::check(&http);
            if let Ok(result) = &result {
                announce(&result["update"], &mut announced, &found, &show);
            }
            thread::sleep(if result.is_ok() { INTERVAL } else { RETRY });
        }
    });
}

fn announce(
    update: &Value,
    announced: &mut Announced,
    found: impl Fn(&str),
    show: impl Fn(Notice) -> Result<(), String>,
) {
    let Some(version) = update["version"].as_str() else {
        return;
    };
    found(version);
    // Непоказанное уведомление повторится при следующей проверке.
    if announced.version != version && show(notice(version, update)).is_ok() {
        announced.save(version);
    }
}

/// Последняя версия, о которой уже сообщили. Лежит отдельно от настроек,
/// потому что их в это же время может записывать другой поток.
struct Announced {
    file: Option<PathBuf>,
    version: String,
}

impl Announced {
    fn load(dir: Option<PathBuf>) -> Self {
        let file = dir.map(|dir| dir.join("announced-version.txt"));
        let version = file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok())
            .unwrap_or_default();
        Self {
            file,
            version: version.trim().to_owned(),
        }
    }

    fn save(&mut self, version: &str) {
        self.version = version.to_owned();
        if let Some(file) = &self.file {
            let _ = file.parent().map(fs::create_dir_all);
            let _ = fs::write(file, version);
        }
    }
}

fn notice(version: &str, update: &Value) -> Notice {
    let text = update["notes"][0]["text"].as_str().unwrap_or_default();
    let changes = changes(text);
    Notice {
        key: None,
        title: format!("Вышла версия {version}"),
        lines: if changes.is_empty() {
            vec!["Нажмите, чтобы посмотреть и установить.".into()]
        } else {
            vec!["Что нового:".into(), shorten(&changes, 200)]
        },
    }
}

/// Первый список из описания релиза: в нём перечислено, что добавилось.
fn changes(text: &str) -> String {
    text.lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .skip_while(|line| !line.starts_with("• "))
        .map_while(|line| line.strip_prefix("• "))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::cell::RefCell;

    fn update(version: &str) -> Value {
        let text = "Deonix Desk\n\nЧто нового\n\n• Первое.\n• Второе.\n\nУстановка\n\n• Лишнее.";
        json!({ "version": version, "notes": [{ "version": version, "text": text }] })
    }

    #[test]
    fn each_version_is_announced_once() {
        let dir = tempfile::tempdir().unwrap();
        let shown = RefCell::new(Vec::new());
        let found = RefCell::new(0);
        let check = |update: &Value, works: bool| {
            // Каждый раз как после перезапуска программы.
            let mut announced = Announced::load(Some(dir.path().into()));
            announce(
                update,
                &mut announced,
                |_| *found.borrow_mut() += 1,
                |notice| {
                    shown.borrow_mut().push(notice.title);
                    if works { Ok(()) } else { Err("выключены".into()) }
                },
            );
        };
        check(&Value::Null, true);
        assert_eq!(*found.borrow(), 0);
        check(&update("2.0.0"), false);
        check(&update("2.0.0"), true);
        check(&update("2.0.0"), true);
        check(&update("2.1.0"), true);
        assert_eq!(*found.borrow(), 4);
        assert_eq!(
            *shown.borrow(),
            ["Вышла версия 2.0.0", "Вышла версия 2.0.0", "Вышла версия 2.1.0"]
        );
    }

    #[test]
    fn notice_tells_what_is_new() {
        assert_eq!(
            notice("2.0.0", &update("2.0.0")).lines,
            ["Что нового:", "Первое. Второе."]
        );
        let empty = json!({ "version": "2.0.0", "notes": [{ "text": "Без списка" }] });
        assert_eq!(notice("2.0.0", &empty).lines.len(), 1);
    }
}
