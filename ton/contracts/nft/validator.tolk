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
fun checkChain(root: cell): (uint256, int) {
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
    return (digest(chunks), total / 8);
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
const VERTICAL = MAX_COORD + 1
const HORIZONTAL = (1 << 32) + MAX_COORD
const FALLING = HORIZONTAL - 1
const RISING = HORIZONTAL + 1

fun direction(dx: int, dy: int): uint63 {
    if (dx == 0) { return VERTICAL; }
    if (dy == 0) { return HORIZONTAL; }
    var n = dx;
    var m = dy < 0 ? -dy : dy;
    if (n == m) { return dy < 0 ? FALLING : RISING; }
    while (m != 0) {
        val remainder = n % m;
        n = m;
        m = remainder;
    }
    return ((dx / n) << 32) | (dy / n + MAX_COORD);
}

fun lineKey(x: int, y: int, dir: uint63): uint127 {
    val dx = dir >> 32;
    val dy = (dir & 0xffffffff) - MAX_COORD;
    return (dir << 64) | ((dx*y - dy*x) + (1 << 63));
}

fun dotOnLine(ends: map<uint127, uint31>, x: int, y: int, dir: uint63): bool {
    val end = ends.get(lineKey(x,y,dir));
    return end.isFound && end.loadValue() >= (dir == VERTICAL ? y : x);
}

// Only authenticated self-messages carry checkpoints. A batch charges one
// unit for each record or extra direction tested, even across a single dot.
const BATCH = 24
struct Scan {
    cursor: cell
    ends: map<uint127, uint31>
    extra: map<uint63, bool>
    x: uint31
    y: uint31
    count: uint16
    previous: int126
    lastDot: int64
    touchesX: bool
    touchesY: bool
    dotPending: bool
    dotAfter: uint63
    workLeft: uint16
}

fun startScan(payload: cell, size: int): Scan {
    var s = payload.beginParse();
    var header = 0;
    repeat (4) { header = (header << 8) + byte(mutate s); }
    assert (header == 0x564d4101) throw BAD_VMA;
    return {cursor: beginCell().storeSlice(s).endCell(), ends: [], extra: [], x:0, y:0, count:0,
        previous:-1, lastDot:-1, touchesX:false, touchesY:false,
        dotPending:false, dotAfter:0, workLeft:size};
}

fun Scan.advance(mutate self): bool {
    var s = self.cursor.beginParse();
    var (ends,extra,x,y,count,previous,lastDot,touchesX,touchesY,dotPending,dotAfter,workLeft) =
        (self.ends,self.extra,self.x,self.y,self.count,self.previous,self.lastDot,self.touchesX,self.touchesY,
         self.dotPending,self.dotAfter,self.workLeft);
    var work = BATCH;
    while (work > 0) {
        if (dotPending) {
            val e = extra.findKeyGreater(dotAfter);
            if (!e.isFound) {
                dotPending = false;
            } else {
                assert (workLeft > 0) throw BAD_VMA;
                workLeft -= 1;
                work -= 1;
                dotAfter = e.getKey();
                assert (!dotOnLine(ends,x,y,dotAfter)) throw BAD_VMA;
            }
            continue;
        }
        if (s.isEmpty()) { break; }
        work -= 1;
        count += 1;
        assert (count <= MAX_RECORDS) throw BAD_VMA;
        var sx: int; var sy: int; var dx: int; var dy: int;
        if (s.remainingBitsCount() >= 32 && (s.preloadUint(32) & 0x80808080) == 0) {
            sx = s.loadUint(8); sy = s.loadUint(8); dx = s.loadUint(8); dy = s.loadUint(8);
        } else {
            sx = varint(mutate s); sy = varint(mutate s); dx = varint(mutate s); dy = varint(mutate s);
        }
        x += zigzag(sx); y += zigzag(sy);
        dx = zigzag(dx); dy = zigzag(dy);
        val u = x + dx;
        val v = y + dy;
        assert (dx > 0 || (dx == 0 && dy >= 0)) throw BAD_VMA;
        assert (x >= 0 && x <= MAX_COORD && y >= 0 && y <= MAX_COORD &&
                u <= MAX_COORD && v >= 0 && v <= MAX_COORD) throw BAD_VMA;
        touchesX = touchesX || x == 0;
        touchesY = touchesY || y == 0 || v == 0;
        val pos = (x << 31) | y;
        // Match Rust's lexicographic (start x, start y, dx, dy) ordering.
        val order = (pos << 63) | (dx << 32) | (dy + MAX_COORD);
        assert (order > previous && pos != lastDot) throw BAD_VMA;
        previous = order;
        if (dx != 0 || dy != 0) {
            val dir = direction(dx,dy);
            val isExtra = dir != HORIZONTAL && dir != VERTICAL && dir != FALLING && dir != RISING;
            if (isExtra) { extra.addIfNotExists(dir,true); }
            val t = dir == VERTICAL ? y : x;
            val prev = ends.setAndGetPrevious(lineKey(x,y,dir), dir == VERTICAL ? v : u);
            assert (!prev.isFound || prev.loadValue() < t) throw BAD_VMA;
        } else {
            assert (!dotOnLine(ends,x,y,HORIZONTAL) && !dotOnLine(ends,x,y,VERTICAL) &&
                    !dotOnLine(ends,x,y,FALLING) && !dotOnLine(ends,x,y,RISING)) throw BAD_VMA;
            // A later stroke can cover this dot only if it starts here.
            lastDot = pos;
            dotPending = !extra.isEmpty();
            dotAfter = 0;
        }
    }
    if (s.isEmpty() && !dotPending) {
        assert (touchesX && touchesY) throw BAD_VMA;
        return true;
    }
    self = {cursor: beginCell().storeSlice(s).endCell(), ends,extra,x,y,count,previous,lastDot,touchesX,touchesY,
        dotPending,dotAfter,workLeft};
    return false;
}

fun validateVma(payload: cell): uint256 {
    val (id, size) = checkChain(payload);
    var scan = startScan(payload,size);
    while (!scan.advance()) {}
    return id;
}
