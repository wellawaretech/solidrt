//! Quoting for the shell that reads a command line on the other side.

/// `args` as one line that a POSIX shell reads back as the same words. Fails
/// on a NUL, which no command line can hold.
pub fn quote_posix(args: &[String]) -> Result<String, String> {
  let words: Vec<String> = args.iter().map(|arg| quote_word(arg)).collect::<Result<_, _>>()?;
  Ok(words.join(" "))
}

/// Characters no POSIX shell gives a meaning in any place of a word. `=` is
/// not one: `name=value` ahead of the command is an assignment.
fn is_plain(c: char) -> bool {
  c.is_ascii_alphanumeric() || "_-./:,+@".contains(c)
}

fn quote_word(word: &str) -> Result<String, String> {
  if word.contains('\0') {
    return Err("quotePosix: an argument has a NUL character".to_string());
  }
  if !word.is_empty() && word.chars().all(is_plain) {
    return Ok(word.to_string());
  }
  // Nothing has a meaning between single quotes, and a single quote itself
  // cannot stand there: close, one escaped, open again.
  Ok(format!("'{}'", word.replace('\'', r"'\''")))
}
