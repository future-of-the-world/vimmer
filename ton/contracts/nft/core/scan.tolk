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
    if (next.isFound) {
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
    extra: map<uint16, slice>
    // Either positions for the row budget, or directions at one shared
    // start in column mode. These modes never need both sets.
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
    dotAfter: uint16
    points: uint249
    afterColumn: bool
}

// Sorted by supporting line then interval start. Earlier intervals on
// the same line cannot overlap, so the predecessor is sufficient.
fun covers(ends: map<uint158, uint31>, x: int, y: int, dir: uint63): bool {
    val key = lineKey(x, y, dir);
    val t = dir == VERTICAL ? y : x;
    val last = ends.findKeyLessOrEqual((key<<31)|t);
    return last.isFound && (last.getKey()>>31) == key && last.loadValue() >= t;
}

// Read one horizontal instruction. The bounded lookahead and normal
// scan must agree on every predictor, extension and coordinate.
@inline
fun span(mutate s: slice, mutate leaf: uint16, leaves: map<uint16, cell>,
         mutate x: int, mutate y: int, mutate firstX: int, mutate firstLen: int, started: bool): int {
    // Same row: positive gap from the previous end. Next row: predict
    // from the first span of the previous row. Skipped rows reset both.
    val tag = s.loadUint(8);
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
    assert (x+len <= MAX_COORD && y <= MAX_COORD) throw BAD_VMA;
    return len;
}

// The verified byte tree ends in a short snake, possibly a single
// partial cell. A suffix of <=64 bytes occupies at most two cells.
fun rowSuffix(leaves: map<uint16, cell>, total: int, width: int): slice {
    var last = leaves.mustGet(total-1);
    var prior = last;
    while (last.depth() > 0) {
        prior = last;
        last = last.beginParse().loadRef();
    }
    val tail = last.beginParse();
    val missing = width - tail.remainingBitsCount();
    if (missing <= 0) { return tail.getLastBits(width); }
    if (prior.depth() == 0) {
        prior = leaves.mustGet(total-2, BAD_VMA);
        while (prior.depth() > 0) { prior = prior.beginParse().loadRef(); }
    }
    var prefix = prior.beginParse();
    prefix.skipBits(1016-missing);
    return beginCell().storeSlice(prefix.loadBits(missing)).storeSlice(tail).toSlice();
}

// With up to four dots there are at most four probes per vector,
// already covered by the minimum logical budget (4 + 4 per stroke).
// Pack their coordinates behind a sentinel bit. Zero selects the general
// index. Only read short tails here; the full scan still checks every row.
// Also prove whether every row starts strictly to the right of x=0.
// A partial lookahead cannot establish this property.
fun inspectRows(tail: slice): (int,bool) {
    var right = true;
    var (x, y, fx, fl) = (0, 0, 0, 0);
    var leaf: uint16 = 0;
    var points = 1;
    var started = false;
    repeat (8) {
        val len = span(mutate tail, mutate leaf, [], mutate x, mutate y, mutate fx, mutate fl, started);
        started = true;
        right = right && x>0;
        if (len == 0 && points != 0) {
            points = points >= (1<<248) ? 0 : (points<<62)|(x<<31)|y;
        }
        x += len;
        if (tail.isEmpty()) { return (points,right); }
    }
    return (0,false);
}

fun checkDots(points: int, x: int, y: int, dx: int, dy: int) {
    var pending = points;
    while (pending > 1) {
        val u = ((pending>>31)&MAX_COORD)-x;
        val v = (pending&MAX_COORD)-y;
        assert (u < 0 || u > dx || v < min(0, dy) || v > max(0, dy) ||
                u*dy != v*dx) throw BAD_VMA;
        pending >>= 62;
    }
}

fun startCanvasScan(payload: cell, size: int, leaves: map<uint16, cell>, total: int): (CanvasScan,int) {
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
    var points = 0;
    var afterColumn = false;
    var rowBytes = 0;
    if ((flags&DOTS) != 0) {
        val header = payload.beginParse().remainingBitsCount()-s.remainingBitsCount();
        val suffix = size*8-header-((remaining*stride+7)/8)*8;
        assert (suffix > 0) throw BAD_VMA;
        rowBytes = suffix/8;
        if (suffix <= 512) {
            val (dots,right) = inspectRows(rowSuffix(leaves, total, suffix));
            points = dots;
            afterColumn = right && (widths>>16)==0;
        }
    }
    val scan = CanvasScan {points, afterColumn, dotBudget: 4, cursor: beginCell().storeSlice(s).endCell(), ends: [], extra: [],
        known: [], x: 0, y: 0, count: 0, workLeft: MAX_WORK, leaf: 0, touchesX: false, touchesY: false,
        flags, remain: remaining, widths, used: 0, prev: -1, separated: true, allAxes: true, seenDot: false,
        firstX: 0, firstLen: 0, started: false, dotPending: false, dotAfter: 0};
    return (scan,scan.indexCells(rowBytes));
}

