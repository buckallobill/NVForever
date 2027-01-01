# Native activation prompts in code mods

[design] The native reticle shows one local, display-only request per frame. The lowest load ordinal wins and repeated writes replace that owner’s previous request. The prompt uses existing action bindings, item figures and grey styling. Up to four extra rows grow upward. An action and note each allow 64 UTF-8 bytes and a name allows 96. Real secondary actions remain separate.

[design] Only a binding on the active device supplies a hint. A missing
binding shows `?)`. A replacement hidden by HUD Info, rollover locks,
Quick Loot or the target's enemy bar leaves the crosshair unchanged.
The same holds when any mod hides the prompt for the frame: hiding wins over
replacing, whichever mod asks first.

[design] API 0.4 stages requests in the calling instance’s transaction.
An uncaught Luau error discards the callback’s pending prompt. The host
does the same when a registered function returns an error or a value
that does not match its signature. Earlier successful requests stand.
Unload and session changes retire the owner’s requests.

[design] The HUD takes the last committed request per owner after the
script steps, resolving hints against the active input registry then.
Audio callbacks and requests after collection cannot queue a prompt for
the next frame. On the tile HUD a visible replacement takes over the
native prompt and crosshair until it expires. While the replacement is
visible, neither the hidden campfire action nor a mod’s hidden second
action takes Ready Item.
