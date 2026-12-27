# SSH test keys

Private keys in every format `forge::ssh` reads, for `tests/ssh`.
They are for tests only: no host or account uses one. The passphrase of each
encrypted key is `right`; the PPK files have `123`.

| File | Made with |
|---|---|
| `ed25519`, `ed25519_enc` | `ssh-keygen -t ed25519`, then `ssh-keygen -p -a 1` |
| `ed25519_pkcs8` | `ssh-keygen -t ed25519 -m PKCS8` |
| `ecdsa_pkcs8` | `openssl genpkey -algorithm EC -pkeyopt ec_paramgen_curve:P-256` |
| `ecdsa_pkcs8_pbkdf2` | `openssl pkcs8 -topk8 -v2 aes-256-cbc -iter 2` |
| `ecdsa_pkcs8_scrypt` | `openssl pkcs8 -topk8 -v2 aes-256-cbc -scrypt -scrypt_N 2 -scrypt_r 1 -scrypt_p 1` |
| `ecdsa_pkcs8_sha1` | `openssl pkcs8 -topk8 -v2 aes-256-cbc -v2prf hmacWithSHA1` |
| `ecdsa_pkcs8_pbes1` | `openssl pkcs8 -topk8 -v1 PBE-SHA1-3DES` |
| `ecdsa_sec1`, `ecdsa_sec1_enc` | `openssl ec`, `openssl ec -aes-128-cbc` |
| `rsa_pkcs1`, `rsa_pkcs1_enc` | `ssh-keygen -t rsa -b 2048 -m PEM`, then `ssh-keygen -p -m PEM` |
| `rsa_8192`, `rsa_8200` | `ssh-keygen -t rsa -b 8192`, and with 8200, one byte over the most that is allowed |
| `rsa_pkcs1_aes256` | `openssl rsa -traditional -aes-256-cbc` |
| `ed25519_ppk3`, `ed25519_ppk3_enc`, `rsa_ppk2_enc`, `dsa_ppk3` | The PuTTY test keys of the `ssh-key` crate (Apache-2.0 or MIT) |
