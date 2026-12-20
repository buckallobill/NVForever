# What does the original do when a talking activator's talking actor is dead?

Priority: P2
Needs: a save at the Tops with Yes Man's body (`VMQTopsYesManREF`) killed, then on to the dam with
No Gods, No Masters (`VHDIndependentBattle`) at stage 10; a person at the keyboard; screenshots.
Spec: #5689, docs/spec-notes/talking-activators.md §2 ("Who speaks").

NVForever now says the dead actor's lines through the activator when a script's
`StartConversation player` finds no line of the activator's own [design]: Hoover Dam's control
panel (`VHDControlPanelTalkActivator`) speaks for Yes Man's body, which stage 10 gives
it (`SetTalkingActivatorActor`), and a dead body left the panel with no line and the quest at
stage 10 (a 0.9.0 report). The panel's script (after "Install the override chip")
tests no `GetDead`. The repo's note says a dead actor counts as none because "the scripts test
GetDead before setting it" [hypothesis].

What the data says [observed: the compiled scripts of the load order, read with `fnvtool script
decompile`]: the support quest's script (`YesManQuestScript`, the script of `VMQYesManSupport`)
resurrects a dead body only while `VMQYesMan01` is not running, or while its objective 70 (the
upload) is not done; once the upload is done and the player is out of the Tops, the same script
disables the body and stops `VMQYesManSupport`. So nothing in the data resurrects a body that
is dead at the dam (stage 10 of `VHDIndependentBattle` names the body as the panel's actor
anyway), and the panel's script tests no `GetDead`. Whether the original lets a dead or
disabled body speak through the panel, or the panel stays silent, is not in the data.

In the original: kill Yes Man's body at the Tops, go to the dam with `VHDIndependentBattle` at
stage 10, and press the panel, then "Install the override chip". Report whether Yes Man speaks
(his Say Once greeting for the Securitron-army route or the generators route, then the choices that set stage 20 or 25), the
panel stays silent, or his support quest (`VMQYesManSupport`) resurrects him
first (try it near him and far from him).
