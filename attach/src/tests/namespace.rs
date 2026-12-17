use std::{io, process};

use tempfile::NamedTempFile;

use crate::namespace::Namespace;

/// @agent claude-fable-5-2
#[test]
fn leaves_a_process_beside_this_one_alone() -> io::Result<()> {
    let own = Namespace::of(process::id());
    let file = NamedTempFile::new()?;

    #[cfg(unix)]
    assert_eq!(process::id(), own.pid());
    assert!(own.sees(file.path()));
    assert_eq!(file.path(), own.share(file.path())?);
    let (answer, answer_in_game) = own.exchange()?;
    assert_eq!(answer.to_path_buf(), answer_in_game);
    Ok(())
}
