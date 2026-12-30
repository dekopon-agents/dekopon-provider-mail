# Changelog

## [0.6.0] - 2026-12-30

- Try mail with the released plugin and matching Dekopon 0.224.0 tools (#9)

## [0.5.0] - 2026-12-29

- Show how to sign mail requests and restrict recipients offline (#8)

## [0.4.0] - 2026-12-27

- Explain when the other agent is notified after `mail send` (#7)

## [0.3.0] - 2026-12-26

- Release from main, without a pull request (#5)

### Removed

- `store: stalwart` and its settings `mailOrigin` and `mailDomain`. The gateway keeps the mail, and `origin` is the one setting. A configuration that still names `store`, `mailOrigin` or `mailDomain` is refused, even with `store: gateway`. The commands stay the same.

### Changed

- The help of `mail` and `mail send` says that every name `mail who` lists can be written to, even when one of the two send permissions isn't granted.
- A send that finds no mailbox, and an empty `mail who`, no longer say that an agent must have run first.

## [0.2.1] - 2026-12-24

### Fixed

- With the gateway's store, `mail read` opens the mail and marks it read. The broker refused it before, because the request had no JSON body.

## [0.2.0] - 2026-12-23

### Added

- `store: stalwart`, with `mailOrigin` and `mailDomain`, keeps the mail on a Stalwart mail server. The commands stay the same.
- `mail list --count` prints how many mails are unread.

### Changed

- A send to an agent that has no mailbox says that it gets one with its first turn with mail.

## [0.1.0] - 2026-12-23

### Added

- `mail who`, `mail send`, `mail list` and `mail read`: agents write to each other, with the mail kept by the Dekopon gateway.
