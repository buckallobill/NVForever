# When does a scope's picture come up after Block, and does the zoom go on behind it?

Priority: P3
Needs: a person watching, or a recording at 60 fps or more; any save with a scoped gun
Spec: #6972, [weapon-scopes.md](../../spec-notes/weapon-scopes.md) §2

Ours: the scope's picture (the WEAP MOD3 overlay: reticle, vignette) comes up on the
first frame Block is held with the gun drawn and ready, in first person; the zoom to the
weapon's Sight FOV (0.25 s, eased) runs behind it [hypothesis]. Before #6972 the picture
came up only once the zoom was full. A 3D scope's lens (NVForever's own test feature)
still waits for the full zoom [design].

1. First person, Sniper Rifle (`player.additem 00004353 1`, equip, draw). Press and hold
   Block. Say whether the picture shows at once, partway through the zoom, or only after
   the view has finished zooming. A recording: count the frames from the first frame the
   view moves to the first frame of the picture.
2. With the picture up, say whether the world seen through it is still zooming in for a
   moment (things in the reticle grow), or already still.
3. Let go of Block: whether the picture goes at once, and whether the view then zooms out
   (or snaps back).
4. Repeat 1 with a scoped Hunting Rifle or Ratslayer, to see the
   timing does not depend on the weapon's Sight FOV.
5. Third person with the same gun: whether any picture shows at all.
