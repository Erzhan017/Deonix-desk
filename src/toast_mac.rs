//! Уведомления macOS.

use crate::watch::Notice;
use block2::RcBlock;
use objc2::{
    define_class, msg_send,
    rc::Retained,
    runtime::{Bool, NSObject, NSObjectProtocol, ProtocolObject},
    AllocAnyThread, DefinedClass,
};
use objc2_foundation::{NSBundle, NSError, NSString};
use objc2_user_notifications::{
    UNAuthorizationOptions, UNAuthorizationStatus, UNMutableNotificationContent, UNNotification,
    UNNotificationDefaultActionIdentifier, UNNotificationPresentationOptions,
    UNNotificationRequest, UNNotificationResponse, UNNotificationSettings, UNNotificationSound,
    UNUserNotificationCenter, UNUserNotificationCenterDelegate,
};
use std::{
    path::Path,
    ptr::NonNull,
    sync::{mpsc, Arc, Mutex},
    time::{Duration, SystemTime},
};

const KEPT: usize = 20;
const NO_BUNDLE: &str = "Уведомления работают, только если запустить Deonix Desk.app.";
const DISABLED: &str =
    "Уведомления Deonix Desk выключены. Включите их в Системных настройках, раздел «Уведомления».";

/// Что сделать по щелчку, по номеру уведомления.
type Clicks = Arc<Mutex<Vec<(String, Box<dyn Fn() + Send>)>>>;

define_class!(
    // SAFETY: у NSObject нет требований к наследникам, Drop не определён.
    #[unsafe(super(NSObject))]
    #[name = "DeonixDeskNotifications"]
    #[ivars = Clicks]
    struct Delegate;

    unsafe impl NSObjectProtocol for Delegate {}

    unsafe impl UNUserNotificationCenterDelegate for Delegate {
        /// Без этого macOS не показывает уведомления, пока окно программы активно.
        #[unsafe(method(userNotificationCenter:willPresentNotification:withCompletionHandler:))]
        fn will_present(
            &self,
            _: &UNUserNotificationCenter,
            _: &UNNotification,
            handler: &block2::DynBlock<dyn Fn(UNNotificationPresentationOptions)>,
        ) {
            handler.call((UNNotificationPresentationOptions::Banner
                | UNNotificationPresentationOptions::List
                | UNNotificationPresentationOptions::Sound,));
        }

        #[unsafe(method(userNotificationCenter:didReceiveNotificationResponse:withCompletionHandler:))]
        fn did_receive(
            &self,
            _: &UNUserNotificationCenter,
            response: &UNNotificationResponse,
            handler: &block2::DynBlock<dyn Fn()>,
        ) {
            // SAFETY: строковая константа системы, она существует всё время работы.
            let click = unsafe { UNNotificationDefaultActionIdentifier };
            if *response.actionIdentifier() == *click {
                let id = response.notification().request().identifier().to_string();
                let clicks = self.ivars().lock().unwrap();
                if let Some((_, clicked)) = clicks.iter().find(|(known, _)| *known == id) {
                    clicked();
                }
            }
            handler.call(());
        }
    }
);

pub struct Toasts {
    /// Вне собранной программы .app система не даёт показывать уведомления.
    bundled: bool,
    clicks: Clicks,
}

impl Toasts {
    /// При первом запуске macOS спрашивает разрешение на уведомления.
    pub fn new(_: Option<&Path>) -> Self {
        let clicks = Clicks::default();
        let bundled = NSBundle::mainBundle().bundleIdentifier().is_some();
        if bundled {
            let delegate = Delegate::alloc().set_ivars(clicks.clone());
            // SAFETY: обычный init из NSObject.
            let delegate: Retained<Delegate> = unsafe { msg_send![super(delegate), init] };
            let center = UNUserNotificationCenter::currentNotificationCenter();
            center.setDelegate(Some(ProtocolObject::from_ref(&*delegate)));
            // Система держит слабую ссылку, а обработчик нужен до закрытия программы.
            std::mem::forget(delegate);
            center.requestAuthorizationWithOptions_completionHandler(
                UNAuthorizationOptions::Alert | UNAuthorizationOptions::Sound,
                &RcBlock::new(|_: Bool, _: *mut NSError| {}),
            );
        }
        Self { bundled, clicks }
    }

    pub fn show(&self, notice: &Notice, clicked: impl Fn() + Send + 'static) -> Result<(), String> {
        if !self.bundled {
            return Err(NO_BUNDLE.into());
        }
        let center = UNUserNotificationCenter::currentNotificationCenter();
        if !allowed(&center) {
            return Err(DISABLED.into());
        }
        let content = UNMutableNotificationContent::new();
        content.setTitle(&NSString::from_str(&notice.title));
        if let [subtitle, body, ..] = &notice.lines[..] {
            content.setSubtitle(&NSString::from_str(subtitle));
            content.setBody(&NSString::from_str(body));
        } else if let Some(body) = notice.lines.first() {
            content.setBody(&NSString::from_str(body));
        }
        content.setSound(Some(&UNNotificationSound::defaultSound()));

        let id = SystemTime::UNIX_EPOCH
            .elapsed()
            .unwrap_or_default()
            .as_nanos()
            .to_string();
        {
            let mut clicks = self.clicks.lock().unwrap();
            if clicks.len() == KEPT {
                drop(clicks.remove(0));
            }
            clicks.push((id.clone(), Box::new(clicked)));
        }
        let request = UNNotificationRequest::requestWithIdentifier_content_trigger(
            &NSString::from_str(&id),
            &content,
            None,
        );
        let (send, receive) = mpsc::channel();
        center.addNotificationRequest_withCompletionHandler(
            &request,
            Some(&RcBlock::new(move |error: *mut NSError| {
                // SAFETY: система передаёт либо ошибку, живую до конца вызова, либо null.
                let error = unsafe { error.as_ref() };
                let _ = send.send(error.map(|error| error.localizedDescription().to_string()));
            })),
        );
        match receive.recv_timeout(Duration::from_secs(5)) {
            Ok(Some(error)) => Err(format!("macOS не показала уведомление: {error}")),
            _ => Ok(()),
        }
    }
}

fn allowed(center: &UNUserNotificationCenter) -> bool {
    let (send, receive) = mpsc::channel();
    center.getNotificationSettingsWithCompletionHandler(&RcBlock::new(
        move |settings: NonNull<UNNotificationSettings>| {
            // SAFETY: система передаёт настройки, живые до конца вызова.
            let _ = send.send(unsafe { settings.as_ref() }.authorizationStatus());
        },
    ));
    receive
        .recv_timeout(Duration::from_secs(5))
        .is_ok_and(|status| {
            status == UNAuthorizationStatus::Authorized
                || status == UNAuthorizationStatus::Provisional
        })
}
