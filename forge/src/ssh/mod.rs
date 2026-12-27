//! Engine-free SSH client.
//!
//! The scripting-engine-independent half of `flux:ssh`: sessions, keys,
//! algorithm lists and quoting, over the russh crate. It names no
//! scripting-engine types, and no russh type is in its public interface, so
//! the library under it can change.
//!
//! - `client`: connecting, logging in and closing, on the forge I/O runtime.
//! - `channel`: commands, shells, subsystems and connections from the
//!   server. One slow reader stops nothing else, and a channel ends with its
//!   last handle.
//! - `transport`: the stream under russh. A session always ends, whatever
//!   russh waits for, because forge takes the stream away.
//! - `keys`: making a key, reading one in every format users have, and the
//!   identity of a server (`HostKey`, `HostKeyPin`). A key is input from
//!   outside: forge reads the envelope first, and refuses one whose
//!   decryption would cost more memory or time than the bounds below.
//! - `algorithms`: which algorithms a connection offers. Modern ones by
//!   default, older ones only when the app names them.
//! - `error`: `SshError`, what an app can act on. No message holds a
//!   password, a passphrase or key text.
//! - `hello`: what a server says in the clear, for the one failure russh does
//!   not explain.
//! - `quote`: words quoted for a POSIX shell.
//! - `test_server`, `test_program`: an SSH server in this process and what
//!   it runs, for tests only.

pub(crate) mod algorithms;
pub(crate) mod channel;
pub(crate) mod client;
pub(crate) mod error;
pub(crate) mod hello;
pub(crate) mod keys;
pub(crate) mod quote;
#[cfg(any(test, feature = "ssh-test-server"))]
pub mod test_program;
#[cfg(any(test, feature = "ssh-test-server"))]
pub mod test_server;
pub(crate) mod transport;

use crate::stream::BODY_READ_MAX_BYTES;

pub use algorithms::{default_algorithms, supported_algorithms, AlgorithmChoice, AlgorithmLists, NegotiatedAlgorithms};
pub use channel::{
  ChannelIo, ChannelStream, Child, Command, CommandOptions, CommandOutput, Exit, OutputError, Pty, ShellOptions,
  StderrOverflow, UnreadLimits,
};
pub use client::{
  connect, connect_over, Answer, Auth, AuthMethod, Carrier, Challenge, ConnectOptions, Connecting, HostKeyCheck,
  KeepAlive, Prompt, Session, SessionInfo, Step,
};
pub use error::{KeyProblem, SshError, SshErrorCode};
pub use keys::{generate_key, parse_private_key, GeneratedKey, HostKey, HostKeyPin, KeyInfo, KeyType};
pub use quote::quote_posix;

/// What this side says it is on the wire: no version of a library.
pub const SSH_CLIENT_ID: &str = "SSH-2.0-SolidRT";

/// The port of an address without one (RFC 4253, 4.1).
pub const SSH_DEFAULT_PORT: u16 = 22;

/// The window of a channel: how much the server may send ahead of what the
/// app reads. OpenSSH's own size, 20 MB/s at a round trip of 100 ms.
pub const SSH_WINDOW_BYTES: u32 = 2 * 1024 * 1024;

/// The largest packet either side sends: what every server takes (RFC 4253,
/// 6.1).
pub const SSH_MAX_PACKET_BYTES: u32 = 32 * 1024;

/// Messages of a channel that wait for it to be read. Room for the window
/// adjusts and requests of a channel that is held; 80 bytes each, allocated
/// on use. The only one with a text of the server comes at most twice.
pub const SSH_CHANNEL_SLOTS: usize = 16384;

/// Unread window adjusts at which stdin waits. The other half of the slots
/// is for one stdin part and the other messages.
pub const SSH_ADJUST_BACKLOG: usize = SSH_CHANNEL_SLOTS / 2;

/// The parts a stdin write goes in: stdin can wait between them.
pub const SSH_STDIN_CHUNK_BYTES: usize = 256 * 1024;

/// How far a connection reads ahead while its write waits, beside a window
/// for each open channel: framing and control messages.
pub const SSH_AHEAD_BASE_BYTES: usize = 4 * 1024 * 1024;

/// How long a full stderr holds stdout back without a read, once in a
/// channel. Longer than a busy frame, short for a stdout that waits.
pub const SSH_STDERR_WAIT_MS: u64 = 2000;

