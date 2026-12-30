//! Защита Windows от чужих файлов: таблицы разбираются в отдельном процессе
//! с пределом памяти, а вложения для других программ помечаются как полученные
//! из интернета и не остаются на диске.

use crate::table;
use serde_json::Value;
use std::{
    alloc::{GlobalAlloc, Layout, System},
    fs,
    io::{self, Read, Write},
    os::windows::process::CommandExt,
    path::Path,
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicIsize, Ordering::Relaxed},
        mpsc,
    },
    thread,
    time::Duration,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};

/// С этим аргументом программа не открывает окно, а разбирает одну таблицу.
const READ_TABLE: &str = "--read-table";
/// Файлы не больше 8 МиБ, но сжатая таблица внутри может быть в тысячи раз больше.
const MAX_MEMORY: isize = 1024 * 1024 * 1024;
const MAX_TIME: Duration = Duration::from_secs(20);
const MAX_ANSWER: u64 = 64 * 1024 * 1024;
/// Стоит перед ответом, чтобы отделить его от случайного вывода.
const START: u8 = 0x1e;
const TOO_HEAVY: &str = "Таблица слишком большая или повреждена, поэтому её нельзя показать.";
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Считает память только в процессе, который разбирает таблицу.
struct Limited;

static LIMITED: AtomicBool = AtomicBool::new(false);
/// Освобождение памяти, занятой до включения предела, уводит счёт немного ниже нуля.
static USED: AtomicIsize = AtomicIsize::new(0);

#[global_allocator]
static MEMORY: Limited = Limited;

fn take(size: usize) {
    // Размер одной области памяти в Rust всегда помещается в isize.
    let size = size as isize;
    if LIMITED.load(Relaxed) && USED.fetch_add(size, Relaxed).saturating_add(size) > MAX_MEMORY {
        // SAFETY: завершает только этот процесс, память для этого не нужна.
        unsafe { TerminateProcess(GetCurrentProcess(), 3) };
    }
}

fn give(size: usize) {
    if LIMITED.load(Relaxed) {
        USED.fetch_sub(size as isize, Relaxed);
    }
}

// SAFETY: всю работу выполняет системный распределитель, здесь только подсчёт.
unsafe impl GlobalAlloc for Limited {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        take(layout.size());
        unsafe { System.alloc(layout) }
    }

    unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
        take(layout.size());
        unsafe { System.alloc_zeroed(layout) }
    }

    unsafe fn dealloc(&self, memory: *mut u8, layout: Layout) {
        give(layout.size());
        unsafe { System.dealloc(memory, layout) }
    }

    unsafe fn realloc(&self, memory: *mut u8, layout: Layout, size: usize) -> *mut u8 {
        // Во время переноса старая и новая память заняты одновременно.
        take(size);
        let moved = unsafe { System.realloc(memory, layout, size) };
        give(layout.size());
        moved
    }
}

/// Возвращает `true`, если процесс запущен только для разбора таблицы.
pub fn is_table_reader() -> bool {
    std::env::args_os().nth(1).is_some_and(|argument| argument == READ_TABLE)
}

/// Работа отдельного процесса: файл приходит на вход, ответ уходит в вывод.
pub fn table_reader() -> io::Result<()> {
    LIMITED.store(true, Relaxed);
    let mut bytes = Vec::new();
    io::stdin().read_to_end(&mut bytes)?;
    let answer = serde_json::to_vec(&table::read(bytes))?;
    let mut output = io::stdout().lock();
    output.write_all(&[START])?;
    output.write_all(&answer)?;
    output.flush()
}

pub fn read_table(bytes: Vec<u8>) -> Result<Value, String> {
    let program = std::env::current_exe().map_err(|_| TOO_HEAVY)?;
    ask(Command::new(program).arg(READ_TABLE), bytes)
}

