# Tutorial worn-weapon hint

[documented] [Issue #5291](https://github.com/LootJunkieAzza/NVForever/issues/5291)
records that the quest script checks the equipped weapon's condition below 25
percent before setting CGTutorial stage 218. The checked-in function catalogue
links [SetWeaponHealthPerc](https://geckwiki.com/index.php?title=SetWeaponHealthPerc)
and [GetWeaponHealthPerc](https://geckwiki.com/index.php?title=GetWeaponHealthPerc);
both operate on the equipped weapon and express health as a percentage.

[design] The tutorial walkthrough sets the weapon it actually equipped to
10 percent. This makes the worn-weapon hint reproducible when the inventory
already contains a healthier copy of the same pistol.
