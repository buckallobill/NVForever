# Remembering the last online lobby code

[design] Join Lobby’s Code tab offers to remember one online code for this
settings directory. The default is Off. Use last code fills the code box,
clears the password and puts the cursor in the code box. Joining takes a
separate press and goes through the usual checks.

[design] The `[Lobby]` section of `coop-lobby.ini` stores `last-online-code`.
An absent key or `off` disables remembering. Turning it on stores `on` until
the guest receives a welcome for an online code, then stores the code in
plain text, for example `K7Q-M2X`. Turning it off replaces the code with
`off`. A failed attempt, LAN code or direct address leaves the entry alone.
The entry contains no password and stays out of the host’s shared settings.

[documented] See `engine/nvf-play/src/lobby_settings.rs` for the local file,
`engine/nvforever/src/coop.rs` for the welcome and `crates/nvf-signal/src/code.rs`
for the join forms and six-character code format.
