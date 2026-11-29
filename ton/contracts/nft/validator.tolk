import "@stdlib/exotic-cells"

// Sandbox work budgets, independent of the VMA file format.
const BAD_VMA = 410
const MAX_BYTES = 8192
const MAX_CELLS = 66
const MAX_RECORDS = 1024
const MAX_COORD = 2147483647

// EXPLODEVAR pushes the slices in tuple order followed by their actual count.
// HASHEXT hashes their concatenated data bits, not cell hashes or references.
fun digest(chunks: array<slice>): uint256 asm "66 PUSHINT" "EXPLODEVAR" "HASHEXT_SHA256"
fun checkChain(root: cell): uint256 {
    var c = root;
    var chunks: array<slice> = [];
    var total = 0;
    while (true) {
        var (s, exotic) = c.beginParseSpecial();
        val bits = s.remainingBitsCount();
        total += bits;
        assert (!exotic && bits > 0 && bits % 8 == 0 && total <= MAX_BYTES*8 && chunks.size() < MAX_CELLS) throw BAD_VMA;
        chunks.push(s.loadBits(bits));
        val refs = s.remainingRefsCount();
        if (refs == 0) { break; }
        assert (refs == 1) throw BAD_VMA;
        c = s.loadRef();
    }
    return digest(chunks);
}

fun byte(mutate s: slice): int {
    if (s.remainingBitsCount() == 0) {
        assert (s.remainingRefsCount() == 1) throw BAD_VMA;
        s = s.loadRef().beginParse();
    }
    return s.loadUint(8);
}
fun varint(mutate s: slice): int {
    var n = 0;
    var shift = 0;
    while (shift <= 28) {
        val b = byte(mutate s);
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
fun lineKey(x: int, y: int, axis: int): uint35 {
    val b = axis == 0 ? y : axis == 1 ? x : axis == 2 ? y-x : y+x;
    return ((b + MAX_COORD) << 2) + axis;
}

// A checkpoint travels only in authenticated self-messages. Each transaction
// checks at most 24 records; no unverified checkpoint is accepted from a wallet.
const BATCH = 24
struct Scan {
    cursor: cell
    ends: map<uint35, uint31>
    x: uint31
    y: uint31
    count: uint16
    previous: int96
    lastDot: int64
    touchesX: bool
    touchesY: bool
}
fun startScan(payload: cell): Scan {
    var s = payload.beginParse();
    var header = 0;
    repeat (4) { header = (header << 8) + byte(mutate s); }
    assert (header == 0x564d4101) throw BAD_VMA;
    return {cursor: beginCell().storeSlice(s).endCell(), ends: [], x:0, y:0, count:0,
        previous:-1, lastDot:-1, touchesX:false, touchesY:false};
}
fun Scan.advance(mutate self): bool {
    var s = self.cursor.beginParse();
    var (ends,x,y,count,previous,lastDot,touchesX,touchesY) =
        (self.ends,self.x,self.y,self.count,self.previous,self.lastDot,self.touchesX,self.touchesY);
    val stop = count + BATCH;
    while (!s.isEmpty() && count < stop) {
        count += 1;
        assert (count <= MAX_RECORDS) throw BAD_VMA;
        var dx: int; var dy: int; var op: int;
        if (s.remainingBitsCount() >= 24 && (s.preloadUint(24) & 0x808080) == 0) {
            dx = s.loadUint(8); dy = s.loadUint(8); op = s.loadUint(8);
        } else {
            dx = varint(mutate s); dy = varint(mutate s); op = varint(mutate s);
        }
        x += zigzag(dx); y += zigzag(dy);
        val axis = op == 0 ? 0 : (op-1) % 4;
        val len = op == 0 ? 0 : (op-1)/4+1;
        val u = x + (axis == 1 ? 0 : len);
        val v = y + (axis == 0 ? 0 : axis == 3 ? -len : len);
        assert (x >= 0 && x <= MAX_COORD && y >= 0 && y <= MAX_COORD && u >= 0 && u <= MAX_COORD && v >= 0 && v <= MAX_COORD) throw BAD_VMA;
        touchesX = touchesX || x == 0;
        touchesY = touchesY || y == 0 || v == 0;
        val pos = (x << 31) | y;
        val order = (((pos << 2) | axis) << 31) | len;
        assert (order > previous && pos != lastDot) throw BAD_VMA;
        previous = order;
        // Sorted starts also increase along each supporting line. Its most
        // recent endpoint is enough to detect a touch, overlap or covered dot.
        if (len != 0) {
            val t = axis == 1 ? y : x;
            val prev = ends.setAndGetPrevious(lineKey(x,y,axis), t+len);
            assert (!prev.isFound || prev.loadValue() < t) throw BAD_VMA;
        } else {
            var a = 0;
            repeat (4) {
                val prev = ends.get(lineKey(x,y,a));
                assert (!prev.isFound || prev.loadValue() < (a == 1 ? y : x)) throw BAD_VMA;
                a += 1;
            }
            // A later stroke can cover this dot only if it starts here.
            lastDot = pos;
        }
    }
    if (s.isEmpty()) {
        assert (touchesX && touchesY) throw BAD_VMA;
        return true;
    }
    self = {cursor: beginCell().storeSlice(s).endCell(), ends,x,y,count,previous,lastDot,touchesX,touchesY};
    return false;
}

fun validateVma(payload: cell): uint256 {
    val id = checkChain(payload);
    var scan = startScan(payload);
    while (!scan.advance()) {}
    return id;
}
