import "@stdlib/exotic-cells"

// The original spelling stays on the item. Only the lookup key is folded.
fun canonicalHandle(raw: cell): cell {
    var (s, exotic) = raw.beginParseSpecial();
    val bits = s.remainingBitsCount();
    assert (!exotic && bits >= 8 && bits <= 512 && bits % 8 == 0 && s.remainingRefsCount() == 0) throw 418;
    var b = beginCell();
    repeat (bits / 8) {
        val c = s.loadUint(8);
        val upper = c >= 65 && c <= 90;
        assert (upper || (c >= 97 && c <= 122) || (c >= 48 && c <= 57) || c == 95) throw 418;
        b.storeUint(upper ? c + 32 : c, 8);
    }
    return b.endCell();
}
