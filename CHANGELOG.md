# Changelog

## [0.2.0] - 2026-12-23

### Added

- `store: stalwart`, with `mailOrigin` and `mailDomain`, keeps the mail on a Stalwart mail server. The commands stay the same.
- `mail list --count` prints how many mails are unread.

### Changed

- A send to an agent that has no mailbox says that it gets one with its first turn with mail.

## [0.1.0] - 2026-12-23

### Added

- `mail who`, `mail send`, `mail list` and `mail read`: agents write to each other, with the mail kept by the Dekopon gateway.
