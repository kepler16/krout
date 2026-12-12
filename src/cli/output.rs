use crate::config;
use crate::paths::Paths;
use crate::router::RouteTable;

pub(super) fn print_json(value: &serde_json::Value) {
    println!("{value:#}");
}

pub(super) fn print_table(headers: &[&str], rows: &[Vec<String>]) {
    let mut widths: Vec<usize> = headers.iter().map(|header| header.len()).collect();
    for row in rows {
        for (index, cell) in row.iter().enumerate() {
            widths[index] = widths[index].max(cell.chars().count());
        }
    }
    let print_row = |cells: Vec<&str>| {
        let line = cells
            .iter()
            .enumerate()
            .map(|(index, cell)| format!("{cell:<width$}", width = widths[index]))
            .collect::<Vec<_>>()
            .join("  ");
        println!("{}", line.trim_end());
    };
    print_row(headers.to_vec());
    for row in rows {
        print_row(row.iter().map(String::as_str).collect());
    }
}

/// Reports anything the daemon would complain about after a change.
pub(super) fn warn_problems(paths: &Paths) {
    match config::load(paths) {
        Ok(config) => {
            for problem in RouteTable::build(&config).problems() {
                eprintln!("warning: {problem}");
            }
        }
        Err(error) => {
            eprintln!("warning: {error:#}");
        }
    }
}
