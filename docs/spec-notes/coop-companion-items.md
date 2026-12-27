# Co-op companion dialogue items

[design] With companion items negotiated, a guest sends its current counts (up to
800 positive kinds) before a pick. The host runs the line with those items and
returns the changes privately, outside shared rewards. A pick stopped by the
command rate limit or refused without changes gets an empty final part. If an
introduction already changed items, return those changes even on refusal. Older
links keep their old line. The public answer cannot settle a payment.

[design] Allow one pick at a time. A local send refusal cancels it. After the
Party wait (eight real seconds), allow a fresh pick without resending anything.
Only a matching final ends the current wait. Late changes still apply in order.
If the stream refuses a part, stop sending that pick or reply at the gap.

[design] Consecutive picks mean the earlier reply finished. Skip a number after
a timeout. Across a gap the host withholds the earlier cost from fresh counts
until it sees the decrease. This can undercount a stack replenished before the
host sees the payment. The hold is for companion picks in this session only.
It cannot recover lost changes or undo a line that already ran.
