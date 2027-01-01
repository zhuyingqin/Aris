//! Project-scoped CLI for the same reversible operations as LiteratureLibraryManage.
use std::io::IsTerminal;
use std::path::PathBuf;
use tools::literature::{query_library_at, review_library_at, LibraryManageInput};

const USAGE: &str = "somniq-library PROJECT list|listTrash [OFFSET]\n\
                     somniq-library PROJECT trash|restore [--confirm] ID [ID ...]\n\
                     somniq-library PROJECT query|manage JSON";

fn run() -> Result<(), String> {
    let mut args = std::env::args().skip(1);
    let project = args.next().ok_or(USAGE)?;
    if project == "--help" {
        println!("{USAGE}");
        return Ok(());
    }
    let base = PathBuf::from(project);
    if !base.join(".somniq").is_dir() && !base.join(".aris").is_dir() {
        return Err("Expected an existing SomniQ project directory".into());
    }
    let action = args.next().ok_or(USAGE)?;
    let request = match action.as_str() {
        "query" | "manage" => {
            let input = args.next().ok_or(USAGE)?;
            if args.next().is_some() {
                return Err(USAGE.into());
            }
            if action == "query" {
                let q = serde_json::from_str(&input).map_err(|e| e.to_string())?;
                println!("{}", query_library_at(&base, q)?);
                return Ok(());
            }
            serde_json::from_str(&input).map_err(|e| e.to_string())?
        }
        "list" | "listTrash" => {
            let offset = args
                .next()
                .map(|arg| arg.parse::<usize>())
                .transpose()
                .map_err(|_| USAGE)?
                .unwrap_or_default();
            if args.next().is_some() {
                return Err(USAGE.into());
            }
            if action == "list" {
                LibraryManageInput::List { offset }
            } else {
                LibraryManageInput::ListTrash { offset }
            }
        }
        "trash" | "restore" => {
            let mut args = args.peekable();
            let confirm = args.next_if(|arg| arg == "--confirm").is_some();
            let item_ids = args.collect();
            if action == "trash" {
                LibraryManageInput::Trash {
                    item_ids,
                    confirm,
                    skip_protected: false,
                }
            } else {
                LibraryManageInput::Restore { item_ids, confirm }
            }
        }
        _ => return Err(USAGE.into()),
    };
    let result = review_library_at(&base, request, |plan| {
        if !std::io::stdin().is_terminal() || !std::io::stderr().is_terminal() {
            return Err(
                "Approval requires an interactive terminal. Omit confirm for preview.".into(),
            );
        }
        eprintln!(
            "Project: {}\n{plan:#}\nType APPLY to confirm this exact operation:",
            base.display()
        );
        let mut answer = String::new();
        std::io::stdin()
            .read_line(&mut answer)
            .map_err(|e| e.to_string())?;
        Ok(answer.trim() == "APPLY")
    })?;
    println!("{result}");
    Ok(())
}

fn main() {
    if let Err(error) = run() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