// Bound future checkpoint dictionaries before processing the first vector.
// Each Patricia map with n inline entries uses at most 2n cells. Follow
// the scanner's actual branches even for flags that are later rejected.
fun CanvasScan.indexCells(self, rowBytes:int):int {
    val vectors = self.remain as int;
    if (vectors == 0) { return 0; }
    val indexDots = (self.flags&DOTS) != 0 && self.points == 0;
    if (!indexDots) {
        if ((self.flags&SEPARATE) != 0 && (self.points == 0 || (self.widths>>16) != 0)) { return 0; }
        // Either supporting lines, or slopes at one start and a vertical interval.
        return 2*(vectors+1);
    }
    if ((self.flags&AXES) != 0) { return 2*vectors; }
    // One interval per vector, eight directions per page. Positions
    // include rows too; each row needs at least one byte.
    val starts = self.afterColumn ? 1 : vectors;
    return 2*(vectors + (vectors+7)/8 + min(CANVAS_STROKES,starts+rowBytes));
}

@inline
fun checkColumn(mutate slopes: map<uint64, bool>, mutate ends: map<uint158, uint31>,
                prev: int, y: int, dx: int, dy: int, v: int) {
    // All starts are on x=0. A nonvertical supporting line
    // intersects that column at exactly one y. Only equal starts
    // can collide, and the sorted stream groups them together.
    if (dx == 0) {
        val prior = ends.setAndGetPrevious(0, v);
        assert (!prior.isFound || prior.loadValue()<y) throw BAD_VMA;
        slopes = [];
    } else if (prev < 0 || ((prev>>63)&MAX_COORD) != y) {
        slopes = [];
    } else {
        val priorDx = (prev>>32)&MAX_COORD;
        if (priorDx != 0) {
            if (slopes.isEmpty()) {
                slopes.set(direction(priorDx, (prev&0xffffffff)-MAX_COORD) as uint64, true);
            }
            assert (slopes.addIfNotExists(direction(dx, dy) as uint64, true)) throw BAD_VMA;
        }
    }
}

