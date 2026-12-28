//! Превращает книги Excel и OpenDocument в простые таблицы для просмотра.

use calamine::{open_workbook_auto_from_rs, Data, DataRef, ExcelDateTime, Reader, Sheets};
use serde_json::{json, Value};
use std::{
    io::Cursor,
    panic::{catch_unwind, AssertUnwindSafe},
};

const MAX_ROWS: usize = 2000;
const MAX_COLUMNS: usize = 100;
/// Общий предел на книгу, чтобы окно просмотра не замирало.
const MAX_CELLS: usize = 200_000;
const MAX_SHEETS: usize = 50;
const BROKEN: &str = "Не удалось прочитать таблицу. Возможно, файл повреждён или защищён паролем.";

/// Возвращает `{ sheets: [{ name, rows, cut }] }`. Числа в `rows` стоят как
/// `[текст]`, чтобы окно просмотра выровняло их по правому краю.
pub fn read(bytes: Vec<u8>) -> Result<Value, String> {
    // Паника на испорченном файле не должна останавливать поток с запросами.
    catch_unwind(AssertUnwindSafe(|| sheets(bytes)))
        .ok()
        .flatten()
        .ok_or_else(|| BROKEN.into())
}

#[derive(Default)]
struct Sheet {
    rows: Vec<Vec<Value>>,
    cells: usize,
    cut: bool,
}

impl Sheet {
    /// Возвращает `false`, когда дальше читать лист незачем.
    fn put(&mut self, row: usize, column: usize, value: Value, budget: usize) -> bool {
        if value == "" {
            return true;
        }
        if row >= MAX_ROWS || self.cells >= budget {
            self.cut = true;
            return false;
        }
        if column >= MAX_COLUMNS {
            self.cut = true;
            return true;
        }
        if self.rows.len() <= row {
            self.rows.resize_with(row + 1, Vec::new);
        }
        let cells = &mut self.rows[row];
        if cells.len() <= column {
            cells.resize(column + 1, json!(""));
        }
        cells[column] = value;
        self.cells += 1;
        true
    }
}

fn sheets(bytes: Vec<u8>) -> Option<Value> {
    let mut book = open_workbook_auto_from_rs(Cursor::new(bytes)).ok()?;
    let mut budget = MAX_CELLS;
    let mut result = Vec::new();
    for name in book.sheet_names().into_iter().take(MAX_SHEETS) {
        let mut sheet = Sheet::default();
        // Лист диаграммы таблицей не является, его пропускаем.
        if fill(&mut book, &name, &mut sheet, budget).is_none() {
            continue;
        }
        budget -= sheet.cells;
        result.push(json!({ "name": name, "rows": sheet.rows, "cut": sheet.cut }));
    }
    (!result.is_empty()).then(|| json!({ "sheets": result }))
}

fn fill(
    book: &mut Sheets<Cursor<Vec<u8>>>,
    name: &str,
    sheet: &mut Sheet,
    budget: usize,
) -> Option<()> {
    // Листы xlsx читаются по одной ячейке: заполненная ячейка в последней
    // строке листа иначе потребовала бы гигабайты памяти.
    if let Sheets::Xlsx(book) = book {
        let mut reader = book.worksheet_cells_reader(name).ok()?;
        while let Some((cell, style)) = reader.next_cell_with_style_id().ok()? {
            let format = reader
                .styles()
                .get(style)
                .and_then(|style| style.number_format.as_ref())
                .map_or("", |format| format.format_code.as_str());
            let (row, column) = cell.get_position();
            let value = match cell.get_value() {
                DataRef::Int(number) => json!([format_number(*number as f64, format)]),
                DataRef::Float(number) => json!([format_number(*number, format)]),
                DataRef::SharedString(text) => json!(text),
                other => show(&Data::from(other.clone())),
            };
            if !sheet.put(row as usize, column as usize, value, budget) {
                break;
            }
        }
        return Some(());
    }
    let range = book.worksheet_range(name).ok()?;
    let (top, left) = range.start().unwrap_or_default();
    for (row, column, cell) in range.used_cells() {
        let (row, column) = (row + top as usize, column + left as usize);
        if !sheet.put(row, column, show(cell), budget) {
            break;
        }
    }
    Some(())
}

fn show(cell: &Data) -> Value {
    match cell {
        Data::Int(number) => json!([number.to_string()]),
        Data::Float(number) => json!([format_number(*number, "")]),
        Data::String(text) => json!(text),
        Data::Bool(true) => json!("ИСТИНА"),
        Data::Bool(false) => json!("ЛОЖЬ"),
        Data::DateTime(moment) => json!([format_moment(moment)]),
        Data::DateTimeIso(text) => json!([format_iso(text)]),
        Data::DurationIso(text) => json!([text]),
        Data::Error(error) => json!(error.to_string()),
        _ => json!(""),
    }
}

