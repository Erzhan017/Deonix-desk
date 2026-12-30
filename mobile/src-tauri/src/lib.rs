/// На телефоне обновления ставит магазин, а не сама программа.
mod install {
    use reqwest::blocking::Client;
    use serde_json::Value;

    #[derive(Clone, Default)]
    pub struct Updates;

    impl Updates {
        pub fn download(&self, _: &Client) -> Result<Value, String> {
            self.install()
        }

        pub fn install(&self) -> Result<Value, String> {
            Err("На телефоне программа не обновляется сама.".into())
        }
    }
}
#[path = "../../../src/jira.rs"]
mod jira;
#[path = "../../../src/store.rs"]
mod store;
#[path = "../../../src/table.rs"]
mod table;
#[path = "../../../src/update.rs"]
mod update;
// На телефоне уведомлений пока нет, поэтому часть модуля не используется.
#[allow(dead_code)]
#[path = "../../../src/watch.rs"]
mod watch;

/// Настольная защита Windows сюда не входит: у оболочки Tauri другой запуск.
#[cfg(target_os = "windows")]
mod guard {
    pub use crate::table::read as read_table;

    pub fn mark_from_internet(_: &std::path::Path) -> std::io::Result<()> {
        Ok(())
    }
}

use std::{sync::mpsc, thread};
use tauri::{Manager, State};
use tokio::sync::oneshot;

struct Job {
    request: jira::Request,
    reply: oneshot::Sender<jira::Reply>,
}

struct JiraWorker(mpsc::Sender<Job>);

#[tauri::command]
async fn jira_request(
    request: jira::Request,
    worker: State<'_, JiraWorker>,
) -> Result<jira::Reply, String> {
    let (send, receive) = oneshot::channel();
    worker
        .0
        .send(Job {
            request,
            reply: send,
        })
        .map_err(|_| "Служба Jira недоступна.".to_owned())?;
    receive
        .await
        .map_err(|_| "Служба Jira завершила работу.".to_owned())
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .setup(|app| {
            let store = store::Store::new(app.path().app_data_dir().ok());
            let (send, receive) = mpsc::channel::<Job>();
            thread::spawn(move || {
                let Ok(client) = jira::Client::new() else {
                    return;
                };
                let mut session = jira::Session::new(client, store, None);
                for job in receive {
                    let answer = job.reply;
                    session.handle(job.request, move |reply| {
                        let _ = answer.send(reply);
                    });
                }
            });
            app.manage(JiraWorker(send));
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![jira_request])
        .run(tauri::generate_context!())
        .expect("Unable to start Deonix Desk");
}
