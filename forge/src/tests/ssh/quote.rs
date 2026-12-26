use crate::ssh::quote_posix;

fn quote(args: &[&str]) -> Result<String, String> {
  quote_posix(&args.iter().map(|arg| arg.to_string()).collect::<Vec<_>>())
}

const WORDS: [&str; 12] = [
  "plain-word_1.txt",
  "",
  "two words",
  "it's",
  "'",
  "$HOME `id` $(id)",
  "a\nb",
  "\\",
  "\"*?[a]{b,c}~#;&|<>!",
  "name=value",
  "-n",
  "\u{e9}\u{1f600}",
];

#[test]
fn a_plain_word_stays_and_anything_else_is_quoted() {
  assert_eq!(quote(&["ls", "-l", "/tmp/a.txt"]).as_deref(), Ok("ls -l /tmp/a.txt"));
  assert_eq!(quote(&["echo", "it's", ""]).as_deref(), Ok(r"echo 'it'\''s' ''"));
  // Ahead of a command this would be an assignment, not a word.
  assert_eq!(quote(&["a=b"]).as_deref(), Ok("'a=b'"));
  assert_eq!(quote(&[]).as_deref(), Ok(""));
}

#[test]
fn a_nul_is_refused() {
  assert!(quote(&["ok", "a\0b"]).is_err());
}

/// A real shell reads back what went in.
#[cfg(unix)]
#[test]
fn a_shell_reads_the_same_words() {
  let mut line = vec!["printf", "%s\\0"];
  line.extend(WORDS);
  let output =
    std::process::Command::new("/bin/sh").arg("-c").arg(quote(&line).expect("quote")).output().expect("run the shell");
  let read: Vec<String> = output.stdout.split(|b| *b == 0).map(|w| String::from_utf8_lossy(w).into_owned()).collect();
  assert_eq!(read[..read.len() - 1], WORDS);
}
