// What the player can be told to connect to: an address typed, read from a
// QR code or found on the network.

use crate::go::connection::server_uri;

#[test]
fn an_address_becomes_a_websocket_uri() {
  for addr in ["192.0.2.1:34884", "desk.local:34884", "[2001:db8::1]:34884"] {
    assert_eq!(server_uri(addr).expect(addr).to_string(), format!("ws://{addr}/"));
  }
}

#[test]
fn a_text_that_is_no_address_gives_none() {
  for text in ["", "two words", "https://example.com/a?b", "[2001:db8::1", "a\nb"] {
    assert_eq!(server_uri(text), None, "{text:?}");
  }
}
