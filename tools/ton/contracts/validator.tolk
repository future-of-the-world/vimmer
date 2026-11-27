import "@stdlib/exotic-cells"

// Sandbox profile: one ordinary byte-aligned payload, at most 16 records.
// Pairwise checks are intentionally bounded; this is not a mainnet mint limit.
const BAD_VMA = 410
const MAX_RECORDS = 16
const MAX_COORD = 2147483647

struct Stroke {
    x: int
    y: int
    axis: int
    len: int
}

fun varint(mutate s: slice): int {
    var n = 0;
    var shift = 0;
    // All legal anchored coordinate deltas and opcodes fit within 5 groups.
    while (shift <= 28) {
        assert (s.remainingBitsCount() >= 8) throw BAD_VMA;
        val b = s.loadUint(8);
        n |= (b & 127) << shift;
        if (b < 128) {
            assert (shift == 0 || b != 0) throw BAD_VMA;
            return n;
        }
        shift += 7;
    }
    throw BAD_VMA;
}

fun zigzag(n: int): int { return (n >> 1) ^ (-(n & 1)); }
fun Stroke.endX(self): int { return self.x + (self.axis == 1 ? 0 : self.len); }
fun Stroke.endY(self): int {
    return self.y + (self.axis == 0 ? 0 : self.axis == 3 ? -self.len : self.len);
}
fun Stroke.lineKey(self, x: int, y: int): int {
    return self.axis == 0 ? y : self.axis == 1 ? x : self.axis == 2 ? y-x : y+x;
}
fun Stroke.along(self, x: int, y: int): int { return self.axis == 1 ? y : x; }
fun Stroke.covers(self, x: int, y: int): bool {
    val d = self.along(x,y) - self.along(self.x,self.y);
    return self.lineKey(x,y) == self.lineKey(self.x,self.y) && d >= 0 && d <= self.len;
}

fun validateVma(payload: cell): uint256 {
    var (s, exotic) = payload.beginParseSpecial();
    assert (!exotic) throw BAD_VMA;
    assert (s.remainingRefsCount() == 0 && s.remainingBitsCount() % 8 == 0 && s.remainingBitsCount() > 32) throw BAD_VMA;
    val id = s.bitsHash();
    assert (s.loadUint(32) == 0x564d4101) throw BAD_VMA;
    var records: array<Stroke> = [];
    var x = 0; var y = 0;
    var touchesX = false; var touchesY = false;
    while (!s.isEmpty()) {
        assert (records.size() < MAX_RECORDS) throw BAD_VMA;
        x += zigzag(varint(mutate s)); y += zigzag(varint(mutate s));
        val op = varint(mutate s);
        val a = Stroke { x, y, axis: op == 0 ? 0 : (op-1)%4, len: op == 0 ? 0 : (op-1)/4+1 };
        val u = a.endX(); val v = a.endY();
        assert (x >= 0 && x <= MAX_COORD && y >= 0 && y <= MAX_COORD && u >= 0 && u <= MAX_COORD && v >= 0 && v <= MAX_COORD) throw BAD_VMA;
        touchesX = touchesX || x == 0 || u == 0;
        touchesY = touchesY || y == 0 || v == 0;
        if (records.size() > 0) {
            val b = records.last();
            assert (x > b.x || (x == b.x && (y > b.y || (y == b.y && (a.axis > b.axis || (a.axis == b.axis && a.len > b.len)))))) throw BAD_VMA;
        }
        var i = 0;
        repeat (records.size()) {
            val b = records.get(i);
            if (a.len == 0) {
                assert (!b.covers(x,y)) throw BAD_VMA;
            } else if (b.len == 0) {
                assert (!a.covers(b.x,b.y)) throw BAD_VMA;
            } else if (a.axis == b.axis) {
                // Starts are sorted: on any one line b starts no later than a.
                assert (!b.covers(x,y)) throw BAD_VMA;
            }
            i += 1;
        }
        records.push(a);
    }
    assert (touchesX && touchesY) throw BAD_VMA;
    return id;
}
