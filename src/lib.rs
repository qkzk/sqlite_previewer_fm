use std::ffi::CString;
use std::os::raw::c_char;
use std::path::Path;

mod extensions;

use extensions::EXTENSIONS;

const NAME: &str = "sqlite previewer";

/// Returns the name of the plugin.
///
/// This function is mandatory and should have exactly the same signature.
#[no_mangle]
pub extern "C" fn name() -> *mut c_char {
    CString::new(NAME)
        .expect("Couldn't create the name string")
        .into_raw()
}

/// True if the path can be previewed with this plugin.
///
/// This function is mandatory and should have exactly the same signature.
///
/// # Safety
///
/// this function is unsafe and should only be called from the host itself.
/// the string length must match what was send exactly.
#[no_mangle]
pub unsafe extern "C" fn is_match(c_path_candidate: *mut c_char) -> bool {
    if !c_path_candidate.is_null() {
        let Ok(s_candidate) = unsafe { CString::from_raw(c_path_candidate) }.into_string() else {
            return false;
        };
        let Some(ext_candidate) = Path::new(&s_candidate).extension() else {
            return false;
        };
        let ext_candidate = ext_candidate.to_string_lossy().to_string().to_lowercase();

        for ext in &EXTENSIONS {
            if *ext == ext_candidate {
                return true;
            }
        }
    }
    false
}

/// Returns the preview as a string (of many lines, with or without ansi escape bytes)
/// The path is an utf-8 valid path.
///
/// This function is mandatory and should have exactly the same signature.
///
/// # Safety
///
/// this function is unsafe and should only be called from the host itself.
/// the string length must match what was send exactly.
#[no_mangle]
pub unsafe extern "C" fn preview(path: *mut c_char) -> *mut c_char {
    let output = if !path.is_null() {
        if let Ok(r_path) = unsafe { CString::from_raw(path) }.into_string() {
            match sqlite_previewer::build_content(&r_path) {
                Ok(output) => output,
                Err(e) => e.to_string(),
            }
        } else {
            "path contains invalid utf-8 bytes".to_owned()
        }
    } else {
        "path is empty".to_owned()
    };
    CString::new(output)
        .expect("CString::new failed")
        .into_raw()
}

mod sqlite_previewer {
    use rusqlite::{types::Value, Connection, Result, Row, Statement};

    /// Build a vector of line previewing a sqlite database.
    pub fn build_content(path: &str) -> Result<String> {
        let conn = Connection::open(path)?;
        let tables = get_tables(&conn)?;
        let mut content = prepare_content(tables.len());
        for table in tables {
            push_table_data_in_content(&conn, &mut content, table)?;
        }
        Ok(content.join("\n"))
    }

    fn get_tables(conn: &Connection) -> Result<Vec<String>> {
        Ok(conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )?
            .query_map([], |row| row.get::<_, String>(0))?
            .flatten()
            .collect())
    }

    fn prepare_content(nb: usize) -> Vec<String> {
        vec![format!("Database has {nb} tables"), "".to_string()]
    }

    fn value_to_string(v: &Value) -> String {
        match v {
            Value::Null => "NULL".into(),
            Value::Integer(i) => i.to_string(),
            Value::Real(f) => format!("{f:.3}"),
            Value::Text(t) => t.to_owned(),
            Value::Blob(b) => format!("<blob:{bytes} bytes>", bytes = b.len()),
        }
    }

    fn calc_width(headers: &[String], rows: &[Vec<String>]) -> Vec<usize> {
        let mut widths: Vec<usize> = headers.iter().map(|h| h.len()).collect();
        for record in rows {
            for (i, s) in record.iter().enumerate() {
                widths[i] = widths[i].max(s.len());
            }
        }
        widths
    }

    fn push_table_data_in_content(
        conn: &Connection,
        content: &mut Vec<String>,
        table: String,
    ) -> Result<()> {
        let line_count = count_line(conn, &table)?;
        let offset = line_count.saturating_sub(5) / 2;
        content.append(&mut build_table_title(&table, line_count));
        let mut statement = prepare_table_statement(conn, table, offset)?;
        let headers = get_headers_from_statement(&mut statement);
        let rows = get_rows_from_statement(&mut statement)?;
        let widths = calc_width(&headers, &rows);
        content.push(build_text_line(&headers, &widths));
        content.push(build_separator_line(&widths));
        for row in rows {
            content.push(build_text_line(&row, &widths));
        }
        content.push("".to_string());
        Ok(())
    }

    fn count_line(conn: &Connection, table: &str) -> Result<i64> {
        let req_count = &format!("SELECT COUNT(*) FROM {table}");
        conn.query_row(req_count, [], |row| row.get(0))
    }

    fn build_table_title(table: &str, line_count: i64) -> Vec<String> {
        let title_line = format!("Table: {table} - {line_count} rows");
        let underline = "-".repeat(title_line.len());
        vec![title_line, underline]
    }

    fn prepare_table_statement(
        conn: &Connection,
        table: String,
        offset: i64,
    ) -> Result<Statement<'_>> {
        conn.prepare(&format!("SELECT * FROM {table} LIMIT 5 OFFSET {offset}"))
    }

    fn get_headers_from_statement(statement: &mut Statement<'_>) -> Vec<String> {
        statement
            .column_names()
            .iter()
            .map(|header| header.to_string())
            .collect()
    }

    fn get_rows_from_statement(statement: &mut Statement<'_>) -> Result<Vec<Vec<String>>> {
        let column_count = statement.column_count();
        Ok(statement
            .query_map([], |row| Ok(get_row_values(row, column_count)))?
            .flatten()
            .collect())
    }

    fn get_row_values(row: &Row<'_>, column_count: usize) -> Vec<String> {
        (0..column_count)
            .flat_map(|index| row.get(index))
            .map(|v| value_to_string(&v))
            .collect()
    }

    fn build_text_line(value: &[String], widths: &[usize]) -> String {
        let mut text = String::new();
        for (value, width) in value.iter().zip(widths) {
            text.push_str(&format!("{value:width$} | "));
        }
        text
    }

    // TODO: there's 1 `-`  too much at the end.
    fn build_separator_line(widths: &[usize]) -> String {
        let mut separator_line = String::new();
        for width in widths {
            separator_line.push_str(&format!("{:-<width$}-|-", ""));
        }
        separator_line
    }
}
