import "@stdlib/gas-payments"
import "../validator"

// Match the browser's canonical VMA budgets, not the legacy Check service.
const CANVAS_BYTES = 262144
const CANVAS_STROKES = 8192

const AXES = 1
const DOTS = 2
const SHORT = 4
const SEPARATE = 8
const HAS_VECTORS = 16
const MAX_WORK = CANVAS_STROKES * 20 + 4

fun nextVarint(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>): int {
    // A u32 fits in five bytes. Keep repeated extended row coordinates
    // on the local slice; only the last four bytes need boundary checks.
    if (s.remainingBitsCount() >= 40) {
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
    }
    var n = 0;
    var shift = 0;
    while (shift <= 28) {
        if (s.isEmpty()) {
            leaf += 1;
            s = leaves.mustGet(leaf, BAD_VMA).beginParse();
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

// A field group is at most 125 bits. Only the very last cell may be
// short; one transition suffices even at a leaf boundary.
fun part(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>, n: int): int {
    if (n == 0) {
        return 0;
    }
    val k = s.remainingBitsCount();
    if (k >= n) {
        return s.loadUint(n);
    }
    val head = k == 0 ? 0 : s.loadUint(k);
    if (s.isEmpty()) {
        leaf += 1;
        s = leaves.mustGet(leaf, BAD_VMA).beginParse();
    } else {
        s = s.loadRef().beginParse();
    }
    return (head<<(n-k))|s.loadUint(n-k);
}

fun bits(n: int): int asm "UBITSIZE"
fun bytesFor(n: int): int {
    val z = (n<<1)^(n>>255);
    return 1+(bits(z>>7)+6)/7;
}
fun stepCost(b: int, a: int): int {
    return bytesFor((a>>31)-(b>>31))+bytesFor((a&MAX_COORD)-(b&MAX_COORD));
}

// Rows arrive in Y order but the work bound charges signed offsets in
// X order. Inserting a start splits the edge to its successor. At a shared
// start the additional offset is zero in both components.
// Positions below 2^62, direction flags above 2^63.
fun addCost(mutate known: map<uint64, bool>, x: int, y: int, u: int, v: int): int {
    val p = (x<<31)|y;
    val geometry = bytesFor(u)+bytesFor(v);
    if (known.exists(p)) {
        return geometry+2;
    }
    val prior = known.findKeyLess(p);
    val next = known.findKeyGreater(p);
    val prev: int = prior.isFound ? prior.getKey() as int : 0;
    var cost = geometry+stepCost(prev, p);
    if (next.isFound && next.getKey()<(1<<62)) {
        cost += stepCost(p, next.getKey())-stepCost(prev, next.getKey());
    }
    known.set(p, true);
    return cost;
}

// Four references at most, including the saved partial slice. All state
// is local to this validator; the item retains only the original bytes.
struct CanvasScan {
    dotBudget: uint32
    cursor: cell
    ends: map<uint158, uint31>
    extra: map<uint125, bool>
    known: map<uint64, bool>
    x: uint31
    y: uint31
    count: uint16
    workLeft: uint32
    leaf: uint16
    touchesX: bool
    touchesY: bool
    flags: uint5
    remain: uint16
    widths: uint24
    used: uint125
    prev: int126
    separated: bool
    allAxes: bool
    seenDot: bool
    firstX: uint31
    firstLen: uint31
    started: bool
    dotPending: bool
    dotAfter: uint125
}

// Sorted by supporting line then interval start. Earlier intervals on
// the same line cannot overlap, so the predecessor is sufficient.
fun covers(ends: map<uint158, uint31>, x: int, y: int, dir: uint63): bool {
    val key = lineKey(x, y, dir);
    val t = dir == VERTICAL ? y : x;
    val last = ends.findKeyLessOrEqual((key<<31)|t);
    return last.isFound && (last.getKey()>>31) == key && last.loadValue() >= t;
}

fun startCanvasScan(payload: cell, size: int): CanvasScan {
    var s = payload.beginParse();
    assert (s.loadUint(32) == 0x564d4102) throw BAD_VMA;
    var flags = 0;
    var remaining = 0;
    var widths = 0;
    if (s.remainingBitsCount() >= 8 && s.preloadUint(8) == 254) {
        s.skipBits(8);
        // The prefix always fits in the first full cell of a multi-cell stream.
        var leaf: uint16 = 0;
        val code = nextVarint(mutate s, mutate leaf, []);
        remaining = (code>>4)+1;
        flags = (code&15)|HAS_VECTORS;
        assert (remaining <= CANVAS_STROKES) throw BAD_VMA;
        if ((flags&SHORT) != 0) {
            widths = (4<<16)|(5<<11)|(2<<6)|5;
        } else {
            widths = s.loadUint(24);
            assert (widths>0 && widths<(1<<21) && (widths&63) <= 32) throw BAD_VMA;
        }
    }
    val stride = (widths>>16)+((widths>>11)&31)+((widths>>6)&31)+(widths&63);
    assert (remaining*stride <= (size-4)*8) throw BAD_VMA;
    return {dotBudget: 4, cursor: beginCell().storeSlice(s).endCell(), ends: [], extra: [],
        known: [], x: 0, y: 0, count: 0, workLeft: MAX_WORK, leaf: 0, touchesX: false, touchesY: false,
        flags, remain: remaining, widths, used: 0, prev: -1, separated: true, allAxes: true, seenDot: false,
        firstX: 0, firstLen: 0, started: false, dotPending: false, dotAfter: 0};
}

// SEPARATE avoids building a line index when there are no dots. Verify
// the claim pairwise, including collinearity at touching X endpoints.
// OR the packed fields across checkpoints to prove minimal widths.
fun CanvasScan.vectors(mutate self, mutate s: slice, leaves: map<uint16, cell>): bool {
    val w = self.widths;
    val a = w>>16;
    val b = (w>>11)&31;
    val c = (w>>6)&31;
    val d = w&63;
    val sum = a+b+c+d;
    val axes = (self.flags&AXES) != 0;
    val dots = (self.flags&DOTS) != 0;
    val separate = (self.flags&SEPARATE) != 0;
    var known = self.known;
    var dotBudget = self.dotBudget;
    var (px, remaining, leaf, prev, separated, allAxes, ends, extra, used, touchX, touchY) = (self.x,
        self.remain, self.leaf, self.prev, self.separated, self.allAxes, self.ends, self.extra, self.used,
        self.touchesX, self.touchesY);
    while (remaining>0 && getGasConsumedAtTheMoment()<760000) {
        var raw = part(mutate s, mutate leaf, leaves, sum);
        used |= raw;
        val rv = raw&((1<<d)-1);
        raw >>= d;
        val ru = raw&((1<<c)-1);
        raw >>= c;
        val y = raw&((1<<b)-1);
        val step = raw>>b;
        val n = rv+1;
        val dx = axes ? (ru == 0 ? 0 : n) : ru;
        val dy = axes ? (ru == 2 ? -n : n) : zigzag(n);
        val x = px+step;
        val end = x+dx;
        val v = y+dy;
        assert (end <= MAX_COORD && v >= 0 && v <= MAX_COORD) throw BAD_VMA;
        if (axes) {
            assert (ru<3) throw BAD_VMA;
        } else {
            assert (dx != 0 || dy>0) throw BAD_VMA;
            allAxes = allAxes && (dx == 0 || dx == dy || dx == -dy);
        }
        val order = (x<<94)|(y<<63)|(dx<<32)|(dy+MAX_COORD);
        if (prev >= 0) {
            val oldDx = (prev>>32)&MAX_COORD;
            if (step == 0 || step<oldDx) {
                separated = false;
            } else if (step == oldDx && separate) {
                val oldDy = (prev&0xffffffff)-MAX_COORD;
                val oldY = (prev>>63)&MAX_COORD;
                assert (y != oldY+oldDy || oldDx*dy != oldDy*dx) throw BAD_VMA;
            }
        }
        assert (order>prev) throw BAD_VMA;
        prev = order;
        px = x;
        touchX = touchX || x == 0;
        touchY = touchY || y == 0 || v == 0;
        if (!separate || dots) {
            val dir = direction(dx, dy);
            val t = dir == VERTICAL ? y : x;
            val key = lineKey(x, y, dir);
            val stop = dir == VERTICAL ? v : end;
            if (!dots) {
                val prior = ends.setAndGetPrevious(key as uint158, stop);
                assert (!prior.isFound || prior.loadValue()<t) throw BAD_VMA;
            } else {
                val pos = (key<<31)|t;
                if (!separate) {
                    val prior = ends.findKeyLessOrEqual(pos);
                    assert (!prior.isFound || (prior.getKey()>>31) != key || prior.loadValue()<t) throw BAD_VMA;
                }
                ends.set(pos, stop);
                if (dir != VERTICAL && dir != RISING && dir != FALLING &&
                    known.addIfNotExists((1<<63)|dir, true)) {
                    extra.set((x<<94)|(y<<63)|dir, true);
                }
            }
        }
        if (dots && !axes) {
            dotBudget += addCost(mutate known, x, y, dx, dy);
        }
        remaining -= 1;
    }
    self.count += self.remain-remaining;
    self.remain = remaining;
    self.leaf = leaf;
    self.dotBudget = dotBudget;
    self.known = known;
    self.ends = ends;
    self.extra = extra;
    self.touchesX = touchX;
    self.touchesY = touchY;
    if (remaining>0) {
        self.x = px;
        self.prev = prev;
        self.separated = separated;
        self.allAxes = allAxes;
        self.used = used;
        return false;
    }
    assert (allAxes == axes && separate == separated) throw BAD_VMA;
    val wd = bits(used&((1<<d)-1));
    used >>= d;
    val wc = bits(used&((1<<c)-1));
    used >>= c;
    val wb = bits(used&((1<<b)-1));
    val wa = bits(used>>b);
    val tiny = self.count <= 3 && axes && wa <= 4 && wb <= 5 && wd <= 5;
    assert (tiny == ((self.flags&SHORT) != 0) && (tiny || (wa == a && wb == b && wc == c && wd == d))) throw BAD_VMA;
    val padding = s.remainingBitsCount()&7;
    if (padding != 0) {
        assert (s.loadUint(padding) == 0) throw BAD_VMA;
    }
    self.x = 0;
    return true;
}

fun CanvasScan.advance(mutate self, leaves: map<uint16, cell>, total: int): bool {
    var s = self.cursor.beginParse();
    if (self.remain>0 && !self.vectors(mutate s, leaves)) {
        self.cursor = beginCell().storeSlice(s).endCell();
        return false;
    }
    var known = self.known;
    var dotBudget = self.dotBudget;
    val ends = self.ends;
    val extra = self.extra;
    var (x, y, count, leaf, touchesX, touchesY, firstX, firstLen, started, dotPending, dotAfter,
        workLeft, seenDot) = (self.x, self.y, self.count, self.leaf, self.touchesX, self.touchesY, self.firstX,
        self.firstLen, self.started, self.dotPending, self.dotAfter, self.workLeft, self.seenDot);
    while (getGasConsumedAtTheMoment()<760000) {
        // Charge only directions first encountered at or before this dot
        // in canonical paint order. A single dot can span many checkpoints.
        if (dotPending) {
            val e = extra.findKeyGreater(dotAfter);
            if (!e.isFound || (e.getKey()>>63)>((x<<31)|y)) {
                dotPending = false;
            } else {
                assert (workLeft>0) throw BAD_VMA;
                workLeft -= 1;
                dotAfter = e.getKey();
                assert (!covers(ends, x, y, dotAfter&((1<<63)-1))) throw BAD_VMA;
            }
            continue;
        }
        if (s.isEmpty()) {
            if (leaf+1 == total) {
                break;
            }
            leaf += 1;
            s = leaves.mustGet(leaf, BAD_VMA).beginParse();
        }
        count += 1;
        assert (count <= CANVAS_STROKES) throw BAD_VMA;
        // Same row: positive gap from the previous end. Next row: predict
        // from the first span of the previous row. Skipped rows reset both.
        val tag = byte(mutate s);
        var len: int;
        if (tag < 192) {
            assert (started) throw BAD_VMA;
            x += tag >= 176 ? 12+nextVarint(mutate s, mutate leaf, leaves) : 1+(tag>>4);
            len = tag&15;
            if (len == 15) {
                len += nextVarint(mutate s, mutate leaf, leaves);
            }
        } else {
            y += started ? 1 : 0;
            started = true;
            if (tag == 255) {
                val gap = nextVarint(mutate s, mutate leaf, leaves);
                y += 1+(gap>>1);
                if ((gap&1) == 0) {
                    val b = part(mutate s, mutate leaf, leaves, 8);
                    x = b>>4;
                    len = b&15;
                } else {
                    x = nextVarint(mutate s, mutate leaf, leaves);
                    len = nextVarint(mutate s, mutate leaf, leaves);
                    assert (x >= 16 || len >= 16) throw BAD_VMA;
                }
            } else if (tag >= 224) {
                assert (tag < 254) throw BAD_VMA;
                x = firstX+zigzag((tag-224)/6);
                len = firstLen+zigzag((tag-224)%6);
            } else {
                val dx = tag == 223 ? 31+nextVarint(mutate s, mutate leaf, leaves) : tag-192;
                val dl = nextVarint(mutate s, mutate leaf, leaves);
                assert ((dx >= 5 || dl >= 6) && dx<4294967296) throw BAD_VMA;
                x = firstX+zigzag(dx);
                len = firstLen+zigzag(dl);
            }
            assert (x >= 0 && len >= 0) throw BAD_VMA;
            firstX = x;
            firstLen = len;
        }
        touchesX = touchesX || x == 0;
        touchesY = touchesY || y == 0;

        if (len == 0 && self.flags != 0) {
            assert ((self.flags&DOTS) != 0) throw BAD_VMA;
            seenDot = true;
            assert (!covers(ends, x, y, VERTICAL) && !covers(ends, x, y, RISING) && !covers(ends,
        x, y, FALLING)) throw BAD_VMA;
            dotPending = !extra.isEmpty();
            dotAfter = 0;
        }
        if (!extra.isEmpty()) {
            dotBudget += addCost(mutate known, x, y, len, 0);
        }
        x += len;
        assert (x <= MAX_COORD && y <= MAX_COORD) throw BAD_VMA;
    }
    if (s.isEmpty() && leaf+1 == total && !dotPending) {
        assert (touchesX && touchesY && seenDot == ((self.flags&DOTS) != 0) && MAX_WORK-workLeft <= dotBudget) throw BAD_VMA;
        return true;
    }
    self.cursor = beginCell().storeSlice(s).endCell();
    self.dotBudget = dotBudget;
    self.known = known;
    self.x = x;
    self.y = y;
    self.count = count;
    self.leaf = leaf;
    self.touchesX = touchesX;
    self.touchesY = touchesY;
    self.firstX = firstX;
    self.firstLen = firstLen;
    self.started = started;
    self.dotPending = dotPending;
    self.dotAfter = dotAfter;
    self.workLeft = workLeft;
    self.seenDot = seenDot;
    return false;
}