@inline
fun recordDirection(ends: map<uint158, uint31>, mutate extra: map<uint16, slice>,
                    mutate page: builder, mutate pageNo: int, x: int, y: int, dir: uint63) {
    // Line keys begin with the direction. Check this prefix
    // before insertion rather than storing a second set.
    val last = ends.findKeyLessOrEqual((dir<<95)|((1<<95)-1));
    if (!last.isFound || (last.getKey()>>95) != dir) {
        page = page.storeUint((x<<94)|(y<<63)|dir, 125);
        if (page.bitsCount() == 1000) {
            extra.set(pageNo, page.toSlice());
            pageNo += 1;
            page = beginCell();
        }
    }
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
    val points = self.points;
    val indexDots = (self.flags&DOTS) != 0 && points == 0;
    val separate = (self.flags&SEPARATE) != 0;
    val column = !indexDots && a == 0;
    val afterColumn = self.afterColumn;
    val indexed = !separate || indexDots;
    val checkLines = indexed || points != 0;
    var known = self.known;
    var dotBudget = self.dotBudget;
    var (px, remaining, leaf, prev, separated, allAxes, ends, extra, used, touchX, touchY) = (self.x,
        self.remain, self.leaf, self.prev, self.separated, self.allAxes, self.ends, self.extra, self.used,
        self.touchesX, self.touchesY);
    // First occurrences arrive in paint order. Append eight 125-bit
    // (start, direction) pairs per leaf instead of indexing each pair.
    var page = beginCell();
    var pageNo = 0;
    if (!extra.isEmpty()) {
        // Reopen the last partial page across checkpoints. This makes the
        // direction bound independent of where the gas cutoff falls.
        val last = extra.findLast();
        pageNo = last.getKey();
        val tail = last.loadValue();
        if (tail.remainingBitsCount() == 1000) { pageNo += 1; }
        else { page = page.storeSlice(tail); }
    }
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
        if (step == 0 && prev >= 0) {
            separated = false;
        } else if (prev >= 0) {
            val oldDx = (prev>>32)&MAX_COORD;
            if (step<oldDx) {
                separated = false;
            } else if (step == oldDx && separate) {
                val oldDy = (prev&0xffffffff)-MAX_COORD;
                val oldY = (prev>>63)&MAX_COORD;
                assert (y != oldY+oldDy || oldDx*dy != oldDy*dx) throw BAD_VMA;
            }
        }
        assert (order>prev) throw BAD_VMA;
        px = x;
        touchX = touchX || x == 0;
        touchY = touchY || y == 0 || v == 0;
        if (checkLines) {
            if (points != 0) {
                checkDots(points, x, y, dx, dy);
            }
            if (column) {
                checkColumn(mutate known, mutate ends, prev, y, dx, dy, v);
            } else if (indexed) {
                val dir = direction(dx, dy);
                val t = dir == VERTICAL ? y : x;
                val key = lineKey(x, y, dir);
                val stop = dir == VERTICAL ? v : end;
                if (!indexDots) {
                    val prior = ends.setAndGetPrevious(key as uint158, stop);
                    assert (!prior.isFound || prior.loadValue()<t) throw BAD_VMA;
                } else {
                    val pos = (key<<31)|t;
                    if (!separate) {
                        val prior = ends.findKeyLessOrEqual(pos);
                        assert (!prior.isFound || (prior.getKey()>>31) != key || prior.loadValue()<t) throw BAD_VMA;
                    }
                    if (dir != VERTICAL && dir != RISING && dir != FALLING) {
                        recordDirection(ends, mutate extra, mutate page, mutate pageNo, x, y, dir);
                    }
                    ends.set(pos, stop);
                    if (!axes) {
                        // Vectors are already ordered. Only later row insertions
                        // need to look up both neighbours of a position.
                        val p = (x<<31)|y;
                        val before = prev < 0 ? 0 : prev>>63;
                        dotBudget += stepCost(before, p)+bytesFor(dx)+bytesFor(dy);
                        // With every vector at x=0 and every row at x>0,
                        // only the final vector can neighbour a row insertion.
                        if (afterColumn ? remaining == 1 : (prev < 0 || before != p)) {
                            known.set(p, true);
                        }
                    }
                }
            }
        }
        prev = order;
        remaining -= 1;
    }
    self.count += self.remain-remaining;
    self.remain = remaining;
    self.leaf = leaf;
    self.dotBudget = dotBudget;
    self.known = known;
    self.ends = ends;
    if (page.bitsCount() != 0) { extra.set(pageNo, page.toSlice()); }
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
    // Do not carry line or column overlap state through later row
    // checkpoints when dot coverage is absent or already proved.
    if (!indexDots) {
        self.ends = [];
        self.known = [];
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
        workLeft, seenDot) = (self.x as int, self.y as int, self.count, self.leaf,
        self.touchesX, self.touchesY, self.firstX as int, self.firstLen as int,
        self.started, self.dotPending, self.dotAfter, self.workLeft, self.seenDot);
    while (getGasConsumedAtTheMoment()<760000) {
        // Charge only directions first encountered at or before this dot
        // in canonical paint order. A single dot can span many checkpoints.
        if (dotPending) {
            val entry = extra.get(dotAfter);
            if (!entry.isFound) {
                dotPending = false;
            } else {
                var page = entry.loadValue();
                dotAfter += 1;
                while (!page.isEmpty()) {
                    val first = page.loadUint(62);
                    val dir = page.loadUint(63);
                    if (first > ((x<<31)|y)) {
                        dotPending = false;
                        break;
                    }
                    assert (workLeft>0) throw BAD_VMA;
                    workLeft -= 1;
                    assert (!covers(ends, x, y, dir)) throw BAD_VMA;
                }
            }
            continue;
        }
        if (s.isEndOfBits()) {
            if (s.remainingRefsCount() != 0) {
                s = s.loadRef().beginParse();
            } else {
                if (leaf+1 == total) { break; }
                leaf += 1;
                s = leaves.mustGet(leaf, BAD_VMA).beginParse();
            }
        }
        count += 1;
        assert (count <= CANVAS_STROKES) throw BAD_VMA;
        val len = span(mutate s, mutate leaf, leaves, mutate x, mutate y,
            mutate firstX, mutate firstLen, started);
        started = true;
        touchesX = touchesX || x == 0;
        touchesY = touchesY || y == 0;

        if (len == 0 && self.flags != 0) {
            assert ((self.flags&DOTS) != 0) throw BAD_VMA;
            seenDot = true;
            if (self.points == 0) {
                assert (!covers(ends, x, y, VERTICAL) && !covers(ends, x, y, RISING) &&
                        !covers(ends, x, y, FALLING)) throw BAD_VMA;
            }
            dotPending = !extra.isEmpty();
            dotAfter = 0;
        }
        if (!extra.isEmpty()) {
            dotBudget += addCost(mutate known, x, y, len, 0);
        }
        x += len;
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