fn format_moment(moment: &ExcelDateTime) -> String {
    if moment.is_duration() {
        let seconds = (moment.as_f64() * 86400.).round() as i64;
        let sign = if seconds < 0 { "-" } else { "" };
        let seconds = seconds.abs();
        return format!(
            "{sign}{}:{:02}:{:02}",
            seconds / 3600,
            seconds / 60 % 60,
            seconds % 60
        );
    }
    let (year, month, day, hour, minute, second, _) = moment.to_ymd_hms_milli();
    let time = match second {
        0 => format!("{hour:02}:{minute:02}"),
        _ => format!("{hour:02}:{minute:02}:{second:02}"),
    };
    let number = moment.as_f64();
    if (0. ..1.).contains(&number) {
        time
    } else if number.fract() == 0. {
        format!("{day:02}.{month:02}.{year}")
    } else {
        format!("{day:02}.{month:02}.{year} {time}")
    }
}

/// Даты OpenDocument записаны как `2026-12-28` или `2026-12-28T10:30:00`.
fn format_iso(text: &str) -> String {
    let (date, time) = text.split_once('T').unwrap_or((text, ""));
    let parts: Vec<_> = date.split('-').collect();
    let [year, month, day] = parts[..] else {
        return text.into();
    };
    format!("{day}.{month}.{year} {time}").trim_end().into()
}

/// Учитывает из формата ячейки только главное: проценты, число знаков после
/// запятой и разделение тысяч.
fn format_number(number: f64, format: &str) -> String {
    let format = format.split(';').next().unwrap_or_default();
    let known = format.contains(['0', '#']) && !format.contains(['E', 'e', '/', '?']);
    if !known {
        // Лишние знаки двоичной дроби Excel тоже не показывает.
        let short = format!("{number:.10}");
        let short = short.trim_end_matches('0').trim_end_matches('.');
        return match short {
            "0" | "-0" if number != 0. => format!("{number:e}"),
            "-0" => "0".into(),
            _ => short.replace('.', ","),
        };
    }
    let percent = format.contains('%');
    let digits = format.split_once('.').map_or(0, |(_, tail)| {
        tail.chars().take_while(|c| matches!(c, '0' | '#')).count()
    });
    let value = if percent { number * 100. } else { number };
    let text = format!("{value:.digits$}");
    let (whole, fraction) = text.split_once('.').unwrap_or((&text, ""));
    let (sign, whole) = match whole.strip_prefix('-') {
        Some(whole) => ("-", whole),
        None => ("", whole),
    };
    let mut result = String::from(sign);
    for (index, digit) in whole.chars().enumerate() {
        if format.contains("#,#") && index > 0 && (whole.len() - index).is_multiple_of(3) {
            result.push('\u{a0}');
        }
        result.push(digit);
    }
    if !fraction.is_empty() {
        result.push(',');
        result.push_str(fraction);
    }
    if percent {
        result.push('%');
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_follow_the_cell_format() {
        for (number, format, expected) in [
            (0.1 + 0.2, "General", "0,3"),
            (42., "", "42"),
            (-0.0, "", "0"),
            (0.255, "0.0%", "25,5%"),
            (0.25, "0%", "25%"),
            (1234567.891, "#,##0.00", "1\u{a0}234\u{a0}567,89"),
            (-1234., "#,##0;[Red]-#,##0", "-1\u{a0}234"),
            (999., "#,##0", "999"),
        ] {
            assert_eq!(format_number(number, format), expected, "{number} {format}");
        }
    }

    #[test]
    fn workbooks_become_tables() {
        for bytes in [
            &include_bytes!("../tests/files/table.xlsx")[..],
            &include_bytes!("../tests/files/table.ods")[..],
            &include_bytes!("../tests/files/table.xls")[..],
        ] {
            let book = read(bytes.to_vec()).unwrap();
            let sheets = book["sheets"].as_array().unwrap();
            assert_eq!(sheets.len(), 2);
            assert_eq!(sheets[0]["name"], "План");
            let rows = &sheets[0]["rows"];
            assert_eq!(rows[0], json!(["Задача", "Срок", "Часы", "Готово"]));
            assert_eq!(rows[1][0], "Загрузка данных");
            assert_eq!(rows[1][1], json!(["28.12.2026"]));
            assert_eq!(rows[1][2], json!(["7,5"]));
        }
    }

    #[test]
    fn a_cell_in_the_last_row_does_not_fill_the_memory() {
        let mut sheet = Sheet::default();
        assert!(sheet.put(0, 0, json!("a"), 10));
        assert!(sheet.put(0, 16383, json!("b"), 10));
        assert!(!sheet.put(1_048_575, 0, json!("c"), 10));
        assert!(sheet.cut);
        assert_eq!(sheet.rows, [[json!("a")]]);
    }

    #[test]
    fn broken_files_are_reported() {
        for bytes in [&b""[..], b"PK\x03\x04 nothing", b"just text"] {
            assert_eq!(read(bytes.to_vec()), Err(BROKEN.into()));
        }
    }
}