/// The default time that a program waits for the ones killed before it, from
/// the kill on: a round trip and the end of a process on a slow server, short
/// for a server that does not kill.
pub const SSH_WAIT_FOR_KILLED_MS: u64 = 1000;

/// How long the channel of a killed program stays open for the server's
/// report of the end: time for a second SIGKILL, which goes out partway
/// (`channel::state::KILL_AGAIN_DIVISOR`), to reach a program that was not
/// ready for the first one. Short, since the channel takes a place at the
/// server.
pub const SSH_KILLED_LINGER_MS: u64 = 1000;

/// How long the server may take to open a channel, as long as to connect.
pub const SSH_OPEN_TIMEOUT_MS: u64 = 10_000;

/// The default time for connecting and logging in, without the time the
/// app's own functions take.
pub const SSH_CONNECT_TIMEOUT_MS: u64 = 10_000;

/// The default time without a byte from the server before it is asked for
/// one.
pub const SSH_KEEPALIVE_MS: u64 = 15_000;

/// The default count of such questions without an answer that end a
/// session: OpenSSH's.
pub const SSH_KEEPALIVE_MISSED: u32 = 3;

/// How long a closing session may take to tell the server so and to see it
/// close too: one round trip on a slow link.
pub const SSH_CLOSE_GRACE_MS: u64 = 250;

/// The `TERM` of a terminal without one of its own: what most terminals and
/// servers know.
pub const SSH_TERM: &str = "xterm-256color";

/// Where a connection through a server says that it comes from (RFC 4254,
/// 7.2). It is for the server's log, and no address of the device.
pub const SSH_ORIGIN: (&str, u16) = ("127.0.0.1", 0);

/// The default bound of unread stdout, and of unread stderr.
pub const SSH_UNREAD_MAX_BYTES: usize = 1024 * 1024;

/// The default bound of a command's collected output: the one of every
/// whole read.
pub const SSH_OUTPUT_MAX_BYTES: u64 = BODY_READ_MAX_BYTES;

/// The most of the server's banner that is kept: it is text for a person.
pub const SSH_BANNER_MAX_BYTES: usize = 16 * 1024;

/// The most characters of the server's own text an error message holds.
pub const SSH_MESSAGE_MAX_CHARS: usize = 512;

/// The longest private key text that is read. The largest key that is
/// allowed, RSA with `SSH_RSA_MAX_BITS`, has 6.4 KiB; the rest is for the text
/// around it.
pub const SSH_KEY_TEXT_MAX_BYTES: usize = 64 * 1024;

/// The most bits of an RSA key, of the user and of a server: what the `rsa`
/// crate under russh verifies. A signature with 8192 takes 80 ms on a
/// desktop, and one with 16384 half a second.
pub const SSH_RSA_MAX_BITS: usize = 8192;

/// The most bcrypt rounds of an encrypted OpenSSH key: 5.5 ms each on a
/// desktop. `ssh-keygen` writes 16 to 32.
pub const SSH_BCRYPT_MAX_ROUNDS: u32 = 1024;

/// The most PBKDF2 iterations of an encrypted PKCS#8 key. OpenSSL writes
/// 2048.
pub const SSH_PBKDF2_MAX_ITERATIONS: u32 = 10_000_000;

/// The most memory a passphrase may cost: scrypt in a PKCS#8 key, Argon2 in
/// a PPK one. PuTTY writes 8 MiB, OpenSSL 16 MiB.
pub const SSH_KDF_MAX_MEMORY_BYTES: u64 = 256 * 1024 * 1024;

/// The most Argon2 passes, however small the memory. PuTTY writes about 20.
pub const SSH_ARGON2_MAX_PASSES: u32 = 1000;

/// The most memory all Argon2 passes together go over: the memory times the
/// passes. 5 s on a desktop, as the most bcrypt rounds. PuTTY writes about
/// 170 MiB.
pub const SSH_ARGON2_MAX_WORK_BYTES: u64 = 6 * 1024 * 1024 * 1024;

/// The most lanes of scrypt and Argon2: each one is another pass over the
/// memory. OpenSSL and PuTTY write 1.
pub const SSH_KDF_MAX_PARALLELISM: u32 = 16;
