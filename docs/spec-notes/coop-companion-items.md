# Co-op companion dialogue items

[design] With companion items negotiated, a guest sends its spendable counts (up to
800 positive kinds) before a pick. As in Party requests, live units are left out.
The host runs the line with those items and returns the changes privately,
outside shared rewards. A pick stopped by the command rate limit or refused
without changes gets an empty final part. If an
introduction or result already changed items, return those changes even on
refusal, including in a direct Party pick. Older links keep their old line.
The public answer cannot settle a payment.

[design] Allow one pick at a time. A local send refusal cancels it. After the
Party wait (eight real seconds), allow a fresh pick without resending anything.
Only a matching final ends the current wait. Late changes still apply in order.
Warn once when the wait expires, even without a new pick. If the stream refuses
a guest part, stop sending that pick. On the host keep only the unsent changes
for the next pump. Refuse another line from that guest while changes are queued.
Never repeat a script or a part already accepted by the stream.
Discard queued changes when the guest leaves or restarts. Another game in
the same slot can reuse a pick number.

[design] Set aside the host's equipment locks with its inventory. When applying
changes, report only units actually removed. Warn the guest if a companion
payment falls short. The hire and any rewards still stand.

[design] Consecutive picks mean the earlier reply finished. Skip a number after
a timeout. Across a gap the host withholds the earlier cost from fresh counts
until the item is absent from a snapshot below the cap. A smaller stack can
mean an unrelated spend. This can hide paid or replaced units. The hold is
for companion picks in this session only. Party requests and other spending
can still race a payment. There is no recovery across stream resets or departure.
