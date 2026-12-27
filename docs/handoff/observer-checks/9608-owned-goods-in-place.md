# Does a merchant sell from a container it owns that was never moved?

Priority: P2
Needs: Old World Blues and any save that can `coc`; xNVSE and JIP LN for the counts, JohnnyGuitar for 3c and 3d (without them a person reads the list and takes screenshots). Parts 1 to 3 have no walking and no conversation, so they can be tried unattended.
Spec: #9608, #6193; [barter-menu.md](../../spec-notes/barter-menu.md) §5.2

NVForever now: a container the merchant owns and that is still where the plugin placed it is sold from only when the CONT record of the merchant's own container lists no items and the owned container's base has the Respawns flag (`menu::model::owned_stock`) [hypothesis]. So the Sink Central Intelligence Unit sells its owned container's goods, and Blake's stand boxes stay theft-only. The two conditions are what tells these two apart in the data; no capture has shown that the original uses either. This check also answers question 3 of 6167-allow-sell-containers.

| | merchant | its merchant container | the container it owns in place |
|---|---|---|---|
| Blake, Crimson Caravan Company | `NVBlakeREF` 0x000F1866 | 0x000FD56D (record lists goods) | 0x001628AD (`LootAmmoBox10mm`), one of five |
| Sink CIU, `NVDLC03TheSink` | 0x0100F06C | 0x0101543B (`Footlocker01Empty`, lists none) | 0x0100E30D (Respawns) |

The 0x01 at the front of the Sink's FormIDs is Old World Blues' own numbering: put its load-order index there.

**Counting.** The test item is the Stimpak, 0x00015169. "Listed" is the number of Stimpaks on the merchant's side of the barter menu: open it with `<merchant>.ShowBarterMenu`, read the rows with `GetMenuItemListRefs 1 1` and `GetRefCount` (as #3350's captures did), close it. Reload the save before each part.

In the original:

1. **Blake.** Read Listed (a). Add 7 Stimpaks to his box 0x001628AD, open the menu again, read Listed (b). Then add 11 to his merchant container 0x000FD56D and read Listed (c).
   - (c) is the control: it must be 11 above (b). If it is not, he does not sell Stimpaks; pick another item and start again.
   - (b) 7 above (a): the box is sold from. (b) equal to (a): it is not.
2. **The Sink CIU.** The same with 0x0100E30D (7) and then 0x0101543B (11). Before adding anything, also note whether the list holds the goods already in 0x0100E30D.
3. **Only if 1 says no and 2 says yes: what is the difference?** One change at a time, reloading between them, and Listed before and after adding 7 to the owned container:
   - a. The Sink CIU with a stocked merchant container: `SetMerchantContainer` to 0x000FD56D. Goods gone from the list: the merchant container's contents matter, as in NVForever.
   - b. Blake with an empty one: `SetMerchantContainer` to 0x0101543B. His box now sold from: the same answer from the other side.
   - c. The Sink CIU with `SetContainerRespawns 0` on the base 0x0100E30E. Goods gone: the Respawns flag matters.
   - d. Read `GetContainerRespawns` and `IsPersistent` for Blake's five boxes and for 0x0100E30D, for a difference not thought of here.
4. **Restock.** In The Sink, `RemoveAllItems` on 0x0100E30D, then see when its goods are back: (a) after staying inside across a Sunday and a Wednesday midnight; (b) from empty again, after more than 72 hours outside. NVForever: at (b) only [hypothesis].

What each result changes:

- 1 yes, 2 yes: every container a merchant owns in its cell is sold from. Both conditions go, and Blake sells his boxes.
- 1 no, 2 yes: the rule stays, corrected by 3.
- 1 no, 2 no: the original does not sell the Sink's goods either. #9608's case comes out again.
- 1 yes, 2 no: neither rule fits; note everything read.
- 4 back at (a): owned goods restock on the merchants' days, and `World::restocks` has to take them in.

Report every Listed figure, the readings of 3d, and the game, xNVSE and JIP LN versions.
