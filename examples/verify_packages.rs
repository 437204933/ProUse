//! Cross-implementation check for synthetic handoffs. Uses the product importer.
use anyhow::{Result, ensure};
use prouse::{session::Mode, storage::Store};
use std::{env, path::PathBuf};

fn main() -> Result<()> {
    let mut count = 0;
    for path in env::args_os().skip(1) {
        let scratch = tempfile::tempdir()?;
        let book = Store::new(scratch.path().join("library")).open(&PathBuf::from(path))?;
        ensure!(
            book.session.mode == Mode::Draft,
            "unexpected auto-confirmation"
        );
        ensure!(
            book.session.confirmed.is_none(),
            "unexpected confirmed plan"
        );
        let draft = &book.session.draft;
        ensure!(
            draft.prefer_flat || draft.errors(&book.snapshot).is_empty(),
            "incomplete preview"
        );
        ensure!(
            draft
                .modules
                .iter()
                .flat_map(|m| &m.focus)
                .all(|q| q.line.is_none() || book.snapshot.valid(q)),
            "bad focus"
        );
        count += 1;
    }
    ensure!(count > 0, "expected one or more packages");
    println!("Rust import OK: {count} previews");
    Ok(())
}
