#![cfg_attr(all(target_os = "windows", not(test)), windows_subsystem = "windows")]

#[cfg(target_os = "windows")]
mod guard;
mod install;
mod jira;
#[cfg(target_os = "macos")]
mod menu_mac;
#[cfg(any(target_os = "windows", target_os = "macos"))]
mod news;
mod store;
mod table;
#[cfg(target_os = "windows")]
mod toast;
#[cfg(target_os = "macos")]
#[path = "toast_mac.rs"]
mod toast;
mod update;
mod watch;

#[cfg(any(target_os = "windows", target_os = "macos"))]
use serde_json::json;
use std::{
    error::Error,
    path::{Path, PathBuf},
    sync::mpsc,
    thread,
};
use tao::{
    dpi::LogicalSize,
    event::{Event, WindowEvent},
    event_loop::{ControlFlow, EventLoopBuilder},
    window::WindowBuilder,
};
use wry::{NewWindowResponse, WebContext, WebViewBuilder};

fn main() {
    #[cfg(target_os = "windows")]
    {
        if guard::is_table_reader() {
            std::process::exit(guard::table_reader().is_err().into());
        }
        // Копии вложений могли остаться после сбоя или от прежней версии.
        guard::sweep();
    }
    if let Err(error) = run() {
        eprintln!("Deonix Desk: {error}");
        #[cfg(target_os = "windows")]
        show_error(&error.to_string());
        std::process::exit(1);
    }
}

/// У оконной программы нет консоли, поэтому причину показываем в окне.
#[cfg(target_os = "windows")]
fn show_error(error: &str) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR, MB_OK};
    let wide = |text: &str| text.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let title = wide("Deonix Desk");
    let text = wide(&format!(
        "Не удалось запустить программу. Проверьте, что установлен Microsoft Edge WebView2 Runtime.\n\n{error}"
    ));
    // SAFETY: обе строки заканчиваются нулём и живут до закрытия окна.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            text.as_ptr(),
            title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

fn data_dir() -> Option<PathBuf> {
    let from = |name| {
        std::env::var_os(name)
            .map(PathBuf::from)
            .filter(|path| path.is_absolute())
    };
    if cfg!(target_os = "windows") {
        let base = from("APPDATA")?;
        Some(store::adopt(base.join("JiraDesk"), base.join("DeonixDesk")))
    } else if cfg!(target_os = "macos") {
        let base = from("HOME")?.join("Library/Application Support");
        Some(store::adopt(base.join("JiraDesk"), base.join("DeonixDesk")))
    } else {
        from("XDG_CONFIG_HOME")
            .or_else(|| Some(from("HOME")?.join(".config")))
            .map(|base| store::adopt(base.join("jira-desk"), base.join("deonix-desk")))
    }
}

enum AppEvent {
    Reply(jira::Reply),
    /// Появился комментарий к задаче.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    Commented(Option<String>),
    /// Пользователь щёлкнул по уведомлению.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    Open(Option<String>),
    /// На GitHub появилась версия новее установленной.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    UpdateFound(String),
    /// Пользователь щёлкнул по уведомлению о новой версии.
    #[cfg(any(target_os = "windows", target_os = "macos"))]
    OpenUpdate,
    /// Файл сохраняется в «Загрузки» под этим именем.
    #[cfg(target_os = "macos")]
    Downloading(Option<String>),
    /// Сохранение закончилось, успешно или нет.
    #[cfg(target_os = "macos")]
    Downloaded(bool),
}

#[cfg(any(target_os = "windows", target_os = "macos"))]
fn notifier(
    proxy: tao::event_loop::EventLoopProxy<AppEvent>,
    dir: Option<&Path>,
    http: reqwest::blocking::Client,
) -> Option<watch::Notifier> {
    let toasts = std::sync::Arc::new(toast::Toasts::new(dir));
    let (found, opened, shared) = (proxy.clone(), proxy.clone(), toasts.clone());
    news::start(
        http,
        dir.map(Path::to_path_buf),
        move |version| {
            let _ = found.send_event(AppEvent::UpdateFound(version.into()));
        },
        move |notice| {
            let opened = opened.clone();
            shared.show(&notice, move || {
                let _ = opened.send_event(AppEvent::OpenUpdate);
            })
        },
    );
    // Прокси нельзя использовать из нескольких потоков сразу, поэтому он под замком.
    let proxy = std::sync::Mutex::new(proxy);
    Some(std::sync::Arc::new(move |notice: watch::Notice| {
        let proxy = proxy.lock().unwrap().clone();
        let _ = proxy.send_event(AppEvent::Commented(notice.key.clone()));
        let key = notice.key.clone();
        toasts.show(&notice, move || {
            let _ = proxy.send_event(AppEvent::Open(key.clone()));
        })
    }))
}

#[cfg(not(any(target_os = "windows", target_os = "macos")))]
fn notifier(
    _: tao::event_loop::EventLoopProxy<AppEvent>,
    _: Option<&Path>,
    _: reqwest::blocking::Client,
) -> Option<watch::Notifier> {
    None
}