fn ask(command: &mut Command, bytes: Vec<u8>) -> Result<Value, String> {
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|_| "Не удалось запустить просмотр таблицы.")?;
    let (input, output) = (child.stdin.take(), child.stdout.take());
    let (send, receive) = mpsc::channel();
    thread::spawn(move || {
        let answer = input.zip(output).and_then(|(mut input, output)| {
            input.write_all(&bytes).ok()?;
            drop(input);
            let mut answer = Vec::new();
            output.take(MAX_ANSWER).read_to_end(&mut answer).ok()?;
            Some(answer)
        });
        let _ = send.send(answer);
    });
    let answer = receive.recv_timeout(MAX_TIME).ok().flatten();
    let _ = child.kill();
    let _ = child.wait();
    answer
        .as_deref()
        .and_then(|answer| {
            let start = answer.iter().position(|byte| *byte == START)?;
            serde_json::from_slice::<Result<Value, String>>(&answer[start + 1..]).ok()
        })
        .unwrap_or_else(|| Err(TOO_HEAVY.into()))
}

/// Ставит ту же пометку, что и браузер: Office откроет файл в защищённом просмотре.
pub fn mark_from_internet(file: &Path) -> io::Result<()> {
    let mut stream = file.as_os_str().to_owned();
    stream.push(":Zone.Identifier");
    fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n")
}

/// Удаляет копии вложений, оставшиеся во временной папке.
pub fn sweep() {
    sweep_in(&std::env::temp_dir());
}

fn sweep_in(temp: &Path) {
    let folders = fs::read_dir(temp).into_iter().flatten().flatten();
    for folder in folders.filter(|folder| {
        // Папки с обновлением называются deonix-desk-update-…, их не трогаем.
        folder.file_type().is_ok_and(|kind| kind.is_dir())
            && folder
                .file_name()
                .to_str()
                .and_then(|name| name.strip_prefix("deonix-desk-"))
                .is_some_and(|rest| {
                    rest.len() == 6 && rest.bytes().all(|byte| byte.is_ascii_alphanumeric())
                })
    }) {
        let path = folder.path();
        for file in fs::read_dir(&path).into_iter().flatten().flatten() {
            let name = file.file_name();
            let name = name.to_string_lossy();
            // Открытый файл Windows удалить не даст, он исчезнет при следующем запуске.
            if name.starts_with("attachment.") || name.starts_with("~$") {
                let _ = fs::remove_file(file.path());
            }
        }
        // Папка с чужими файлами не пуста и поэтому остаётся.
        let _ = fs::remove_dir(path);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Не проверка, а отдельный процесс для проверок ниже.
    #[test]
    #[ignore]
    fn reader_process() {
        table_reader().unwrap();
        std::process::exit(0);
    }

    fn read(bytes: &[u8]) -> Result<Value, String> {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["guard::tests::reader_process", "--exact", "--ignored", "--nocapture"]);
        ask(&mut command, bytes.to_vec())
    }

    #[test]
    fn tables_are_read_in_another_process() {
        let file = include_bytes!("../tests/files/table.xlsx");
        assert_eq!(read(file), table::read(file.to_vec()));
        assert_eq!(read(b"just text"), table::read(b"just text".to_vec()));
    }

    #[test]
    fn a_tiny_file_cannot_take_all_memory() {
        // 700 байт, которым без предела нужно 6 ГБ.
        let file = include_bytes!("../tests/files/heavy.ods");
        assert_eq!(read(file), Err(TOO_HEAVY.into()));
    }

    #[test]
    fn only_copies_of_attachments_are_removed() {
        let temp = tempfile::tempdir().unwrap();
        let make = |folder: &str, file: &str| {
            let folder = temp.path().join(folder);
            fs::create_dir_all(&folder).unwrap();
            fs::write(folder.join(file), b"x").unwrap();
            folder
        };
        let old = make("deonix-desk-aB3xY9", "attachment.pdf");
        let kept = [
            make("deonix-desk-update-aB3xY9", "DeonixDesk-1.0.0.msi"),
            make("deonix-desk-mine12", "report.docx"),
            make("another-aB3xY9", "attachment.pdf"),
        ];
        sweep_in(temp.path());
        assert!(!old.exists());
        for folder in kept {
            assert_eq!(fs::read_dir(folder).unwrap().count(), 1);
        }
    }

    #[test]
    fn opened_files_are_marked_as_downloaded() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("attachment.docx");
        fs::write(&file, b"content").unwrap();
        mark_from_internet(&file).unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"content");
        let mark = fs::read_to_string(folder.path().join("attachment.docx:Zone.Identifier")).unwrap();
        assert!(mark.contains("ZoneId=3"));
    }
}
