# Temporary variables set at the main menu (#9324)

An `NVFOREVER_HOME` for `jip-temporary-variables-save` and `jip-temporary-variables-load`:
one plugin of our own [design] whose quest sets a `*` auxiliary variable and a `*` RefMap on
the player in the start menu's first frames, before a save is read. Nothing is copied from the
game or a mod. The runner builds the plugin from its text (`tools/smoke/smoke/esp.py`).
