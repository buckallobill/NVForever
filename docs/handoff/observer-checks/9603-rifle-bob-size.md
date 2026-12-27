# How far does a rifle bob in first person, against the 9mm Pistol?

Priority: P3
Needs: any save in Goodsprings with the Varmint Rifle (`WeapNVVarmintRifle`, 0x0007EA24) and
the 9mm Pistol (`WeapNV9mmPistol`, 0x000E3778), unmodded; a person at the keyboard; video at
60 fps or more, the higher the resolution the better
Spec: #9603, docs/design/player-body.md §1.4a (the plain bob), docs/spec-notes/animation.md §9.5

In the original the Varmint Rifle, the 9mm Pistol and raised fists all dip once a footstep
[observed: videos of 2026-11-28, animation.md §9.5]. Only the rate was read from them for the
rifle, not the size. The pistol's size on screen is in #5011.

Ours: with Weapon Inertia off a rifle and fists bob by code as far as our pistol does from
its clips: 0.90 units from side to side and 0.43 up and down walking, 0.58 and 0.80 running
[design]. Down the sights it is 20 % of that and sneaking 60 % [design].

In the original, in first person on the flat road through Goodsprings, for each of the
Varmint Rifle, the 9mm Pistol and raised fists: walk forward for 5 s, run forward for 5 s,
sneak forward for 5 s, then walk forward aiming down the sights for 5 s (not the fists). Keep
the mouse still. Report for each, over steady steps:

- how far a fixed point of the weapon (the front sight, a knuckle) moves on screen, from side
  to side and from top to bottom, in pixels, with the frame's size;
- whether the weapon is lowest at the footstep's sound;
- whether the rifle and the fists move more, less or as far as the pistol.