fn run() -> Result<(), Box<dyn Error>> {
    let events = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = events.create_proxy();
    let (send, receive) = mpsc::channel::<jira::Request>();
    let client = jira::Client::new()?;
    let dir = data_dir();
    let notify = notifier(events.create_proxy(), dir.as_deref(), client.http());
    thread::spawn(move || {
        let mut session = jira::Session::new(client, store::Store::new(dir), notify);
        for request in receive {
            let proxy = proxy.clone();
            session.handle(request, move |reply| {
                let _ = proxy.send_event(AppEvent::Reply(reply));
            });
        }
    });

    let builder = WindowBuilder::new()
        .with_title("Deonix Desk")
        .with_inner_size(LogicalSize::new(1150., 770.))
        .with_min_inner_size(LogicalSize::new(640., 470.));
    #[cfg(target_os = "windows")]
    let builder = {
        use tao::{
            dpi::PhysicalSize,
            platform::windows::{IconExtWindows, WindowBuilderExtWindows},
            window::Icon,
        };
        let icon = |size| Icon::from_resource(1, Some(PhysicalSize::new(size, size))).ok();
        builder
            .with_window_icon(icon(32))
            .with_taskbar_icon(icon(48))
    };
    // Заголовок окна тёмный, как и сама программа, даже при светлой теме системы.
    #[cfg(target_os = "macos")]
    let builder = builder.with_theme(Some(tao::window::Theme::Dark));
    #[cfg(target_os = "macos")]
    let _menu = menu_mac::install()?;
    let window = builder.build(&events)?;
    let html = include_str!("index.html")
        .replace("/* APP_SCRIPT */", include_str!("app.js"))
        .replace("/* VIEWER_SCRIPT */", include_str!("viewer.js"))
        .replace("/* DASHBOARD_SCRIPT */", include_str!("dashboard.js"))
        .replace("/* TEMPO_SCRIPT */", include_str!("tempo.js"));
    // Без этого WebView2 держит служебные файлы рядом с программой.
    let cache = if cfg!(target_os = "windows") {
        std::env::var_os("LOCALAPPDATA").map(|path| PathBuf::from(path).join("DeonixDesk"))
    } else {
        None
    };
    let mut context = WebContext::new(cache);
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_incognito(true)
        .with_background_color((14, 20, 29, 255))
        .with_html(html)
        .with_navigation_handler(|url| url == "about:blank" || url.starts_with("data:text/html"))
        .with_new_window_req_handler(|_, _| NewWindowResponse::Deny)
        .with_ipc_handler(move |message| {
            if let Ok(request) = serde_json::from_str(message.body()) {
                let _ = send.send(request);
            }
        });

    // WebView2 сохраняет файлы сам, а на Mac без этого кнопка «Скачать» молчит.
    #[cfg(target_os = "macos")]
    let builder = {
        let started = events.create_proxy();
        let finished = events.create_proxy();
        builder
            .with_download_started_handler(move |_, path| {
                let name = path.file_name().map(|name| name.to_string_lossy().into());
                let _ = started.send_event(AppEvent::Downloading(name));
                true
            })
            .with_download_completed_handler(move |_, _, done| {
                let _ = finished.send_event(AppEvent::Downloaded(done));
            })
    };

    #[cfg(target_os = "linux")]
    let view = {
        use tao::platform::unix::WindowExtUnix;
        use wry::WebViewBuilderExtUnix;
        builder.build_gtk(window.default_vbox().ok_or("GTK container unavailable")?)?
    };
    #[cfg(not(target_os = "linux"))]
    let view = builder.build(&window)?;

    #[cfg(target_os = "macos")]
    let mut download = None;
    events.run(move |event, _, flow| {
        let _window = &window;
        #[cfg(target_os = "macos")]
        let _menu = &_menu;
        *flow = ControlFlow::Wait;
        match event {
            Event::UserEvent(AppEvent::Reply(reply)) => {
                if let Ok(json) = serde_json::to_string(&reply) {
                    let _ = view.evaluate_script(&format!("window.receiveJira({json})"));
                }
                if reply.installing() {
                    *flow = ControlFlow::Exit;
                }
            }
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Event::UserEvent(AppEvent::Commented(key)) => {
                let _ = view.evaluate_script(&format!("window.commentAdded({})", json!(key)));
            }
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Event::UserEvent(AppEvent::Open(key)) => {
                _window.set_minimized(false);
                _window.set_focus();
                let _ = view.evaluate_script(&format!("window.openIssue({})", json!(key)));
            }
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Event::UserEvent(AppEvent::UpdateFound(version)) => {
                let _ = view.evaluate_script(&format!("window.updateFound({})", json!(version)));
            }
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Event::UserEvent(AppEvent::OpenUpdate) => {
                _window.set_minimized(false);
                _window.set_focus();
                let _ = view.evaluate_script("window.openUpdate()");
            }
            #[cfg(target_os = "macos")]
            Event::UserEvent(AppEvent::Downloading(name)) => download = name,
            #[cfg(target_os = "macos")]
            Event::UserEvent(AppEvent::Downloaded(done)) => {
                let name = download.take().filter(|_| done);
                let _ = view.evaluate_script(&format!("window.fileSaved({})", json!(name)));
            }
            // Щелчок по значку в Dock разворачивает свёрнутое окно.
            #[cfg(target_os = "macos")]
            Event::Reopen { .. } => {
                _window.set_minimized(false);
                _window.set_focus();
            }
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                *flow = ControlFlow::Exit;
            }
            #[cfg(target_os = "windows")]
            Event::LoopDestroyed => guard::sweep(),
            _ => {}
        }
    });
}
