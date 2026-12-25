//! Строка меню macOS. Без меню «Правка» в окне не работают ⌘C, ⌘V и ⌘A.

use muda::{Menu, PredefinedMenuItem as Item, Submenu};

/// Меню должно существовать, пока работает программа.
pub fn install() -> muda::Result<Menu> {
    let menu = Menu::with_items(&[
        &Submenu::with_items(
            "Deonix Desk",
            true,
            &[
                &Item::about(Some("О программе Deonix Desk"), None),
                &Item::separator(),
                &Item::hide(Some("Скрыть Deonix Desk")),
                &Item::hide_others(Some("Скрыть остальные")),
                &Item::show_all(Some("Показать все")),
                &Item::separator(),
                &Item::quit(Some("Завершить Deonix Desk")),
            ],
        )?,
        &Submenu::with_items(
            "Правка",
            true,
            &[
                &Item::undo(Some("Отменить")),
                &Item::redo(Some("Повторить")),
                &Item::separator(),
                &Item::cut(Some("Вырезать")),
                &Item::copy(Some("Скопировать")),
                &Item::paste(Some("Вставить")),
                &Item::select_all(Some("Выбрать все")),
            ],
        )?,
        &Submenu::with_items(
            "Окно",
            true,
            &[
                &Item::minimize(Some("Свернуть")),
                &Item::maximize(Some("Изменить масштаб")),
                &Item::fullscreen(Some("Полноэкранный режим")),
                &Item::separator(),
                &Item::close_window(Some("Закрыть")),
            ],
        )?,
    ])?;
    menu.init_for_nsapp();
    Ok(menu)
}
