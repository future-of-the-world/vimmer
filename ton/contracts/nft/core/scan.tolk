import "@stdlib/gas-payments"
import "../validator"

// Match the browser's canonical VMA budgets, not the legacy Check service.
const CANVAS_BYTES = 262144
const CANVAS_STROKES = 8192
// A page is transport framing only. Each is a full 192-cell snake except
// the last. A varint may straddle either kind of boundary.
const PAGE_BYTES = 24384

// When a whole record fits in this cell, avoid checking the chain at
// each byte. Retain the same minimal representation and u32 checks.
fun localVarint(mutate s:slice):int {
    var b = s.loadUint(8);
    if (b < 128) { return b; }
    var n = b & 127;
    var shift = 7;
    while (true) {
        b = s.loadUint(8);
        assert (shift < 28 || b < 16) throw BAD_VMA;
        n |= (b & 127) << shift;
        if (b < 128) {
            assert (b != 0) throw BAD_VMA;
            return n;
        }
        shift += 7;
    }
    throw BAD_VMA;
}

fun nextVarint(mutate s:slice, mutate page:uint16, pages:map<uint16,cell>): int {
    var n = 0;
    var shift = 0;
    while (shift <= 28) {
        if (s.isEmpty()) {
            page += 1;
            s = pages.mustGet(page,BAD_VMA).beginParse();
        }
        val b = byte(mutate s);
        assert (shift != 28 || b < 16) throw BAD_VMA;
        n |= (b & 127) << shift;
        if (b < 128) {
            assert (shift == 0 || b != 0) throw BAD_VMA;
            return n;
        }
        shift += 7;
    }
    throw BAD_VMA;
}

struct CanvasScan {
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
    workLeft: uint32
    page: uint16
}

fun startCanvasScan(payload: cell, size: int): CanvasScan {
    var s = payload.beginParse();
    var header = 0;
    repeat (4) { header = (header << 8) + byte(mutate s); }
    assert (header == 0x564d4101) throw BAD_VMA;
    return {cursor: beginCell().storeSlice(s).endCell(), ends: [], extra: [], x:0, y:0, count:0,
        previous:-1, lastDot:-1, touchesX:false, touchesY:false,
        dotPending:false, dotAfter:0, workLeft:size, page:0};
}

fun CanvasScan.advance(mutate self, pages:map<uint16,cell>, total:int): bool {
    var s = self.cursor.beginParse();
    var (ends,extra,x,y,count,previous,lastDot,touchesX,touchesY,dotPending,dotAfter,workLeft) =
        (self.ends,self.extra,self.x,self.y,self.count,self.previous,self.lastDot,self.touchesX,self.touchesY,
         self.dotPending,self.dotAfter,self.workLeft);
    var page = self.page;
    // Leave headroom for the last record, checkpoint and outbound action.
    while (getGasConsumedAtTheMoment() < 760000) {
        if (dotPending) {
            val e = extra.findKeyGreater(dotAfter);
            if (!e.isFound) {
                dotPending = false;
            } else {
                assert (workLeft > 0) throw BAD_VMA;
                workLeft -= 1;
                dotAfter = e.getKey();
                assert (!dotOnLine(ends,x,y,dotAfter)) throw BAD_VMA;
            }
            continue;
        }
        if (s.isEmpty()) {
            if (page+1 == total) { break; }
            page += 1;
            s = pages.mustGet(page,BAD_VMA).beginParse();
        }
        count += 1;
        assert (count <= CANVAS_STROKES) throw BAD_VMA;
        var sx: int; var sy: int; var dx: int; var dy: int;
        if (s.remainingBitsCount() >= 32 && (s.preloadUint(32) & 0x80808080) == 0) {
            sx = s.loadUint(8); sy = s.loadUint(8); dx = s.loadUint(8); dy = s.loadUint(8);
        } else if (s.remainingBitsCount() >= 160) {
            sx = localVarint(mutate s); sy = localVarint(mutate s);
            dx = localVarint(mutate s); dy = localVarint(mutate s);
        } else {
            sx = nextVarint(mutate s,mutate page,pages); sy = nextVarint(mutate s,mutate page,pages);
            dx = nextVarint(mutate s,mutate page,pages); dy = nextVarint(mutate s,mutate page,pages);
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
            if (!ends.isEmpty()) {
                assert (!dotOnLine(ends,x,y,HORIZONTAL) && !dotOnLine(ends,x,y,VERTICAL) &&
                        !dotOnLine(ends,x,y,FALLING) && !dotOnLine(ends,x,y,RISING)) throw BAD_VMA;
            }
            // A later stroke can cover this dot only if it starts here.
            lastDot = pos;
            dotPending = !extra.isEmpty();
            dotAfter = 0;
        }
    }
    if (s.isEmpty() && page+1 == total && !dotPending) {
        assert (touchesX && touchesY) throw BAD_VMA;
        return true;
    }
    self = {cursor: beginCell().storeSlice(s).endCell(), ends,extra,x,y,count,previous,lastDot,touchesX,touchesY,
        dotPending,dotAfter,workLeft,page};
    return false;
}
